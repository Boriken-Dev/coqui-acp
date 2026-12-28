//! The decision: which member of a pool takes a turn.

use alloc::borrow::Cow;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;
use core::time::Duration;

use coqui_acp_api::CacheLifetime;
use coqui_route::{Memory, Strategy, Table, Why};

use crate::pool::{Member, Pool};
use crate::standing::{Reason, Skipped, Standing, judge, reading};
use crate::time::{after, utc};

/// What the turn is, as the client says it.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Ask<'a> {
    /// The member the session runs on now; `None` for a session that is starting.
    pub current: Option<&'a str>,
    /// The model the turn is on, when chosen. A bucket that names models and a turn with no model do not meet.
    pub model: Option<&'a str>,
    /// How long ago the session's last turn ended; `None` for a session that is starting.
    pub idle: Option<Duration>,
    /// How long the session's prompt cache lives.
    pub lifetime: CacheLifetime,
    /// The time, in Unix seconds.
    pub now: i64,
    /// Whether a running session stays on its member while it can serve. Default true.
    pub stick: bool,
    /// The asking session, so an [`Occupancy`](crate::Occupancy) does not count its own run.
    pub session: Option<&'a str>,
}

impl<'a> Ask<'a> {
    /// A session that is starting, at `now`.
    #[must_use]
    pub const fn new(now: i64) -> Self {
        Self {
            current: None,
            model: None,
            idle: None,
            lifetime: CacheLifetime::Default,
            now,
            stick: true,
            session: None,
        }
    }

    /// The member the session runs on now.
    #[must_use]
    pub const fn current(mut self, member: &'a str) -> Self {
        self.current = Some(member);
        self
    }

    /// The model the turn is on.
    #[must_use]
    pub const fn model(mut self, model: &'a str) -> Self {
        self.model = Some(model);
        self
    }

    /// How long ago the session's last turn ended.
    #[must_use]
    pub const fn idle(mut self, idle: Duration) -> Self {
        self.idle = Some(idle);
        self
    }

    /// The session's cache lifetime.
    #[must_use]
    pub const fn lifetime(mut self, lifetime: CacheLifetime) -> Self {
        self.lifetime = lifetime;
        self
    }

    /// Whether a running session stays on its member while it can serve.
    #[must_use]
    pub const fn stick(mut self, stick: bool) -> Self {
        self.stick = stick;
        self
    }

    /// The asking session.
    #[must_use]
    pub const fn session(mut self, session: &'a str) -> Self {
        self.session = Some(session);
        self
    }
}

/// The member a turn is given, and whether that moves the session.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Chosen {
    /// The member's id.
    pub member: String,
    /// Its position in the pool.
    pub index: usize,
    /// Whether the session moves.
    pub moved: bool,
    /// How it came to be chosen.
    pub why: Why,
    /// For a member that was left: what held it back (not set when it was unavailable).
    pub left: Option<String>,
    /// Whether the member's usage was reported for the model. Unknown usage leaves it usable.
    pub usage_known: bool,
    /// Whether its report was asked for and has not come.
    pub usage_pending: bool,
    /// Whether the member is in the group of the one the session ran on (always true for a session that starts). A move out of the
    /// group is a move to another harness.
    pub same_group: bool,
    /// Every member that could not serve, with the reason, in the pool's order.
    pub skipped: Vec<Skipped>,
}

/// No member can take the turn.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NoneLeft {
    /// The pool.
    pub pool: String,
    /// The model, when the turn named one.
    pub model: Option<String>,
    /// The reason of each member, in the pool's order.
    pub reasons: Vec<Skipped>,
    /// When the soonest allowance refills, in Unix seconds, among the members an allowance holds back.
    pub soonest: Option<i64>,
    /// The time of the decision.
    pub now: i64,
}

