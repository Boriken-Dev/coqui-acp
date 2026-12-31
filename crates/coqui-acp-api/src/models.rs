//! What crosses the `acp_harness` kind besides the channel and the spawner: plain data, the same in
//! every language.
//!
//! What a host sends (`StartRequest`, `Requirement`, `SessionQuery`, `SessionImport`, `SessionExport`) refuses a key it does
//! not declare, so a field a newer host adds is never silently dropped by an older provider. What
//! a provider answers is read leniently.

use alloc::string::String;
use alloc::vec::Vec;

use guatiao::{FromValue, Schema, Secret, ToValue};

use crate::account::AccountGrant;
use crate::environment::Environment;
use crate::requirement::Requirement;
use crate::usage::UsageSupport;

/// Metadata on a model option value giving the model id that its alias resolves to.
pub const RESOLVED_MODEL_META_KEY: &str = "dev.boriken.coqui.acp/resolved_model";

/// What a harness's `initialize` will advertise, known before anything starts. `initialize`'s own
/// answer governs; this is what a host shows before it has one.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct Takes {
    /// Images in a prompt.
    #[map(default)]
    pub images: bool,
    /// Audio in a prompt.
    #[map(default)]
    pub audio: bool,
    /// Resources' content in a prompt.
    #[map(default)]
    pub embedded_context: bool,
    /// MCP servers reached over HTTP.
    #[map(default)]
    pub mcp_http: bool,
    /// MCP servers reached over server-sent events.
    #[map(default)]
    pub mcp_sse: bool,
    /// `session/load`: a session reopened with its history replayed.
    #[map(default)]
    pub load: bool,
    /// `session/resume`: a session reopened without its history replayed.
    #[map(default)]
    pub resume: bool,
    /// More directories than the working one.
    #[map(default)]
    pub additional_directories: bool,
    /// A system prompt appended to the harness's own.
    #[map(default)]
    pub system_prompt: bool,
}

impl Takes {
    /// Takes nothing beyond text prompts and stdio MCP servers.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            images: false,
            audio: false,
            embedded_context: false,
            mcp_http: false,
            mcp_sse: false,
            load: false,
            resume: false,
            additional_directories: false,
            system_prompt: false,
        }
    }
}

/// Who a harness is, from [`AcpHarness::describe`](crate::AcpHarness::describe), as configured.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct HarnessInfo {
    /// Its name for people, such as `Claude Code`.
    pub title: String,
    /// The ACP versions its `initialize` answers, lowest first.
    pub versions: Vec<u16>,
    /// What its `initialize` will advertise.
    #[map(default)]
    pub takes: Takes,
    /// Whether a session held to requirements can be reopened (`session/load` or `session/resume`)
    /// on a later connection started with fewer, and then have what that connection allows.
    #[map(default)]
    pub resumes_wider: bool,
    /// What usage it reports, and so whether its `initialize` advertises the usage extension.
    #[map(default)]
    pub usage: UsageSupport,
    /// What the harness does with [`StartRequest::cache_lifetime`], in a sentence for people (the
    /// variables it sets, say); absent when it has no such control and ignores the hint.
    pub cache_lifetime: Option<String>,
    /// The lifetimes beyond [`CacheLifetime::Default`] the harness honours; empty when the hint is
    /// ignored. A host offers these and no others, under names of its own.
    #[map(default)]
    pub cache_choices: Vec<CacheLifetime>,
    /// What the harness does with [`StartRequest::model`], in a sentence for people (the flag it
    /// passes, say); absent when it has no way to take a model at start and ignores it.
    pub model: Option<String>,
    /// The account provider that signs people in to this harness's accounts, when there is one.
    /// A host reads it where it would otherwise have to guess the provider's id from the harness's.
    pub accounts: Option<AccountsLink>,
}

