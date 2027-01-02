//! What makes a harness one the stdio provider runs, beyond how it takes an account.

use alloc::string::String;
use alloc::vec::Vec;

use core::time::Duration;

use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    AccountGrant, Bucket, Environment, ExportPage, ImportReport, LimitHit, LoginMethodInfo,
    LoginOutcome, LoginPrompter, LoginRequest, ModelListing, ProcessSpawner, SessionExport,
    SessionImport, SignedInCheck, TurnFailure,
};

use serde_json::Value;

use super::StdioProvider;
use super::accounts::{Applied, HarnessDef};
use crate::account::Files;
use crate::event::Usage;

/// A harness's own sign-in: the program, the request, and the host's spawner and prompter.
pub type SignIn = fn(
    String,
    LoginRequest,
    Object<dyn ProcessSpawner>,
    Object<dyn LoginPrompter>,
) -> Result<LoginOutcome, ProviderError>;

/// Whether the harness's own login exists, from the variables it reads (the call's over this process's) and the places it
/// keeps one, looking no longer than the time given at a place that may be slow. Starts nothing and reaches no network.
pub type LoginCheck = fn(&Environment, Duration) -> SignedInCheck;

/// Reads a session the host holds into the harness's own store, for a harness that keeps one the provider can write.
/// `UNSUPPORTED` or `INTERNAL` falls back to a replay when the settings allow one.
pub type ImportSession = fn(
    &StdioProvider,
    &SessionImport,
    Object<dyn ProcessSpawner>,
) -> Result<ImportReport, ProviderError>;

/// Reads a session out of the harness's own store.
pub type ExportSession = fn(
    &StdioProvider,
    &SessionExport,
    Object<dyn ProcessSpawner>,
) -> Result<ExportPage, ProviderError>;

/// How a harness that keeps an imported session under an id made from the host's UUID spells that id.
#[derive(Debug, Clone, Copy)]
pub struct SessionIds {
    /// The id the harness keeps the session the host knows as this UUID under; `None` for text that is not a UUID.
    pub native: fn(&str) -> Option<String>,
    /// The UUID the host knows the session by, when the harness's id is one `native` made; `None` for every other.
    pub host: fn(&str) -> Option<String>,
}

/// Where a harness's command line takes the model a connection starts on: `flag` and the model, inserted into the
/// arguments before the one at index `at` (`grok agent -m MODEL stdio` is `at: 1`).
#[derive(Debug, Clone, Copy)]
pub struct ModelFlag {
    /// The index in the harness's arguments the flag and the model go before.
    pub at: usize,
    /// The flag, such as `-m`.
    pub flag: &'static str,
}

/// How a harness takes the model a start names.
#[derive(Debug, Clone, Copy)]
pub enum ModelSelection {
    /// Pass the model in the program's arguments.
    Flag(ModelFlag),
    /// Select the model through the session's advertised ACP models or configuration options.
    AfterNew,
}

/// The ways to sign in of a harness that lists none.
#[must_use]
pub fn no_logins() -> Vec<LoginMethodInfo> {
    Vec::new()
}

/// Reads a turn's last message as an allowance used up, for a harness that ends such a turn normally.
pub type LimitNotice = fn(&str) -> Option<LimitHit>;

/// Reads a turn's last message as a failed turn, for a harness that sends an error as an agent message and ends the
/// turn normally.
#[derive(Debug, Clone, Copy)]
pub struct FailureNotice {
    /// What the error message begins with (after leading white space), used to hold a matching chunk back until the
    /// turn ends so the error is never delivered as an agent reply.
    pub prefix: &'static str,
    /// Reads the turn's last message as a [`TurnFailure`], or `None` when it is an ordinary reply.
    pub read: fn(&str) -> Option<TurnFailure>,
}

/// Extra launch preparation a harness performs for an applied account beyond what [`HarnessDef`] puts in the
/// environment and watches on disk: may write non-secret configuration files through `files` and returns extra
/// arguments to append to the program's command line.
pub type PrepareAccount =
    fn(&AccountGrant, &mut Applied, &Files) -> Result<Vec<String>, ProviderError>;

/// Reads what a turn used from its `session/prompt` result, for a harness that says it in a place of its own.
pub type TurnUsage = fn(&Value) -> Option<Usage>;

/// What a harness's agent answers of an account outside a session: it is started, `initialize`d, asked one method and
/// ended.
#[derive(Debug)]
pub struct AccountReads {
    /// The arguments that start the agent.
    pub args: &'static [&'static str],
    /// The kinds whose accounts it reports plan usage for.
    pub usage_kinds: &'static [&'static str],
    /// Why an account of another kind has none.
    pub usage_unsupported: &'static str,
    /// The method that answers the plan's usage.
    pub usage_method: &'static str,
    /// Its result, read at a time in Unix seconds, as the allowances.
    pub usage: fn(&Value, i64) -> Vec<Bucket>,
    /// The method that answers the models.
    pub models_method: &'static str,
    /// Its result as the listing.
    pub models: fn(&Value) -> ModelListing,
}

/// A harness the stdio provider runs: how it takes an account ([`HarnessDef`]) and what its account provider and its
/// sessions do beyond that.
#[derive(Debug)]
pub struct StdioDef {
    /// How it starts and what accounts it takes.
    pub accounts: &'static HarnessDef,
    /// What its account provider does, in a sentence.
    pub accounts_description: &'static str,
    /// The ways it signs a person in.
    pub logins: fn() -> Vec<LoginMethodInfo>,
    /// Its sign-in, when it has one; else the account's `login_unsupported` says why not.
    pub sign_in: Option<SignIn>,
    /// Whether its own login exists.
    pub signed_in: LoginCheck,
    /// How it takes a model when a start names one; `None` ignores it.
    pub model: Option<ModelSelection>,
    /// Its notice of a used-up allowance, when it says one only in words. A turn whose last message is the notice is
    /// answered as refused by the limit; `None` passes every answer as it is.
    pub limit_notice: Option<LimitNotice>,
    /// Its notice of a failed turn, when it sends an executor error as a message and ends normally. A matching message
    /// is withheld from the client and the turn is answered as failed; `None` passes every answer as it is.
    pub failure_notice: Option<FailureNotice>,
    /// Where it says what a turn used, when that is not the result's `usage`: a result without one is given it. `None`
    /// adds nothing.
    pub turn_usage: Option<TurnUsage>,
    /// What its agent answers of an account outside a session; `None` reports no usage and lists no models before a
    /// session.
    pub reads: Option<&'static AccountReads>,
    /// Extra launch preparation for an applied account (configuration files in its directory and extra arguments).
    pub prepare_account: Option<PrepareAccount>,
    /// How it spells the id of a session imported into its store, when it keeps one.
    pub session_ids: Option<SessionIds>,
    /// Writes a session into its store, when it takes one.
    pub import: Option<ImportSession>,
    /// Reads a session out of its store, when it can.
    pub export: Option<ExportSession>,
    /// Why a session cannot be seeded in it, said when no replay is allowed or it has no store the provider writes.
    pub import_unsupported: &'static str,
    /// Why a session cannot be read out of it.
    pub export_unsupported: &'static str,
}
