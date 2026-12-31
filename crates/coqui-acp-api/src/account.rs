//! Accounts: what a harness accepts as an account, how a person signs in to make one, and how the
//! host hears of a credential the harness renewed or lost.
//!
//! The provider owns every fact about how its harness takes an account (kinds, variables, files,
//! login commands, endpoints). The host owns which accounts exist, their secrets at rest, who holds
//! one and for how long. A credential crosses only as [`Secret<Credentials>`](guatiao::Secret).

use alloc::collections::BTreeMap;
use alloc::collections::btree_map;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use guatiao::library::ProviderError;
use guatiao::{FromValue, Map, Schema, Secret, ToValue, Value, Wipe};

/// The kind every provider lists: the harness's own login, where it runs. Nothing is handed over
/// and nothing is cleared; the account exists to count use and limits.
pub const HARNESS_LOGIN: &str = "harness-login";

/// The name of the automatic account of kind [`HARNESS_LOGIN`]: the harness run on its own login, as its
/// configuration stands. An account provider whose program has such a login says so in
/// [`AccountOffer::local`](crate::AccountOffer::local), and a host lists the account under this name
/// without anyone adding it.
pub const LOCAL_ACCOUNT: &str = "local";

/// The annotation of a property of a kind's settings schema whose value picks the standards an account provides: an object from
/// each value the property takes to the list of standards. An account holding a value it lists provides those, and any other
/// provides what [`AccountKindInfo::provides`] says.
pub const PROVIDES_BY_VALUE: &str = "x-provides-by-value";

/// The boolean annotation of a settings property whose array of standard ids is the account's
/// `provides`. If the setting is absent, the kind's own `provides` applies.
pub const PROVIDES: &str = "x-provides";

/// The boolean annotation of a settings property keyed by standard id, with
/// [`StandardSettings`](crate::StandardSettings) values.
pub const BY_STANDARD: &str = "x-by-standard";

/// The longest [`AccountGrant::id`], in bytes.
pub const ACCOUNT_ID_MAX: usize = 128;

/// [`EndpointSlot::purpose`]: the URL model requests go to.
pub const MODEL_API: &str = "model_api";
/// [`EndpointSlot::purpose`]: the URL a sign-in or token refresh talks to.
pub const AUTH: &str = "auth";
/// [`EndpointSlot::purpose`]: a gateway or proxy in front of the model API.
pub const PROXY: &str = "proxy";
/// [`EndpointSlot::purpose`]: another service of the vendor's the credential is sent to.
pub const SERVICE: &str = "service";

/// [`LoginMethodInfo::steps`]: the person opens a URL.
pub const OPEN_URL: &str = "open_url";
/// [`LoginMethodInfo::steps`]: the person confirms a one-time code on a page.
pub const USER_CODE: &str = "user_code";
/// [`LoginMethodInfo::steps`]: the person fills a form.
pub const ASK: &str = "ask";
/// [`LoginMethodInfo::steps`]: the person copies a code from a page back.
pub const PASTE_CODE: &str = "paste_code";

/// [`LoginRequest::timeout_ms`] when a host gives none: ten minutes.
pub const DEFAULT_LOGIN_TIMEOUT_MS: u64 = 600_000;

/// Whether `text` can be an account id: 1 to [`ACCOUNT_ID_MAX`] bytes and no control character.
///
/// An id is the host's label and nothing more: a provider never puts it in a path or an argument
/// vector, so it needs no more than this.
#[must_use]
pub fn is_account_id(text: &str) -> bool {
    !text.is_empty() && text.len() <= ACCOUNT_ID_MAX && !text.chars().any(char::is_control)
}

/// Credentials of an account, by the key path of the sensitive setting each fills. A file a login
/// wrote (`auth.json`) is one entry holding the file's text.
///
/// `Debug` names the keys and never shows a value. Wiping it overwrites every key and value with
/// zeros, as [`guatiao::Secret`] does when it drops one.
#[derive(ToValue, FromValue, Schema, Clone, Default, PartialEq, Eq)]
#[map(crate = ::guatiao, transparent)]
pub struct Credentials(BTreeMap<String, String>);

impl Credentials {
    /// No credentials.
    #[must_use]
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// Sets `key` to `value`, answering the value it replaces.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) -> Option<String> {
        self.0.insert(key.into(), value.into())
    }

    /// The value of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// Every credential, by key.
    pub fn iter(&self) -> btree_map::Iter<'_, String, String> {
        self.0.iter()
    }

    /// The keys, without the values.
    pub fn keys(&self) -> btree_map::Keys<'_, String, String> {
        self.0.keys()
    }

    /// How many there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<BTreeMap<String, String>> for Credentials {
    fn from(credentials: BTreeMap<String, String>) -> Self {
        Self(credentials)
    }
}

impl<K: Into<String>, V: Into<String>> FromIterator<(K, V)> for Credentials {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        Self(
            iter.into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
        )
    }
}