/// How a harness and the provider of `account_provider` that makes its accounts are tied together,
/// declared by the harness in [`HarnessInfo::accounts`].
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct AccountsLink {
    /// The id the account provider is registered under, such as `claude_accounts`.
    pub provider: String,
    /// The keys of the harness's own settings that name what the account provider runs too (the
    /// program, a Node and a script): a host configures the account provider with these keys' values
    /// from the harness's configuration, under the same keys, unless the person set them apart.
    #[map(default)]
    pub shared_settings: Vec<String>,
}

impl AccountsLink {
    /// A link to the account provider `provider` that shares no setting.
    #[must_use]
    pub fn new(provider: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            shared_settings: Vec::new(),
        }
    }

    /// The same link sharing the settings `keys`.
    #[must_use]
    pub fn sharing<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.shared_settings = keys.into_iter().map(Into::into).collect();
        self
    }
}

impl HarnessInfo {
    /// A harness named `title` for people, answering the ACP `versions`, taking nothing more and
    /// reporting no usage.
    #[must_use]
    pub fn new(title: impl Into<String>, versions: Vec<u16>) -> Self {
        Self {
            title: title.into(),
            versions,
            takes: Takes::new(),
            resumes_wider: false,
            usage: UsageSupport::none(),
            cache_lifetime: None,
            cache_choices: Vec::new(),
            model: None,
            accounts: None,
        }
    }
}

/// What a host starts one connection with: what the provider cannot learn from ACP, on top of the
/// provider's own configuration. Everything in it only narrows.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct StartRequest {
    /// Variables for what the harness runs, over its configuration's. A provider shows none of
    /// them in an answer, a refusal, an error or a log.
    #[map(default)]
    pub environment: Secret<Environment>,
    /// The directories every session's `cwd` and additional directories must lie in, compared as
    /// [`WorkingRoots`](crate::WorkingRoots) says; empty adds none.
    #[map(default)]
    pub working_roots: Vec<String>,
    /// What the connection is held to. A name may come once.
    #[map(default)]
    pub requirements: Vec<Requirement>,
    /// The account the connection runs on. Its `id` is echoed into every usage report of the
    /// connection and never interpreted; the provider applies the rest (see [`AccountGrant`]).
    /// Absent: the environment passes as it is and nothing is cleared.
    pub account: Option<AccountGrant>,
    /// How long the model's prompt cache should live, when the harness has such a control.
    #[map(default)]
    pub cache_lifetime: CacheLifetime,
    /// The model every session of the connection starts on, in the harness's own spelling, over
    /// the provider's configured model. Absent: the provider's own. A harness with no way to take
    /// a model at start ignores it and says so in [`HarnessInfo::model`].
    pub model: Option<String>,
}

/// How long a connection's prompt cache should live: a hint a harness applies when it has a
/// control for it, and says so in [`HarnessInfo::cache_lifetime`] when it does.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[map(crate = ::guatiao, rename_all = "snake_case")]
#[non_exhaustive]
pub enum CacheLifetime {
    /// The harness's own default.
    #[default]
    Default,
    /// No prompt cache at all, for a harness that can switch it off (see
    /// [`HarnessInfo::cache_choices`]); one that cannot ignores it like any other hint.
    Off,
    /// The short cache (about five minutes): for one-shot and background runs and loops that wake
    /// more often than that.
    Short,
    /// The long cache (about an hour): for an interactive session while someone is active.
    Long,
}

impl StartRequest {
    /// A request adding nothing to the provider's configuration.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A request to fill in, starting from [`new`](Self::new).
    pub fn builder() -> StartRequestBuilder {
        StartRequestBuilder(Self::new())
    }
}

/// Builds a [`StartRequest`]; from [`StartRequest::builder`].
#[derive(Debug, Clone)]
#[must_use]
pub struct StartRequestBuilder(StartRequest);