impl NoneLeft {
    /// The refusal in words, calling a member `noun` (`account`, `member`).
    #[must_use]
    pub fn message(&self, noun: &str) -> String {
        if self.reasons.is_empty() {
            return format!("pool {} holds no {noun} this connection may use", self.pool);
        }
        let what = self.model.as_deref().map_or_else(
            || "a turn".to_string(),
            |model| format!("a turn on {model:?}"),
        );
        let reasons: Vec<String> = self
            .reasons
            .iter()
            .map(|skipped| format!("{}: {}", skipped.member, skipped.reason.text()))
            .collect();
        let mut said = format!(
            "no {noun} of pool {} can take {what}: {}",
            self.pool,
            reasons.join("; ")
        );
        if self.reasons.iter().any(|each| each.reason.is_allowance()) {
            match self.soonest {
                Some(at) => said.push_str(&format!(
                    "; the soonest allowance refills {} (at {})",
                    after(at - self.now),
                    utc(at)
                )),
                None => said.push_str("; nothing says when an allowance refills"),
            }
        }
        said
    }
}

impl fmt::Display for NoneLeft {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.message("member"))
    }
}

impl core::error::Error for NoneLeft {}

/// How long a prompt cache lives, as each lifetime says: none for off, about five minutes for the short one and the agent's own
/// default, and about an hour for the long one.
#[must_use]
pub const fn lifetime_span(lifetime: CacheLifetime) -> Duration {
    match lifetime {
        CacheLifetime::Off => Duration::ZERO,
        CacheLifetime::Long => Duration::from_secs(3600),
        _ => Duration::from_secs(300),
    }
}

/// The member of `pool` that takes the turn `ask` describes. `standings` holds one [`Standing`] for each member, in the pool's
/// order; a missing one counts as a member with nothing known against it.
///
/// A member is eligible when, in this order, it is not unavailable, not at its cap of runs, has no refused turn that has not
/// lifted, has no bucket covering the model that is exhausted or at its stop point with its window still open, and has no hold. Usage
/// that is not reported leaves it eligible. A session that runs on an eligible member stays when `ask.stick` (for
/// [`Strategy::RoundRobin`], also while its cache is warm); any other turn takes the first eligible member in the strategy's order,
/// the current member's group before the others.
///
/// # Errors
///
/// [`NoneLeft`] when no member is eligible.
pub fn decide<T>(
    pool: &Pool<T>,
    memory: &mut Memory,
    standings: &[Standing],
    ask: &Ask<'_>,
) -> Result<Chosen, NoneLeft> {
    let cold = ask
        .idle
        .is_none_or(|idle| idle >= lifetime_span(ask.lifetime));
    let turn = coqui_route::Ask::new(ask.now)
        .current(ask.current)
        .keep(ask.stick && (!pool.strategies.contains(&Strategy::RoundRobin) || !cold));
    let chosen = coqui_route::decide(&table(pool), memory, &judged(pool, standings, ask), &turn)
        .map_err(|none| {
            let reasons = skipped(none.skipped);
            NoneLeft {
                pool: pool.name.clone(),
                model: ask.model.map(str::to_string),
                soonest: soonest_of(&reasons),
                reasons,
                now: ask.now,
            }
        })?;
    let read = reading(&standing_at(standings, chosen.index), ask.model, ask.now);
    let left = chosen
        .skipped
        .iter()
        .find(|skipped| Some(skipped.index) == chosen.from)
        .filter(|skipped| !matches!(skipped.reason, Reason::Unavailable(_)))
        .map(|skipped| skipped.reason.text());
    Ok(Chosen {
        moved: chosen.moved(),
        member: chosen.id,
        index: chosen.index,
        why: chosen.why,
        left,
        usage_known: read.permille.is_some(),
        usage_pending: read.pending,
        same_group: chosen.same_group,
        skipped: skipped(chosen.skipped),
    })
}