impl<'a> IntoIterator for &'a Credentials {
    type Item = (&'a String, &'a String);
    type IntoIter = btree_map::Iter<'a, String, String>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// Keys only: a value is a credential.
impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Wipe for Credentials {
    fn wipe(&mut self) {
        for (mut key, mut value) in core::mem::take(&mut self.0) {
            key.wipe();
            value.wipe();
        }
    }
}

fn empty_settings() -> Value {
    Value::from(Map::new())
}

/// An account's settings, or the answers to a sign-in, in a `Debug` text: the names and never a value,
/// since one may hold a secret (a key in an address, a password).
struct SettingNames<'a>(&'a Value);

impl fmt::Debug for SettingNames<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match <&Map>::try_from(self.0) {
            Ok(map) => f
                .debug_set()
                .entries(map.iter().map(|entry| entry.key()))
                .finish(),
            Err(_) => f.write_str("[redacted]"),
        }
    }
}

/// The account a call runs on, with its credentials: what a host hands every call that runs the
/// harness (`start`, `import_session`, `export_session`) and what an account provider is asked
/// (`usage`, `models`).
///
/// A provider that applies it (sets variables, writes files into `state_dir`) clears every name
/// in its catalog's `credential_variables` first, then sets the chosen kind's, and shows no
/// credential in an answer, a refusal, an error, a log line or an argument vector.
#[derive(ToValue, FromValue, Schema, Clone, PartialEq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct AccountGrant {
    /// The host's id for the account: text the host assigns, 1 to [`ACCOUNT_ID_MAX`] bytes with no
    /// control character, opaque to the provider, echoed (into usage reports) and never
    /// interpreted.
    pub id: String,
    /// One of the catalog's kinds.
    pub kind: String,
    /// The kind's non-secret settings, an object its catalog schema accepts.
    #[map(default = empty_settings())]
    pub settings: Value,
    /// The kind's secrets, by the key path of the sensitive setting each fills.
    #[map(default)]
    pub credentials: Secret<Credentials>,
    /// A private directory where the harness runs, made by the host, for a kind whose catalog
    /// entry says `state_dir`. The provider writes the account there and starts the harness on it.
    pub state_dir: Option<String>,
    /// Counts the host's stored copies of the credentials, so a renewal says which it renews.
    #[map(default)]
    pub revision: u64,
    /// The standards the account provides, from the catalog of whoever made it. A harness reads
    /// it only for a `kind` its own catalog does not list: it then applies the account as the
    /// first of its `accepts` that this names.
    #[map(default)]
    pub provides: Vec<String>,
}

impl fmt::Debug for AccountGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountGrant")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("settings", &SettingNames(&self.settings))
            .field("credentials", &self.credentials)
            .field("state_dir", &self.state_dir)
            .field("revision", &self.revision)
            .field("provides", &self.provides)
            .finish()
    }
}

impl AccountGrant {
    /// A grant of `kind` for the account `id`, with no settings, credentials or directory, at
    /// revision 0.
    #[must_use]
    pub fn new(id: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind: kind.into(),
            settings: empty_settings(),
            credentials: Secret::default(),
            state_dir: None,
            revision: 0,
            provides: Vec::new(),
        }
    }

    /// The same grant, providing these standards.
    #[must_use]
    pub fn provides<S: Into<String>>(mut self, standards: impl IntoIterator<Item = S>) -> Self {
        self.provides = standards.into_iter().map(Into::into).collect();
        self
    }

    /// The same grant, with these settings.
    #[must_use]
    pub fn settings(mut self, settings: Value) -> Self {
        self.settings = settings;
        self
    }

    /// The same grant, with these credentials.
    #[must_use]
    pub fn credentials(mut self, credentials: Credentials) -> Self {
        self.credentials = Secret::new(credentials);
        self
    }

    /// The same grant, with this private directory.
    #[must_use]
    pub fn state_dir(mut self, state_dir: impl Into<String>) -> Self {
        self.state_dir = Some(state_dir.into());
        self
    }

    /// The same grant, at this revision.
    #[must_use]
    pub const fn revision(mut self, revision: u64) -> Self {
        self.revision = revision;
        self
    }

    /// The grant without its credentials.
    #[must_use]
    pub fn reference(&self) -> AccountRef {
        AccountRef {
            id: self.id.clone(),
            kind: self.kind.clone(),
            settings: self.settings.clone(),
            state_dir: self.state_dir.clone(),
            revision: self.revision,
            provides: self.provides.clone(),
        }
    }

    /// Refuses `GUATIAO_ERR_BAD_VALUE` an id that is not [`is_account_id`].
    ///
    /// # Errors
    ///
    /// The refusal, which names no value.
    pub fn check_id(&self) -> Result<(), ProviderError> {
        check_id(&self.id)
    }
}