impl StartRequestBuilder {
    /// The variables for what the harness runs.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.0.environment = Secret::new(environment);
        self
    }

    /// Adds a working root.
    pub fn working_root(mut self, root: impl Into<String>) -> Self {
        self.0.working_roots.push(root.into());
        self
    }

    /// Adds a requirement.
    pub fn requirement(mut self, requirement: impl Into<Requirement>) -> Self {
        self.0.requirements.push(requirement.into());
        self
    }

    /// The account the connection runs on.
    pub fn account(mut self, account: AccountGrant) -> Self {
        self.0.account = Some(account);
        self
    }

    /// How long the prompt cache should live.
    pub const fn cache_lifetime(mut self, lifetime: CacheLifetime) -> Self {
        self.0.cache_lifetime = lifetime;
        self
    }

    /// The model every session of the connection starts on.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.0.model = Some(model.into());
        self
    }

    /// The request.
    #[must_use]
    pub fn build(self) -> StartRequest {
        self.0
    }
}

/// One model an account may use, as its account provider lists it.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct ModelInfo {
    /// The program's own identifier or alias for it.
    pub id: String,
    /// What the program shows a person, when it has a name apart from the identifier; a provider that knows the version puts it here too.
    pub name: Option<String>,
    /// The program's one-line description, when it gives one.
    pub description: Option<String>,
    /// The model an alias or default resolves to, as the program names it.
    pub resolved: Option<String>,
    /// The model and its version as a person reads them (`Opus 5.5`), when the program can say it.
    pub version: Option<String>,
    /// The efforts this model takes, in the program's order; empty when it lists none for it.
    #[map(default)]
    pub efforts: Vec<String>,
    /// The effort the model uses when none is named, when the program says.
    pub default_effort: Option<String>,
    /// Whether the program uses this model when none is named.
    #[map(default)]
    pub is_default: bool,
    /// What the model can do, as ids: operations (`chat`, `embed`, `rerank`, `speech_to_text`,
    /// `text_to_speech`) and traits (`audio_input`, `audio_output`, `image_input`, `tool_use`,
    /// `reasoning`, `structured_output`). The set is open: a consumer filters by the ids it asks
    /// for and passes any other through. Empty means NOT REPORTED, never "none".
    #[map(default)]
    pub capabilities: Vec<String>,
    /// Where `capabilities` come from, when the provider says.
    pub capabilities_from: Option<CapabilitiesSource>,
    /// The model's limits, when the provider knows any.
    pub limits: Option<ModelLimits>,
}

/// Where a model's [`ModelInfo::capabilities`] were read from.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Copy, PartialEq, Eq)]
#[map(crate = ::guatiao, rename_all = "snake_case")]
#[non_exhaustive]
pub enum CapabilitiesSource {
    /// The service's own listing says them.
    Listed,
    /// The provider's library declares them, for a service whose listing carries none.
    Declared,
}

/// What a model takes and gives, each only where the provider knows it.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct ModelLimits {
    /// The tokens a request and its answer may hold together.
    pub context_tokens: Option<u64>,
    /// The tokens of one answer at most.
    pub max_output_tokens: Option<u64>,
    /// The tokens of one text at most, for a model that embeds.
    pub max_input_tokens: Option<u64>,
    /// The length of the vectors of a model that embeds.
    pub dimensions: Option<u64>,
    /// Whether the vector length can be asked for a smaller one.
    #[map(default)]
    pub dimensions_adjustable: bool,
    /// The audio formats the model takes in, as file extensions.
    #[map(default)]
    pub audio_in_formats: Vec<String>,
    /// The audio formats the model gives, as file extensions.
    #[map(default)]
    pub audio_out_formats: Vec<String>,
    /// The bytes of one recording at most.
    pub max_audio_bytes: Option<u64>,
    /// The voices of a model that speaks.
    #[map(default)]
    pub voices: Vec<String>,
    /// The styles of a model that speaks and takes a style.
    #[map(default)]
    pub styles: Vec<String>,
}

impl ModelLimits {
    /// No limit known.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The tokens a request and its answer may hold together.
    #[must_use]
    pub fn context(mut self, tokens: u64) -> Self {
        self.context_tokens = Some(tokens);
        self
    }

