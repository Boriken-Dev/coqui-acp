//! The decision: which member of a pool takes a turn.

use alloc::borrow::Cow;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Reverse;
use core::fmt;
use core::time::Duration;

use coqui_acp_api::CacheLifetime;

use crate::memory::Memory;
use crate::pool::Pool;
use crate::settings::Strategy;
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

/// How a turn came to run where it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Why {
    /// A session that starts takes its turn from the pool.
    Start,
    /// The session keeps its member.
    Kept,
    /// The turn is the strategy's choice again: a round-robin cache that had lapsed, or a session that does not stick.
    InTurn,
    /// The member it ran on cannot serve now.
    Exhausted,
}

impl Why {
    /// `start`, `kept`, `in_turn`, `exhausted`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Kept => "kept",
            Self::InTurn => "in_turn",
            Self::Exhausted => "exhausted",
        }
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
    let judged = Judged::of(pool, standings, ask);
    let reasons = &judged.reasons;
    let current = judged.current;
    let group = judged.group;
    let standing = |at: usize| standing_at(standings, at);
    let eligible = |at: usize| reasons[at].is_none();
    let cold = ask
        .idle
        .is_none_or(|idle| idle >= lifetime_span(ask.lifetime));
    let finish = |memory: &mut Memory, taken: usize, why: Why, left: Option<String>| {
        let read = reading(&standing(taken), ask.model, ask.now);
        let member = &pool.members[taken];
        if why == Why::Kept {
            memory.touch(&pool.name, &member.id, ask.now);
        } else {
            memory.took(&pool.name, &member.id, ask.now);
        }
        Chosen {
            member: member.id.clone(),
            index: taken,
            moved: Some(taken) != current,
            why,
            left,
            usage_known: read.permille.is_some(),
            usage_pending: read.pending,
            same_group: group.is_none_or(|group| group == member.group),
            skipped: skipped_of(pool, reasons),
        }
    };
    if let Some(at) = current
        && eligible(at)
        && ask.stick
        && (!pool.strategies.contains(&Strategy::RoundRobin) || !cold)
    {
        return Ok(finish(memory, at, Why::Kept, None));
    }
    let order = judged.sequence(pool, memory, standings, ask);
    let Some(taken) = order.into_iter().find(|at| eligible(*at)) else {
        return Err(NoneLeft {
            pool: pool.name.clone(),
            model: ask.model.map(str::to_string),
            reasons: pool
                .members
                .iter()
                .zip(reasons)
                .map(|(member, reason)| Skipped {
                    member: member.id.clone(),
                    reason: reason
                        .clone()
                        .unwrap_or_else(|| Reason::Unavailable("nothing holds it back".into())),
                })
                .collect(),
            soonest: soonest_of(reasons),
            now: ask.now,
        });
    };
    let left = current
        .and_then(|at| reasons[at].as_ref())
        .filter(|reason| !matches!(reason, Reason::Unavailable(_)))
        .map(Reason::text);
    let why = match current {
        None => Why::Start,
        Some(at) if !eligible(at) => Why::Exhausted,
        Some(_) => Why::InTurn,
    };
    Ok(finish(memory, taken, why, left))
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
    let judged = Judged::of(pool, standings, ask);
    let order = judged
        .sequence(pool, memory, standings, ask)
        .into_iter()
        .filter(|at| judged.reasons[*at].is_none())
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
    Ranking {
        order,
        skipped: skipped_of(pool, &judged.reasons),
        soonest: soonest_of(&judged.reasons),
    }
}

/// The standing of member `at`; a missing one is a member with nothing known against it.
fn standing_at(standings: &[Standing], at: usize) -> Cow<'_, Standing> {
    standings
        .get(at)
        .map_or_else(|| Cow::Owned(Standing::new()), Cow::Borrowed)
}

/// What stops each member, and where the session stands among them.
struct Judged<'a> {
    reasons: Vec<Option<Reason>>,
    current: Option<usize>,
    group: Option<&'a str>,
}

impl<'a> Judged<'a> {
    fn of<T>(pool: &'a Pool<T>, standings: &[Standing], ask: &Ask<'_>) -> Self {
        let reasons = pool
            .members
            .iter()
            .enumerate()
            .map(|(at, member)| {
                let standing = standing_at(standings, at);
                judge(member, &standing, &pool.settings, ask.model, ask.now)
            })
            .collect();
        let current = ask
            .current
            .and_then(|name| pool.members.iter().position(|each| each.id == name));
        Self {
            reasons,
            current,
            group: current.map(|at| pool.members[at].group.as_str()),
        }
    }

    /// Every member's position in the order a turn takes them: the strategy's, the current member's group first.
    fn sequence<T>(
        &self,
        pool: &Pool<T>,
        memory: &Memory,
        standings: &[Standing],
        ask: &Ask<'_>,
    ) -> Vec<usize> {
        let mut order = order_of(pool, memory, standings, ask, self.current);
        if let Some(group) = self.group {
            // Stable: the strategy's order holds inside each part.
            order.sort_by_key(|at| pool.members[*at].group != group);
        }
        order
    }
}