/// An [`AccountGrant`] without the credentials: for a question that needs only which account.
#[derive(ToValue, FromValue, Schema, Clone, PartialEq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct AccountRef {
    /// As [`AccountGrant::id`].
    pub id: String,
    /// As [`AccountGrant::kind`].
    pub kind: String,
    /// As [`AccountGrant::settings`].
    #[map(default = empty_settings())]
    pub settings: Value,
    /// As [`AccountGrant::state_dir`].
    pub state_dir: Option<String>,
    /// As [`AccountGrant::revision`].
    #[map(default)]
    pub revision: u64,
    /// As [`AccountGrant::provides`].
    #[map(default)]
    pub provides: Vec<String>,
}

impl fmt::Debug for AccountRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountRef")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("settings", &SettingNames(&self.settings))
            .field("state_dir", &self.state_dir)
            .field("revision", &self.revision)
            .field("provides", &self.provides)
            .finish()
    }
}

impl AccountRef {
    /// A reference to the account `id` of `kind`, with no settings or directory, at revision 0.
    #[must_use]
    pub fn new(id: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind: kind.into(),
            settings: empty_settings(),
            state_dir: None,
            revision: 0,
            provides: Vec::new(),
        }
    }

    /// The same reference, providing these standards.
    #[must_use]
    pub fn provides<S: Into<String>>(mut self, standards: impl IntoIterator<Item = S>) -> Self {
        self.provides = standards.into_iter().map(Into::into).collect();
        self
    }

    /// The same reference, with these settings.
    #[must_use]
    pub fn settings(mut self, settings: Value) -> Self {
        self.settings = settings;
        self
    }

    /// Refuses `GUATIAO_ERR_BAD_VALUE` an id that is not [`is_account_id`].
    ///
    /// # Errors
    ///
    /// The refusal, which names no value.
    pub fn check_id(&self) -> Result<(), ProviderError> {
        check_id(&self.id)
    }
}

fn check_id(id: &str) -> Result<(), ProviderError> {
    if is_account_id(id) {
        Ok(())
    } else {
        Err(ProviderError::new(
            guatiao::Status::GUATIAO_ERR_BAD_VALUE,
            "an account id is 1 to 128 bytes with no control character",
        ))
    }
}

/// What a provider accepts as an account, from
/// [`AcpHarness::accounts`](crate::AcpHarness::accounts): cheap, and the same on every call.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct AccountCatalog {
    /// The kinds, [`HARNESS_LOGIN`] among them.
    #[map(default)]
    pub kinds: Vec<AccountKindInfo>,
    /// The ways a person signs in to make an account.
    #[map(default)]
    pub logins: Vec<LoginMethodInfo>,
    /// Every variable any of its kinds reads: applying an account clears all of them, then sets the
    /// chosen kind's.
    #[map(default)]
    pub credential_variables: Vec<String>,
    /// The part of `credential_variables` that is itself a credential: a key, a token, a secret, or what names
    /// where one is kept (a configuration or credentials file, a profile). Not an endpoint, a switch that picks a
    /// cloud provider, a region or a project, which `credential_variables` also lists because applying an account
    /// clears them. A host that refuses a variable because it would stand in for the account's credential reads this
    /// and leaves the endpoints and switches to the person. A catalog that does not say lists none; every name here
    /// is also in `credential_variables`.
    #[map(default)]
    pub secret_variables: Vec<String>,
    /// The standards the harness starts on, most preferred first, and how each is applied. An
    /// account whose `kind` this catalog does not list is applied as the first of these that it
    /// provides ([`accepted_by`](Self::accepted_by)).
    #[map(default)]
    pub accepts: Vec<Accepted>,
}

impl AccountCatalog {
    /// A catalog with only [`HARNESS_LOGIN`], no login method and no variable.
    #[must_use]
    pub fn new() -> Self {
        Self {
            kinds: alloc::vec![AccountKindInfo::harness_login()],
            logins: Vec::new(),
            credential_variables: Vec::new(),
            secret_variables: Vec::new(),
            accepts: Vec::new(),
        }
    }

    /// The kind `id`.
    #[must_use]
    pub fn kind(&self, id: &str) -> Option<&AccountKindInfo> {
        self.kinds.iter().find(|kind| kind.id == id)
    }
}

/// How a harness that is running on an account takes a renewed credential of its kind, so a host knows what to do with
/// one.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Copy, PartialEq, Eq)]
#[map(crate = ::guatiao, rename_all = "snake_case")]
#[non_exhaustive]
pub enum TakesRenewed {
    /// It reads the login's file again: write the new one into the running connection's directory. It may go on with
    /// the old token until the service refuses it.
    ReadsFile,
    /// It asks its client for one with a request of its own.
    Request,
    /// Only a harness started after it has it.
    NextStart,
}