    /// The tokens of one answer at most.
    #[must_use]
    pub fn output(mut self, tokens: u64) -> Self {
        self.max_output_tokens = Some(tokens);
        self
    }

    /// A model that embeds: its vector length, whether a shorter one can be asked for, and the tokens of one text at most.
    #[must_use]
    pub fn embedding(mut self, dimensions: u64, adjustable: bool, max_input: Option<u64>) -> Self {
        self.dimensions = Some(dimensions);
        self.dimensions_adjustable = adjustable;
        self.max_input_tokens = max_input;
        self
    }

    /// A model that speaks: its voices and styles.
    #[must_use]
    pub fn speaking<V, S>(mut self, voices: V, styles: S) -> Self
    where
        V: IntoIterator,
        V::Item: Into<String>,
        S: IntoIterator,
        S::Item: Into<String>,
    {
        self.voices = voices.into_iter().map(Into::into).collect();
        self.styles = styles.into_iter().map(Into::into).collect();
        self
    }
}

impl ModelInfo {
    /// The model `id`, with no name, description, version or efforts.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: None,
            description: None,
            resolved: None,
            version: None,
            efforts: Vec::new(),
            default_effort: None,
            is_default: false,
            capabilities: Vec::new(),
            capabilities_from: None,
            limits: None,
        }
    }

    /// The model able to do `capabilities`, from `source`.
    #[must_use]
    pub fn with_capabilities<I, S>(mut self, capabilities: I, source: CapabilitiesSource) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.capabilities = capabilities.into_iter().map(Into::into).collect();
        self.capabilities_from = Some(source);
        self
    }

    /// The model with `limits`.
    #[must_use]
    pub fn with_limits(mut self, limits: ModelLimits) -> Self {
        self.limits = Some(limits);
        self
    }

    /// Whether the model reports its capabilities, and so can be filtered by them.
    #[must_use]
    pub fn reports_capabilities(&self) -> bool {
        !self.capabilities.is_empty()
    }

    /// Whether the model reports `capability`.
    #[must_use]
    pub fn can(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }
}

/// Why an account provider could not list an account's models, as a kind a host can act on; the text beside it is for people.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Copy, PartialEq, Eq)]
#[map(crate = ::guatiao, rename_all = "snake_case")]
#[non_exhaustive]
pub enum UnknownKind {
    /// The program the account's models are asked of is not on the machine.
    NotInstalled,
    /// The program is there and could not be asked; the text says what.
    Failed,
}

/// What an account provider can say about the models an account may use, with no model turn. A
/// provider that cannot list says so; it never guesses.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct ModelListing {
    /// Whether the provider listed them; when not, `models` is empty.
    pub known: bool,
    /// Why it could not, when `known` is false.
    pub unknown_because: Option<String>,
    /// What kind of reason that is, when the program could not be started; absent when it simply
    /// lists its models only once a session has started.
    pub unknown_kind: Option<UnknownKind>,
    /// Whether the program, though it listed its models, says nobody is signed in, so a session
    /// on the machine's own login would be refused its first prompt. Says nothing of an account a
    /// host applies.
    #[map(default)]
    pub signed_out: bool,
    /// The models, in the program's order.
    #[map(default)]
    pub models: Vec<ModelInfo>,
}

impl ModelListing {
    /// A listing the provider could not give, with the reason: the program lists its models only
    /// in a session, or has no way to list them.
    #[must_use]
    pub fn unknown(reason: impl Into<String>) -> Self {
        Self {
            known: false,
            unknown_because: Some(reason.into()),
            unknown_kind: None,
            signed_out: false,
            models: Vec::new(),
        }
    }

    /// A listing the provider could not give because of `kind`, with the reason for people.
    #[must_use]
    pub fn unavailable(kind: UnknownKind, reason: impl Into<String>) -> Self {
        Self {
            unknown_kind: Some(kind),
            ..Self::unknown(reason)
        }
    }

