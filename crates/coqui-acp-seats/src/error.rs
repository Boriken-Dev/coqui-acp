//! The refusals: each its own variant and words, none quoting a run, holder, host, account or project.

use core::fmt;
use core::time::Duration;

/// Why a seat could not be read, taken, kept, renewed, released, dropped or an account forgotten.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// A [`Lifetime`](crate::Lifetime) with a ttl of zero.
    ZeroTtl,
    /// A [`Lifetime`](crate::Lifetime) whose renewal is not shorter than its ttl.
    RenewalNotShorter {
        /// How often the holder would renew.
        renew: Duration,
        /// How long a seat lasts unless renewed.
        ttl: Duration,
    },
    /// The database's time plus the ttl is past the last instant it keeps.
    TtlOutOfRange,
    /// A run named by nothing but spaces, or by nothing.
    BlankRun,
    /// A holder id that is blank.
    BlankHolder,
    /// A host id that is blank.
    BlankHost,
    /// An account that is blank.
    BlankAccount,
    /// A take with no candidate account.
    NoCandidates,
    /// `choose` answered an index past the candidates.
    ChoiceOutOfRange {
        /// The index `choose` answered.
        chosen: usize,
        /// How many candidates there are.
        candidates: usize,
    },
    /// `forget` of an account that still has a live seat.
    AccountInUse,
    /// The database refused or failed; its kind says which.
    Database(coqui_db::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroTtl => {
                formatter.write_str("a seat's ttl is zero, so it would lapse as it is taken")
            }
            Self::RenewalNotShorter { renew, ttl } => write!(
                formatter,
                "a renewal every {renew:?} is not shorter than the ttl of {ttl:?}, so a seat would lapse before it is renewed"
            ),
            Self::TtlOutOfRange => formatter.write_str(
                "a seat's ttl reaches past the instants the database keeps (the year 9999)",
            ),
            Self::BlankRun => formatter.write_str("a seat's run is blank"),
            Self::BlankHolder => formatter.write_str("a seat's holder is blank"),
            Self::BlankHost => formatter.write_str("a seat's host is blank"),
            Self::BlankAccount => formatter.write_str("a seat's account is blank"),
            Self::NoCandidates => formatter.write_str("take was given no account to choose from"),
            Self::ChoiceOutOfRange { chosen, candidates } => write!(
                formatter,
                "the choice answered candidate {chosen}, and there are {candidates}"
            ),
            Self::AccountInUse => formatter
                .write_str("the account has a live seat, so what it keeps is not forgotten"),
            Self::Database(error) => write!(formatter, "the seats' database: {error}"),
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            _ => None,
        }
    }
}

impl From<coqui_db::Error> for Error {
    fn from(error: coqui_db::Error) -> Self {
        Self::Database(error)
    }
}

/// Why a `Held::take` placed no seat: the caller's own refusal, or one of the crate's.
#[derive(Debug)]
#[non_exhaustive]
pub enum TakeError<R> {
    /// `choose` refused, with its own reason; the write is rolled back.
    Refused(R),
    /// The take itself was refused or failed.
    Seats(Error),
}

impl<R: fmt::Display> fmt::Display for TakeError<R> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(formatter),
            Self::Seats(error) => error.fmt(formatter),
        }
    }
}

impl<R: core::error::Error + 'static> core::error::Error for TakeError<R> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Refused(refusal) => refusal.source(),
            Self::Seats(error) => error.source(),
        }
    }
}

impl<R> From<Error> for TakeError<R> {
    fn from(error: Error) -> Self {
        Self::Seats(error)
    }
}

impl<R> From<coqui_db::Error> for TakeError<R> {
    fn from(error: coqui_db::Error) -> Self {
        Self::Seats(Error::Database(error))
    }
}