/// One kind of account a harness takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct AccountKindInfo {
    /// Its id, such as `claude-login`.
    pub id: String,
    /// Its name for people.
    pub title: String,
    /// What it is, for people.
    #[map(default)]
    pub description: String,
    /// A guatiao schema (JSON Schema, `type: object`) for the kind's settings. A credential is a
    /// property marked `writeOnly` and `x-sensitive`, and its key is the key in
    /// [`Credentials`]. A host renders its form from this.
    #[map(default = empty_settings())]
    pub settings: Value,
    /// The URLs the kind talks to, for the host's egress policy: every host the credential is sent to, by the
    /// provider or by the program that runs on the account. A host sends what goes to these by the account's
    /// route, so one left out is reached another way; a slot with neither a set nor a default URL says that
    /// not all of them are known.
    #[map(default)]
    pub endpoints: Vec<EndpointSlot>,
    /// A renewal replaces a credential so that an older copy stops working. The host holds such an
    /// account exclusively. A kind whose rotation is unmeasured says `true`.
    #[map(default)]
    pub rotates: bool,
    /// The harness keeps its sessions where every account of this kind shares them, so a session
    /// started on one account resumes on another directly, with nothing moved. `false` does not say
    /// the conversation cannot follow the person: where each account has its own directory
    /// ([`state_dir`](Self::state_dir)) a host exports it from the first account's with
    /// [`export_session`](crate::AcpHarness::export_session) and imports it into the second's with
    /// [`import_session`](crate::AcpHarness::import_session), then resumes it there.
    #[map(default)]
    pub history_portable: bool,
    /// The kind needs a private directory where the harness runs ([`AccountGrant::state_dir`]).
    #[map(default)]
    pub state_dir: bool,
    /// [`renew`](crate::AccountProvider::renew) can renew it with no model turn.
    #[map(default)]
    pub renews: bool,
    /// What using the kind does that the plain sign-in does not, shown when the account is added and logged at start.
    #[map(default)]
    pub notices: Vec<String>,
    /// The standards an account of this kind provides, each an id of [`crate::standard`]: what it
    /// can be used as. Empty: only this harness takes it.
    #[map(default)]
    pub provides: Vec<String>,
    /// The account is an API key or auth token, read by its key's rate-limit headers, not a sign-in.
    #[map(default)]
    pub key: bool,
    /// How a running harness takes a renewed credential of the kind; absent when nobody measured it.
    pub takes_renewed: Option<TakesRenewed>,
}

impl AccountKindInfo {
    /// A kind `id` named `title`, with an empty settings object, no endpoint, none of the flags and
    /// no notice.
    #[must_use]
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: String::new(),
            settings: empty_settings(),
            endpoints: Vec::new(),
            rotates: false,
            history_portable: false,
            state_dir: false,
            renews: false,
            notices: Vec::new(),
            provides: Vec::new(),
            key: false,
            takes_renewed: None,
        }
    }

    /// The same kind, marked (or not) as an API key or auth token, read by its key's rate-limit headers and not a
    /// sign-in.
    #[must_use]
    pub fn key(mut self, key: bool) -> Self {
        self.key = key;
        self
    }

    /// The same kind, providing these standards.
    #[must_use]
    pub fn provides<S: Into<String>>(mut self, standards: impl IntoIterator<Item = S>) -> Self {
        self.provides = standards.into_iter().map(Into::into).collect();
        self
    }

    /// The kind every provider lists: the harness's own login, where it runs. It rotates, since
    /// whether it does is unmeasured, and it is not held exclusively because the host cannot see the
    /// person's own terminal on it.
    #[must_use]
    pub fn harness_login() -> Self {
        let mut kind = Self::new(HARNESS_LOGIN, "The harness's own login");
        kind.description = String::from(
            "Nothing is handed over and nothing is cleared: the harness uses the login it already has \
             where it runs. The account counts use and limits.",
        );
        kind.rotates = true;
        kind
    }
}

/// A standard a harness starts on, and how each credential of it is applied to the program.
///
/// `slots` are the ways an account of the standard reaches the harness: one for each credential key
/// the standard carries that this harness takes. Each names the harness's own kind that applies it
/// ([`AcceptedSlot::kind`]), so an account made elsewhere starts the same way as one the harness
/// made.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct Accepted {
    /// The standard, an id of [`crate::standard`] or the provider's own.
    pub standard: String,
    /// How each credential key of it is applied.
    #[map(default)]
    pub slots: Vec<AcceptedSlot>,
}

impl Accepted {
    /// A standard with no slot yet.
    #[must_use]
    pub fn new(standard: impl Into<String>) -> Self {
        Self {
            standard: standard.into(),
            slots: Vec::new(),
        }
    }

    /// The same, with this slot.
    #[must_use]
    pub fn slot(mut self, slot: AcceptedSlot) -> Self {
        self.slots.push(slot);
        self
    }
}

