//! What the operations take and answer.

use alloc::string::String;
use alloc::vec::Vec;
use core::time::Duration;

use guatiao::{FromValue, Schema, Timestamp, ToValue};

use crate::error::Error;

/// How long a seat lasts unless renewed, and how often its holder renews it, checked together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lifetime {
    ttl: Duration,
    renew: Duration,
}

impl Lifetime {
    /// A seat that lapses `ttl` after it was taken or last renewed, renewed every `renew`.
    ///
    /// # Errors
    ///
    /// [`Error::ZeroTtl`] for a ttl of zero; [`Error::RenewalNotShorter`] when `renew` is not shorter than `ttl`, since a seat
    /// would lapse before its holder renews it.
    pub fn new(ttl: Duration, renew: Duration) -> Result<Self, Error> {
        if ttl.is_zero() {
            return Err(Error::ZeroTtl);
        }
        if renew >= ttl {
            return Err(Error::RenewalNotShorter { renew, ttl });
        }
        Ok(Self { ttl, renew })
    }

    /// How long a seat lasts unless renewed.
    #[must_use]
    pub const fn ttl(&self) -> Duration {
        self.ttl
    }

    /// How often its holder renews it.
    #[must_use]
    pub const fn renew(&self) -> Duration {
        self.renew
    }

    /// `at` plus the ttl.
    #[cfg_attr(
        not(any(feature = "sqlite", feature = "postgres", test)),
        expect(dead_code, reason = "only the operations add a ttl")
    )]
    pub(crate) fn after(&self, at: Timestamp) -> Result<Timestamp, Error> {
        const NANOS: u32 = 1_000_000_000;
        let whole = i64::try_from(self.ttl.as_secs()).map_err(|_| Error::TtlOutOfRange)?;
        let nanos = at.nanoseconds() + self.ttl.subsec_nanos();
        let seconds = at
            .seconds()
            .checked_add(whole)
            .and_then(|seconds| seconds.checked_add(i64::from(nanos / NANOS)))
            .ok_or(Error::TtlOutOfRange)?;
        Timestamp::from_unix(seconds, nanos % NANOS).map_err(|_| Error::TtlOutOfRange)
    }
}

/// The process that answers for its runs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Holder {
    /// Its name in the `holder` column: one process, one id, which no other live process uses.
    pub id: String,
    /// A stable id of its machine: the same after a restart, another on every machine sharing the database.
    pub host: String,
    /// Its process id.
    pub pid: u32,
    /// When it started, in the system's own count, so a later process with the same id is told apart.
    pub pid_started: i64,
}

impl Holder {
    /// The holder `id`, process `pid` started at `pid_started` on the machine `host`.
    #[must_use]
    pub fn new(id: impl Into<String>, host: impl Into<String>, pid: u32, pid_started: i64) -> Self {
        Self {
            id: id.into(),
            host: host.into(),
            pid,
            pid_started,
        }
    }
}

/// What `choose` is handed: the database's time and, per candidate, its live seats and last use.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Room {
    /// The database's clock, one instant for the whole write.
    pub now: Timestamp,
    /// One per candidate, in the candidates' order.
    pub accounts: Vec<Occupancy>,
}

/// One account's live seats and last use.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Occupancy {
    /// The account.
    pub account: String,
    /// Its seats that have not lapsed, the asking run's own left out.
    pub active: u32,
    /// When a take last placed a run on it.
    pub last_taken: Option<Timestamp>,
}

/// One run's place on one account, as the `seats` table keeps it.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Seat {
    /// The run, the table's key.
    pub run: String,
    /// The sign-in it uses.
    pub account: String,
    /// The [`Holder::id`] that answers for it.
    pub holder: String,
    /// The caller's own word for what the run works on, as given.
    pub project: Option<String>,
    /// When it was taken or kept.
    pub since: Timestamp,
    /// When it lapses unless renewed.
    pub expires: Timestamp,
    /// The holder's machine.
    pub host: String,
    /// The holder's process id.
    pub pid: u32,
    /// When the holder's process started.
    pub pid_started: i64,
}

/// The seat a `Held::take` made, and the candidate it went to.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Taken {
    /// The index in the candidates `choose` answered.
    pub index: usize,
    /// The seat.
    pub seat: Seat,
}

/// When an account was last taken, as the `seat_accounts` table keeps it.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
pub(crate) struct Taking {
    pub(crate) account: String,
    pub(crate) last_taken: Option<Timestamp>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ttl_of_zero_and_a_renewal_not_shorter_are_refused() {
        let second = Duration::from_secs(1);
        assert!(matches!(
            Lifetime::new(Duration::ZERO, Duration::ZERO),
            Err(Error::ZeroTtl)
        ));
        assert!(matches!(
            Lifetime::new(second, second),
            Err(Error::RenewalNotShorter { renew, ttl }) if renew == second && ttl == second
        ));
        assert!(matches!(
            Lifetime::new(second, 2 * second),
            Err(Error::RenewalNotShorter { .. })
        ));
        let lifetime = Lifetime::new(60 * second, 20 * second).unwrap();
        assert_eq!(
            (lifetime.ttl(), lifetime.renew()),
            (60 * second, 20 * second)
        );
    }

    #[test]
    fn the_ttl_is_added_to_the_nanosecond_and_refused_past_the_last_instant() {
        let lifetime =
            Lifetime::new(Duration::from_millis(1_600), Duration::from_millis(500)).unwrap();
        let at = Timestamp::from_unix(10, 700_000_000).unwrap();
        assert_eq!(
            lifetime.after(at).unwrap(),
            Timestamp::from_unix(12, 300_000_000).unwrap()
        );
        let last = Timestamp::from_unix(253_402_300_799, 0).unwrap();
        assert!(matches!(lifetime.after(last), Err(Error::TtlOutOfRange)));
        let long = Lifetime::new(Duration::MAX, Duration::ZERO).unwrap();
        assert!(matches!(long.after(at), Err(Error::TtlOutOfRange)));
    }
}