/// Every member that cannot serve, with the reason, in the pool's order.
fn skipped_of<T>(pool: &Pool<T>, reasons: &[Option<Reason>]) -> Vec<Skipped> {
    reasons
        .iter()
        .enumerate()
        .filter_map(|(at, reason)| {
            reason.as_ref().map(|reason| Skipped {
                member: pool.members[at].id.clone(),
                reason: reason.clone(),
            })
        })
        .collect()
}

/// The soonest refill among the allowances that hold members back.
fn soonest_of(reasons: &[Option<Reason>]) -> Option<i64> {
    reasons
        .iter()
        .flatten()
        .filter(|reason| reason.is_allowance())
        .filter_map(Reason::until)
        .min()
}

/// The strategies a pool applies: its list, or the default when the list is empty.
fn applied<T>(pool: &Pool<T>) -> &[Strategy] {
    if pool.strategies.is_empty() {
        &[Strategy::Priority]
    } else {
        &pool.strategies
    }
}

/// Every member's position, in the order the strategies would take them: each settles the ties the ones before it left, and what is
/// still tied after the last goes as that strategy alone settles its ties.
fn order_of<T>(
    pool: &Pool<T>,
    memory: &Memory,
    standings: &[Standing],
    ask: &Ask<'_>,
    current: Option<usize>,
) -> Vec<usize> {
    let count = pool.members.len();
    let mut order: Vec<usize> = (0..count).collect();
    let keys = Keys {
        pool,
        memory,
        standings,
        ask,
    };
    let strategies = applied(pool);
    // A cursor orders all members, and is the same for every comparison.
    let rotation: Vec<usize> = if strategies.contains(&Strategy::RoundRobin) {
        let after = memory
            .last(&pool.name)
            .and_then(|name| pool.members.iter().position(|each| each.id == name))
            .or(current);
        let mut rotation: Vec<usize> = (0..count).collect();
        if let Some(after) = after {
            for (step, at) in (1..=count).map(|step| (step, (after + step) % count)) {
                rotation[at] = step;
            }
        }
        rotation
    } else {
        Vec::new()
    };
    order.sort_by(|a, b| {
        for strategy in strategies {
            let found = match strategy {
                Strategy::Priority => keys.priority(*a).cmp(&keys.priority(*b)),
                Strategy::Headroom => keys.used(*a).cmp(&keys.used(*b)),
                Strategy::LeastRecent => keys.last_used(*a).cmp(&keys.last_used(*b)),
                Strategy::RoundRobin => rotation[*a].cmp(&rotation[*b]),
            };
            if found.is_ne() {
                return found;
            }
        }
        match strategies.last() {
            Some(Strategy::Headroom) => keys.after_headroom(*a).cmp(&keys.after_headroom(*b)),
            Some(Strategy::LeastRecent) => keys
                .after_least_recent(*a)
                .cmp(&keys.after_least_recent(*b)),
            _ => a.cmp(b),
        }
    });
    order
}

/// The sort keys the strategies share: a strategy in a list measures one of them, and what a single strategy settles its ties
/// with after that is the `after_` key.
struct Keys<'a, T> {
    pool: &'a Pool<T>,
    memory: &'a Memory,
    standings: &'a [Standing],
    ask: &'a Ask<'a>,
}

impl<T> Keys<'_, T> {
    /// What `priority` measures: the highest first.
    fn priority(&self, at: usize) -> Reverse<i32> {
        Reverse(self.pool.members[at].priority)
    }

    /// What `headroom` measures: the use for the model asked, unknown counting as the setting.
    fn used(&self, at: usize) -> u16 {
        let standing = standing_at(self.standings, at);
        reading(&standing, self.ask.model, self.ask.now)
            .permille
            .unwrap_or(self.pool.settings.unknown_permille)
    }

    /// What `least_recent` measures: the last use, never used first.
    fn last_used(&self, at: usize) -> Option<i64> {
        let standing = standing_at(self.standings, at);
        standing
            .last_used
            .into_iter()
            .chain(
                self.memory
                    .last_used(&self.pool.name, &self.pool.members[at].id),
            )
            .max()
    }

    /// What `headroom` goes on with when use is equal: fewest runs, least recently used, priority, listed.
    fn after_headroom(&self, at: usize) -> (u32, Option<i64>, Reverse<i32>, usize) {
        (
            standing_at(self.standings, at).active,
            self.last_used(at),
            self.priority(at),
            at,
        )
    }

    /// What `least_recent` goes on with when the last use is equal: priority, listed.
    fn after_least_recent(&self, at: usize) -> (Reverse<i32>, usize) {
        (self.priority(at), at)
    }
}