/// How the credential `credential` of a standard reaches a harness.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct AcceptedSlot {
    /// The credential key of the standard ([`crate::standard::StandardInfo::credentials`]).
    pub credential: String,
    /// The harness's own kind that applies it: a grant of the standard is run as a grant of this
    /// kind, with the same credential.
    pub kind: String,
    /// The environment variable the credential is set in, when it is.
    pub variable: Option<String>,
    /// The file in the harness's directory the credential's text is written to, when it is a login
    /// file.
    pub file: Option<String>,
    /// The setting of [`kind`](Self::kind) that holds the account's `base_url`, when the harness's
    /// endpoint can move; an account that names a `base_url` for a harness with none is refused.
    pub base_url_setting: Option<String>,
    /// The environment variable the base URL ends up in, when it is one.
    pub base_url_variable: Option<String>,
    /// The environment variable naming the harness's private directory (the grant's `state_dir`),
    /// when the credential is kept in one.
    pub dir_variable: Option<String>,
    /// Settings of [`kind`](Self::kind) the standard fixes, as a map of name to text.
    #[map(default)]
    pub settings: BTreeMap<String, String>,
}

impl AcceptedSlot {
    /// A slot for `credential`, applied by the harness's kind `kind`, with nothing else said.
    #[must_use]
    pub fn new(credential: impl Into<String>, kind: impl Into<String>) -> Self {
        Self {
            credential: credential.into(),
            kind: kind.into(),
            variable: None,
            file: None,
            base_url_setting: None,
            base_url_variable: None,
            dir_variable: None,
            settings: BTreeMap::new(),
        }
    }

    /// The same, set in the environment variable `variable`.
    #[must_use]
    pub fn variable(mut self, variable: impl Into<String>) -> Self {
        self.variable = Some(variable.into());
        self
    }

    /// The same, written to `file` in the harness's directory.
    #[must_use]
    pub fn file(mut self, file: impl Into<String>) -> Self {
        self.file = Some(file.into());
        self
    }

    /// The same, with the base URL in the setting `setting`, which reaches `variable`.
    #[must_use]
    pub fn base_url(mut self, setting: impl Into<String>, variable: Option<&str>) -> Self {
        self.base_url_setting = Some(setting.into());
        self.base_url_variable = variable.map(String::from);
        self
    }

    /// The same, with the directory named by `variable`.
    #[must_use]
    pub fn dir_variable(mut self, variable: impl Into<String>) -> Self {
        self.dir_variable = Some(variable.into());
        self
    }

    /// The same, with the setting `name` fixed to `value`.
    #[must_use]
    pub fn fixed(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.settings.insert(name.into(), value.into());
        self
    }
}

impl AccountCatalog {
    /// Why an account is not one this harness takes: `Ok` when its kind is listed, or when it
    /// provides a standard the harness accepts. A grant's credentials are read when it is
    /// applied.
    ///
    /// # Errors
    ///
    /// `GUATIAO_ERR_BAD_VALUE`, saying which standards the harness accepts and which the account
    /// provides (ids, never values).
    pub fn accepts_reference(&self, account: &AccountRef) -> Result<(), ProviderError> {
        account.check_id()?;
        if self.kind(&account.kind).is_some() {
            return Ok(());
        }
        self.accepted_by(&account.provides).map(|_| ())
    }

    /// The first standard of `provides` this catalog accepts, in the catalog's own order of
    /// preference, with how it is applied.
    ///
    /// # Errors
    ///
    /// `GUATIAO_ERR_BAD_VALUE`: a name that is not a standard id, or none accepted (the message
    /// lists both sets of ids and no value).
    pub fn accepted_by(&self, provides: &[String]) -> Result<&Accepted, ProviderError> {
        if provides.iter().any(|p| !crate::standard::is_standard(p)) {
            return Err(ProviderError::bad_value(
                "the account names a standard that is not an id",
            ));
        }
        if let Some(accepted) = self
            .accepts
            .iter()
            .find(|accepted| provides.contains(&accepted.standard))
        {
            return Ok(accepted);
        }
        let list = |ids: Vec<&str>| {
            if ids.is_empty() {
                String::from("none")
            } else {
                ids.join(", ")
            }
        };
        Err(ProviderError::bad_value(&alloc::format!(
            "this harness takes no account of that kind: it accepts {}, and the account provides {}",
            list(self.accepts.iter().map(|a| a.standard.as_str()).collect()),
            list(provides.iter().map(String::as_str).collect()),
        )))
    }
}

/// A URL a kind talks to.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct EndpointSlot {
    /// The kind's text setting holding an absolute URL; absent when the harness fixes it.
    pub key: Option<String>,
    /// What it is for: [`MODEL_API`], [`AUTH`], [`PROXY`] or [`SERVICE`].
    pub purpose: String,
    /// The URL used when the setting is absent.
    pub default: Option<String>,
}