    /// The models a provider listed, taken as they are. A list read from a program or a service
    /// goes through [`read`](Self::read).
    #[must_use]
    pub fn of(models: Vec<ModelInfo>) -> Self {
        Self {
            known: true,
            unknown_because: None,
            unknown_kind: None,
            signed_out: false,
            models,
        }
    }

    /// The listing made of a list that was read: it held `rows` entries, and `models` are those an
    /// id was found in (an empty id is none). With no model it is a failed listing and never a known
    /// empty one, so a host keeps the list it holds; the reason says whether `list`, the list's name
    /// for people, was empty or had entries and no id among them. A provider which truly offers no
    /// model does not come here: it says so in its own words with [`unknown`](Self::unknown).
    #[must_use]
    pub fn read(list: &str, rows: usize, mut models: Vec<ModelInfo>) -> Self {
        models.retain(|model| !model.id.trim().is_empty());
        if !models.is_empty() {
            return Self::of(models);
        }
        let why = if rows == 0 {
            alloc::format!("{list} is empty")
        } else {
            alloc::format!("no entry of {list} has an id ({rows} read)")
        };
        Self::unavailable(UnknownKind::Failed, why)
    }

    /// The same listing, saying nobody is signed in.
    #[must_use]
    pub const fn signed_out(mut self) -> Self {
        self.signed_out = true;
        self
    }
}

/// One session a harness keeps, for [`AcpHarness::session_record`](crate::AcpHarness::session_record).
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct SessionQuery {
    /// The session's id as the provider reported it: a UUID.
    pub session_id: String,
    /// The directory the session worked in.
    pub working_directory: String,
    /// The variables its connection was started with.
    #[map(default)]
    pub environment: Secret<Environment>,
}

impl SessionQuery {
    /// The session `session_id`, which worked in `working_directory`, with no environment.
    #[must_use]
    pub fn new(session_id: impl Into<String>, working_directory: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            working_directory: working_directory.into(),
            environment: Secret::default(),
        }
    }

    /// The same query, with the variables its connection was started with.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = Secret::new(environment);
        self
    }
}

/// A session to seed, for [`AcpHarness::import_session`](crate::AcpHarness::import_session): at the
/// host's UUID, from a history, so a later connection resumes it by that id.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct SessionImport {
    /// The id the session is seeded at, created by the host: a UUID no session of the harness has.
    pub session_id: String,
    /// The directory the session will work in.
    pub working_directory: String,
    /// The history, as JSON lines in the standard session-history format, whose first line is a
    /// header carrying its version; empty seeds a session with no history.
    #[map(default)]
    pub history: String,
    /// The variables the session's connections will be started with.
    #[map(default)]
    pub environment: Secret<Environment>,
    /// The account the session's connections will run on, for a harness whose sessions live in
    /// the account's own directory.
    pub account: Option<AccountGrant>,
}

impl SessionImport {
    /// Seeds `session_id`, to work in `working_directory`, from `history`, with no environment.
    #[must_use]
    pub fn new(
        session_id: impl Into<String>,
        working_directory: impl Into<String>,
        history: impl Into<String>,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            working_directory: working_directory.into(),
            history: history.into(),
            environment: Secret::default(),
            account: None,
        }
    }

    /// The same import, with the variables the session's connections will be started with.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = Secret::new(environment);
        self
    }

    /// The same import, for the account the session's connections will run on.
    #[must_use]
    pub fn account(mut self, account: AccountGrant) -> Self {
        self.account = Some(account);
        self
    }
}

/// One page of a session's history to export, for
/// [`AcpHarness::export_session`](crate::AcpHarness::export_session).
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct SessionExport {
    /// The session's id as the provider reported it: a UUID.
    pub session_id: String,
    /// The directory the session worked in.
    pub working_directory: String,
    /// The variables its connection was started with.
    #[map(default)]
    pub environment: Secret<Environment>,
    /// The account its connection ran on.
    pub account: Option<AccountGrant>,
    /// Where to go on from: the `next` of the page before, as the provider gave it; absent for the
    /// first page.
    pub after: Option<String>,
    /// The most bytes a page holds: the caller's memory bound, never exceeded. A next line longer
    /// than it, line feed included, is refused, saying how long it is (see
    /// [`LINE_TOO_LARGE`](crate::LINE_TOO_LARGE)).
    #[map(default = DEFAULT_PAGE_BYTES)]
    pub max_bytes: u64,
}