/// Every member that can serve a turn, best first, then those that cannot, with the soonest refill. It changes nothing: no cursor
/// moves and nothing is remembered.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Ranking {
    /// The members that can serve, best first: the order [`decide`] takes its first from.
    pub order: Vec<Ranked>,
    /// The members that cannot serve, with the reason, in the pool's order.
    pub skipped: Vec<Skipped>,
    /// When the soonest allowance refills, in Unix seconds, among the members an allowance holds back (as [`NoneLeft::soonest`]).
    pub soonest: Option<i64>,
}

/// A member that can serve, in a [`Ranking`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Ranked {
    /// The member's id.
    pub member: String,
    /// Its position in the pool.
    pub index: usize,
    /// Whether the member's usage was reported for the model. Unknown usage leaves it usable.
    pub usage_known: bool,
    /// Whether its report was asked for and has not come.
    pub usage_pending: bool,
}

/// The whole order a turn `ask` describes would take the members in: those that can serve, best first (the strategy's order, the
/// current member's group before the others), then those that cannot, each with its reason.
///
/// For a session that is starting the first of [`Ranking::order`] is the member [`decide`] picks; both are built on one ordering.
/// A running session that sticks to its member is `decide`'s own rule, and `rank` leaves it out: it answers the strategy's order.
/// `rank` reads `memory` (a round-robin cursor, the last use of each member) and never writes it.
#[must_use]
pub fn rank<T>(pool: &Pool<T>, memory: &Memory, standings: &[Standing], ask: &Ask<'_>) -> Ranking {
    let turn = coqui_route::Ask::new(ask.now).current(ask.current);
    let ranking = coqui_route::rank(&table(pool), memory, &judged(pool, standings, ask), &turn);
    let order = ranking
        .order
        .into_iter()
        .map(|at| {
            let read = reading(&standing_at(standings, at), ask.model, ask.now);
            Ranked {
                member: pool.members[at].id.clone(),
                index: at,
                usage_known: read.permille.is_some(),
                usage_pending: read.pending,
            }
        })
        .collect();
    let skipped = skipped(ranking.skipped);
    Ranking {
        order,
        soonest: soonest_of(&skipped),
        skipped,
    }
}

/// The standing of member `at`; a missing one is a member with nothing known against it.
fn standing_at(standings: &[Standing], at: usize) -> Cow<'_, Standing> {
    standings
        .get(at)
        .map_or_else(|| Cow::Owned(Standing::new()), Cow::Borrowed)
}

/// The pool as routes to choose from.
fn table<T>(pool: &Pool<T>) -> Table<'_, Member<T>> {
    Table::new(&pool.name, &pool.members).strategies(&pool.strategies)
}

/// Whether each member can take the turn, and how much of it is used.
fn judged<'a, T>(
    pool: &'a Pool<T>,
    standings: &'a [Standing],
    ask: &'a Ask<'_>,
) -> impl Fn(usize, &Member<T>) -> Result<coqui_route::Standing, Reason> + 'a {
    move |at, member| {
        let standing = standing_at(standings, at);
        if let Some(reason) = judge(member, &standing, &pool.settings, ask.model, ask.now) {
            return Err(reason);
        }
        let used = reading(&standing, ask.model, ask.now).permille;
        Ok(coqui_route::Standing::new()
            .used(used.unwrap_or(pool.settings.unknown_permille))
            .active(standing.active)
            .last_used(standing.last_used))
    }
}

/// The members that cannot serve, as this crate tells them.
fn skipped(routes: Vec<coqui_route::Skipped<Reason>>) -> Vec<Skipped> {
    routes
        .into_iter()
        .map(|route| Skipped {
            member: route.id,
            reason: route.reason,
        })
        .collect()
}

/// The soonest refill among the allowances that hold members back.
fn soonest_of(skipped: &[Skipped]) -> Option<i64> {
    skipped
        .iter()
        .map(|each| &each.reason)
        .filter(|reason| reason.is_allowance())
        .filter_map(Reason::until)
        .min()
}