impl EndpointSlot {
    /// A slot for `purpose`, fixed by the harness and with no known default.
    #[must_use]
    pub fn new(purpose: impl Into<String>) -> Self {
        Self {
            key: None,
            purpose: purpose.into(),
            default: None,
        }
    }

    /// The same slot, set by the text setting `key`.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// The same slot, defaulting to `url`.
    #[must_use]
    pub fn default_url(mut self, url: impl Into<String>) -> Self {
        self.default = Some(url.into());
        self
    }
}

/// One way a person signs in to make an account.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct LoginMethodInfo {
    /// Its id, such as `subscription`.
    pub id: String,
    /// Its name for people.
    pub title: String,
    /// What it does, for people.
    #[map(default)]
    pub description: String,
    /// The kind of account it makes: one of the catalog's kinds.
    pub produces: String,
    /// A schema of what is asked before it runs (an email, an issuer); an empty object asks nothing.
    #[map(default = empty_settings())]
    pub inputs: Value,
    /// The steps it relays, in the order they can come: [`OPEN_URL`], [`USER_CODE`], [`ASK`],
    /// [`PASTE_CODE`].
    #[map(default)]
    pub steps: Vec<String>,
    /// Whether it works through a spawner that is not local. A loopback callback needs the person's
    /// browser on the machine where the CLI runs, so it is `false` unless the CLI offers a code to
    /// paste or a device code.
    #[map(default)]
    pub remote: bool,
}

impl LoginMethodInfo {
    /// A method `id` named `title`, making `produces`, asking nothing first, relaying no step and
    /// not remote.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        produces: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: String::new(),
            produces: produces.into(),
            inputs: empty_settings(),
            steps: Vec::new(),
            remote: false,
        }
    }
}

/// A sign-in to run, for [`AccountProvider::login`](crate::AccountProvider::login).
#[derive(ToValue, FromValue, Schema, Clone, PartialEq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct LoginRequest {
    /// One of the catalog's [`LoginMethodInfo::id`].
    pub method: String,
    /// The answers to the method's `inputs` schema.
    #[map(default = empty_settings())]
    pub inputs: Value,
    /// The settings of the account being signed in again, as [`AccountGrant::settings`]: an object
    /// the produced kind's catalog schema accepts. Empty for a first sign-in that has none.
    #[map(default = empty_settings())]
    pub settings: Value,
    /// A private directory where the harness runs, made by the host, where the CLI runs and writes
    /// what it signs in with. The host removes it however the login ended.
    pub state_dir: String,
    /// The most the whole login may take.
    #[map(default = DEFAULT_LOGIN_TIMEOUT_MS)]
    pub timeout_ms: u64,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("method", &self.method)
            .field("inputs", &SettingNames(&self.inputs))
            .field("settings", &SettingNames(&self.settings))
            .field("state_dir", &self.state_dir)
            .field("timeout_ms", &self.timeout_ms)
            .finish()
    }
}

impl LoginRequest {
    /// Runs `method` in `state_dir`, asking no inputs, for at most [`DEFAULT_LOGIN_TIMEOUT_MS`].
    #[must_use]
    pub fn new(method: impl Into<String>, state_dir: impl Into<String>) -> Self {
        Self {
            method: method.into(),
            inputs: empty_settings(),
            settings: empty_settings(),
            state_dir: state_dir.into(),
            timeout_ms: DEFAULT_LOGIN_TIMEOUT_MS,
        }
    }

    /// The same request, with these inputs.
    #[must_use]
    pub fn inputs(mut self, inputs: Value) -> Self {
        self.inputs = inputs;
        self
    }

    /// The same request, signing in again an account that has these settings.
    #[must_use]
    pub fn settings(mut self, settings: Value) -> Self {
        self.settings = settings;
        self
    }

    /// The same request, ending after `ms`.
    #[must_use]
    pub const fn timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = ms;
        self
    }
}

/// The account a sign-in made, from [`AccountProvider::login`](crate::AccountProvider::login). The host
/// stores it as an account of `kind`.
#[derive(ToValue, FromValue, Schema, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct LoginOutcome {
    /// The kind made: the method's `produces`.
    pub kind: String,
    /// Its non-secret settings.
    #[map(default = empty_settings())]
    pub settings: Value,
    /// What the login wrote or was given, read from the files it wrote.
    #[map(default)]
    pub credentials: Secret<Credentials>,
    /// A name for people the provider learned (an email address), when it did.
    pub label: Option<String>,
    /// When the credentials stop working, as an RFC 3339 time, when known.
    pub expires_at: Option<String>,
    /// Whether the provider verified the login with a call that spends nothing.
    #[map(default)]
    pub checked: bool,
}

impl fmt::Debug for LoginOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginOutcome")
            .field("kind", &self.kind)
            .field("settings", &SettingNames(&self.settings))
            .field("credentials", &self.credentials)
            .field("label", &self.label)
            .field("expires_at", &self.expires_at)
            .field("checked", &self.checked)
            .finish()
    }
}