/// [`SessionExport::max_bytes`] when a host gives none: 1 MiB.
pub const DEFAULT_PAGE_BYTES: u64 = 1 << 20;

/// How the refusal of a page too small for its next line begins: `GUATIAO_ERR_BAD_VALUE` with the
/// message `line too large: <N> bytes`, N being the line's length with its line feed, so a host
/// can ask again with a `max_bytes` of at least N, or stop and say why.
pub const LINE_TOO_LARGE: &str = "line too large: ";

/// The size a [`LINE_TOO_LARGE`] refusal names, in bytes; `None` for any other message.
#[must_use]
pub fn line_too_large(message: &str) -> Option<u64> {
    message
        .strip_prefix(LINE_TOO_LARGE)?
        .split_once(" bytes")
        .and_then(|(size, _)| size.parse().ok())
}

impl SessionExport {
    /// The first page of the history of `session_id`, which worked in `working_directory`, at most
    /// [`DEFAULT_PAGE_BYTES`], with no environment.
    #[must_use]
    pub fn new(session_id: impl Into<String>, working_directory: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            working_directory: working_directory.into(),
            environment: Secret::default(),
            account: None,
            after: None,
            max_bytes: DEFAULT_PAGE_BYTES,
        }
    }

    /// The same export, with the variables its connection was started with.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = Secret::new(environment);
        self
    }

    /// The same export, for the account its connection ran on.
    #[must_use]
    pub fn account(mut self, account: AccountGrant) -> Self {
        self.account = Some(account);
        self
    }

    /// The page after the one whose `next` was `after`.
    #[must_use]
    pub fn after(mut self, after: impl Into<String>) -> Self {
        self.after = Some(after.into());
        self
    }

    /// Pages of at most `bytes`.
    #[must_use]
    pub const fn max_bytes(mut self, bytes: u64) -> Self {
        self.max_bytes = bytes;
        self
    }
}

/// One page of an exported history, from
/// [`AcpHarness::export_session`](crate::AcpHarness::export_session).
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct ExportPage {
    /// Whole JSON lines, each ended by a line feed. Only the first page starts with the header.
    pub text: String,
    /// What to ask for the next page with ([`SessionExport::after`]); absent when the export is
    /// complete.
    pub next: Option<String>,
}

impl ExportPage {
    /// A page holding `text`, followed by the page `next` names, if any.
    #[must_use]
    pub fn new(text: impl Into<String>, next: Option<String>) -> Self {
        Self {
            text: text.into(),
            next,
        }
    }
}

/// What a seed was made from and what it left behind, from
/// [`AcpHarness::import_session`](crate::AcpHarness::import_session), for the host's record of how a
/// run started.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct ImportReport {
    /// Where in the history the seed starts (a compaction boundary, or the first line after the
    /// header); absent for an empty history.
    pub seeded_from: Option<SeedPoint>,
    /// What could not be carried into the session.
    #[map(default)]
    pub losses: Vec<HistoryLoss>,
    /// Whether the harness compacted the history to fit its window.
    #[map(default)]
    pub compacted: bool,
}

impl ImportReport {
    /// A seed with no history: nothing seeded from, nothing lost, nothing compacted.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the harness took the history as context in a prompt (`replayed_as_prompt` among the
    /// losses) rather than as a session of its own. When it did, the session is a fresh one in the
    /// harness that the provider opens at the imported id, and the history reaches the model in the
    /// first prompt only.
    #[must_use]
    pub fn replayed(&self) -> bool {
        self.losses
            .iter()
            .any(|loss| loss.kind == REPLAYED_AS_PROMPT)
    }
}