impl LoginOutcome {
    /// An account of `kind` with these credentials, no settings or label, not checked.
    #[must_use]
    pub fn new(kind: impl Into<String>, credentials: Credentials) -> Self {
        Self {
            kind: kind.into(),
            settings: empty_settings(),
            credentials: Secret::new(credentials),
            label: None,
            expires_at: None,
            checked: false,
        }
    }
}

/// An account to renew, for [`AccountProvider::renew`](crate::AccountProvider::renew).
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct RenewRequest {
    /// The account, with the credentials the host holds.
    pub account: AccountGrant,
}

impl RenewRequest {
    /// A request to renew `account`.
    #[must_use]
    pub const fn new(account: AccountGrant) -> Self {
        Self { account }
    }
}

/// What a renewal did, from [`AccountProvider::renew`](crate::AccountProvider::renew).
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct RenewReport {
    /// The credentials after the renewal, when it made new ones; absent when nothing changed.
    pub credentials: Option<Secret<Credentials>>,
    /// When the credentials now stop working, as an RFC 3339 time, when known.
    pub expires_at: Option<String>,
    /// Why nothing was renewed (not within the harness's renewal window, say), when so. It shows no
    /// credential.
    pub not_renewed_because: Option<String>,
}

impl RenewReport {
    /// A renewal that made `credentials`.
    #[must_use]
    pub fn renewed(credentials: Credentials) -> Self {
        Self {
            credentials: Some(Secret::new(credentials)),
            expires_at: None,
            not_renewed_because: None,
        }
    }

    /// A renewal that changed nothing, for `reason`.
    #[must_use]
    pub fn unchanged(reason: impl Into<String>) -> Self {
        Self {
            credentials: None,
            expires_at: None,
            not_renewed_because: Some(reason.into()),
        }
    }
}

/// A kept login to make a session's copy of, for [`AccountProvider::session_copy`](crate::AccountProvider::session_copy).
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct SessionCopyRequest {
    /// The account, with the credentials the host keeps.
    pub account: AccountGrant,
}

impl SessionCopyRequest {
    /// A request for a session's copy of `account`.
    #[must_use]
    pub const fn new(account: AccountGrant) -> Self {
        Self { account }
    }
}

/// A session's copy of a login, from [`AccountProvider::session_copy`](crate::AccountProvider::session_copy): what a
/// harness is started on in the place of the kept credentials.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct SessionCopy {
    /// The credentials of the session's grant, under the same keys as the kept ones.
    pub credentials: Secret<Credentials>,
    /// When the copy stops working, as an RFC 3339 time, when known.
    pub expires_at: Option<String>,
}

impl SessionCopy {
    /// A copy holding `credentials`, its end unknown.
    #[must_use]
    pub fn new(credentials: Credentials) -> Self {
        Self {
            credentials: Secret::new(credentials),
            expires_at: None,
        }
    }
}

/// Credentials an account provider found renewed, reported through [`AccountKeeper::renewed`].
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct AccountRenewal {
    /// The account's id.
    pub id: String,
    /// The revision of the grant the renewal replaces.
    pub from_revision: u64,
    /// The credentials now, whole: every key of the grant.
    pub credentials: Secret<Credentials>,
    /// When they stop working, as an RFC 3339 time, when known.
    pub expires_at: Option<String>,
    /// Counts what happened to this account, renewals and losses together, from 1, without a gap
    /// or a repeat for as long as the provider lives, so the host orders chained rotations by it.
    /// The same event reaches every keeper that is live for the account and carries the same
    /// sequence: the host deduplicates by (account, sequence).
    pub sequence: u64,
}

impl AccountRenewal {
    /// A renewal of the account `id`, which replaces `from_revision`.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        from_revision: u64,
        sequence: u64,
        credentials: Credentials,
    ) -> Self {
        Self {
            id: id.into(),
            from_revision,
            credentials: Secret::new(credentials),
            expires_at: None,
            sequence,
        }
    }
}

/// A login an account provider found lost, reported through [`AccountKeeper::lost`].
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct AccountLoss {
    /// The account's id.
    pub id: String,
    /// Why, for people; it shows no credential.
    pub reason: String,
    /// As [`AccountRenewal::sequence`]: one count for the account's renewals and losses.
    pub sequence: u64,
}

impl AccountLoss {
    /// The account `id` is lost, for `reason`.
    #[must_use]
    pub fn new(id: impl Into<String>, sequence: u64, reason: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            reason: reason.into(),
            sequence,
        }
    }
}

/// Where an account provider reports what happens to an account's credentials behind the host's
/// back. The host implements it and hands one to [`watch`](crate::AccountProvider::watch) and to
/// [`usage`](crate::AccountProvider::usage); the provider owns it from then on, and destroys it when
/// the watch stops or the call returns.
///
/// **Every live keeper of the account hears each event**, not the first to ask. An event carries a
/// sequence the provider counts per account; **the host deduplicates by (account, sequence)** and
/// orders chained rotations by it, so a keeper that hears an event twice, or two keepers of one
/// host that hear it once each, store it once.
///
/// A watch looks at an account's files through the spawner (every `renew_poll_ms`, 30000 by
/// default) and reports a changed file here. A file deleted or blanked is [`lost`](Self::lost),
/// never [`renewed`](Self::renewed).
#[guatiao::kind(object, name = "account_keeper")]
pub trait AccountKeeper: Send + Sync {
    /// The harness renewed the credentials. The host stores them only when they are newer.
    fn renewed(&self, renewal: AccountRenewal) -> Result<(), ProviderError>;

    /// The harness lost the login (a refused refresh blanked or deleted its file). The blank copy
    /// is never reported as a renewal.
    fn lost(&self, loss: AccountLoss) -> Result<(), ProviderError>;
}

/// A page the person is asked to open, for [`LoginPrompter::open_url`].
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct OpenUrl {
    /// The page, as the CLI printed it.
    pub url: String,
    /// The one-time code the person confirms there, when the CLI printed one.
    pub user_code: Option<String>,
    /// How long the page and code stay good, in milliseconds, when known.
    pub expires_ms: Option<u64>,
}

impl OpenUrl {
    /// Open `url`, with no code.
    #[must_use]
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            user_code: None,
            expires_ms: None,
        }
    }
}

/// A form the person fills, for [`LoginPrompter::ask`].
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct LoginForm {
    /// What it asks, for people.
    pub title: String,
    /// A schema of the fields. A secret is a property marked `writeOnly` and `x-sensitive`, and the
    /// host answers it in [`LoginAnswer::secrets`].
    #[map(default = empty_settings())]
    pub schema: Value,
}

impl LoginForm {
    /// A form titled `title` for `schema`.
    #[must_use]
    pub fn new(title: impl Into<String>, schema: Value) -> Self {
        Self {
            title: title.into(),
            schema,
        }
    }

    /// A form titled `title` that asks for one secret text, which the host answers in
    /// [`LoginAnswer::secrets`] under `key`.
    #[must_use]
    pub fn secret(title: impl Into<String>, key: &str) -> Self {
        Self::secret_field(
            title,
            guatiao::schema::FieldBuilder::new(key, guatiao::schema::KindBuilder::string()),
        )
    }

    /// A form titled `title` with one required secret text field under `key`.
    /// `label` and `description` are shown with the field, and the host answers in
    /// [LoginAnswer::secrets].
    #[must_use]
    pub fn secret_described(
        title: impl Into<String>,
        key: &str,
        label: &str,
        description: &str,
    ) -> Self {
        Self::secret_field(
            title,
            guatiao::schema::FieldBuilder::new(key, guatiao::schema::KindBuilder::string())
                .title(label)
                .description(description),
        )
    }

    fn secret_field(title: impl Into<String>, field: guatiao::schema::FieldBuilder) -> Self {
        let schema = guatiao::schema::SchemaBuilder::new()
            .field(field.sensitive().required())
            .finish()
            .expect("a schema of one field builds");
        Self::new(title, schema)
    }
}

/// What the person answered, from [`LoginPrompter::ask`].
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq)]
#[map(crate = ::guatiao)]
#[non_exhaustive]
pub struct LoginAnswer {
    /// The values of the fields that are not secrets, an object.
    #[map(default = empty_settings())]
    pub values: Value,
    /// The values of the sensitive fields, by property name.
    #[map(default)]
    pub secrets: Secret<Credentials>,
}

impl LoginAnswer {
    /// An answer with these values and secrets.
    #[must_use]
    pub fn new(values: Value, secrets: Credentials) -> Self {
        Self {
            values,
            secrets: Secret::new(secrets),
        }
    }
}

/// How a login relays its steps to the person. The host implements it, hands one to
/// [`login`](crate::AccountProvider::login) and renders each call; the provider owns it from then on and
/// destroys it when the login ends. `ask` goes sealed from the person's frontend to where the
/// provider runs, never through a model, a channel the agent reads or a log.
///
/// When the person cancels, every call answers `GUATIAO_ERR_GONE` and `cancelled` is true.
#[guatiao::kind(object, name = "login_prompter")]
pub trait LoginPrompter: Send + Sync {
    /// Shows `text`, a line the CLI printed that the person should read.
    fn say(&self, text: &str) -> Result<(), ProviderError>;

    /// Asks the person to open a page, and to confirm a code there.
    fn open_url(&self, open: OpenUrl) -> Result<(), ProviderError>;

    /// Asks the person to fill `form` and waits for the answer.
    fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError>;

    /// Whether the person cancelled the login.
    fn cancelled(&self) -> Result<bool, ProviderError>;
}