/// The loss kind of an import that replayed the history as a prompt's context.
pub const REPLAYED_AS_PROMPT: &str = "replayed_as_prompt";

/// A position in a history.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct SeedPoint {
    /// Its line, counting the header as line 1.
    pub line: u64,
    /// The digest the history gives that line, when it gives one.
    pub digest: Option<String>,
}

impl SeedPoint {
    /// Line `line`, with no digest.
    #[must_use]
    pub const fn line(line: u64) -> Self {
        Self { line, digest: None }
    }
}

/// One kind of thing an import could not carry, as the standard format's loss report names it.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct HistoryLoss {
    /// What was lost, in the loss report's vocabulary: `thinking` (signed thinking or encrypted
    /// reasoning dropped), `tool_as_note` (a tool call with no equivalent, kept as a note),
    /// `attachment_by_digest` (an attachment carried by its digest only), `replayed_as_prompt` (the
    /// history given as context in a prompt rather than as the harness's own session).
    pub kind: String,
    /// How many times.
    pub count: u64,
    /// More, for people, when there is more to say.
    pub detail: Option<String>,
}

impl HistoryLoss {
    /// `count` losses of `kind`.
    #[must_use]
    pub fn new(kind: impl Into<String>, count: u64) -> Self {
        Self {
            kind: kind.into(),
            count,
            detail: None,
        }
    }
}

/// Where a harness keeps its own record of one session, and in what format.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct SessionRecordFile {
    /// The file's absolute path, where the harness's agent runs.
    pub path: String,
    /// What the file holds, as a short name a reader knows (`claude-code-jsonl`,
    /// `codex-rollout-jsonl`).
    pub format: String,
}

impl SessionRecordFile {
    /// The record at `path`, in `format`.
    #[must_use]
    pub fn new(path: impl Into<String>, format: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            format: format.into(),
        }
    }
}

/// A setting of a configured harness that differs from its default in a way its settings' schema
/// cannot show, as plain data for the host to show or log; never refused for it.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct NonDefault {
    /// The setting's name, as the provider spells it (`allowed_tools[2]`).
    pub setting: String,
    /// Its value, as text; never a credential.
    pub value: String,
    /// The default value, as text.
    pub default: String,
}

impl NonDefault {
    /// A non-default `setting`, now `value`, against `default`.
    #[must_use]
    pub fn new(
        setting: impl Into<String>,
        value: impl Into<String>,
        default: impl Into<String>,
    ) -> Self {
        Self {
            setting: setting.into(),
            value: value.into(),
            default: default.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use guatiao::{FromValue, ToValue};

    use super::*;

    #[test]
    fn a_model_with_no_capabilities_reports_none_and_is_not_filtered_by_them() {
        let model = ModelInfo::new("m");
        assert!(!model.reports_capabilities());
        assert!(!model.can("chat"));
    }

    #[test]
    fn capabilities_and_limits_survive_the_trip_through_a_value() {
        let limits = ModelLimits {
            dimensions: Some(1536),
            dimensions_adjustable: true,
            voices: vec!["alloy".to_owned()],
            ..ModelLimits::default()
        };
        let model = ModelInfo::new("text-embedding-3-small")
            .with_capabilities(["embed"], CapabilitiesSource::Declared)
            .with_limits(limits);
        assert!(model.can("embed") && !model.can("chat"));
        let value = model.to_value().expect("a value");
        assert_eq!(ModelInfo::from_value(&value).expect("read back"), model);
    }

    #[test]
    fn an_answer_written_before_the_fields_existed_still_reads() {
        let old = ModelInfo::new("m");
        let mut value = old.to_value().expect("a value");
        let map = <&guatiao::Map>::try_from(&value).expect("a map").clone();
        let mut kept = guatiao::Map::new();
        for key in ["id", "efforts", "is_default"] {
            kept.set(key, map.get(key).expect("a key").clone());
        }
        value = guatiao::Value::from(kept);
        assert_eq!(ModelInfo::from_value(&value).expect("read"), old);
    }
}
