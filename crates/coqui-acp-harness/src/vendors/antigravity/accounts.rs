//! Antigravity's accounts: the automatic `local` account, which is the login Antigravity keeps for itself, and the one way to
//! make it, Antigravity's own sign-in. Whether anyone is signed in is read from the stored login, with no process started;
//! the sign-in runs the program only when no login is stored, relays the page it prints and a code it asks for, and ends once
//! the login is stored.

use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::time::Duration;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use crate::ThroughSpawner;
use crate::antigravity::{
    self, AcpModel, AgyLogin, Cause, ClientSource, Keyring, LoginError, LoginReading,
    LoginSettings, SignedIn, Step, has_stored_login, list_models,
};
use crate::cli::{Cli, Next, address_in, plain};
use crate::process::Launch;
use crate::stdio::login::{self, Ctx};
use crate::stdio::{StdioAccountSettings, StdioAccounts};
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::guatiao::{FromValue, Schema, Status, ToValue};
use coqui_acp_api::{
    ASK, AccountKeeper, AccountModelsQuery, AccountOffer, AccountProvider, AccountProviderInfo,
    AccountRef, AccountUsage, AccountUsageQuery, AccountWatch, Credentials, Environment,
    HARNESS_LOGIN, LoginForm, LoginMethodInfo, LoginOutcome, LoginPrompter, LoginRequest,
    ModelListing, OPEN_URL, OpenUrl, ProcessSpawner, RenewReport, RenewRequest, SignedInCheck,
    SignedInQuery, WatchRequest,
};

use super::{DEF, STDIO};

/// The way to sign in: Antigravity's own sign-in, run only when no login is stored.
pub const SIGN_IN: &str = "sign_in";

/// How long a sign-in waits for each piece of the program's output before it looks at the stored login again.
const PIECE_WAIT: Duration = Duration::from_millis(100);

/// The most of one line of the program's output that is kept while it has no end.
const LINE_LIMIT: usize = 1 << 16;

/// Antigravity's accounts, as a provider of `account_provider` under the id `antigravity_accounts`.
#[derive(Debug, coqui_acp_api::guatiao::Provider)]
#[provider(
    AccountProvider,
    id = "antigravity_accounts",
    config = AgySettings,
    new = AntigravityAccounts::unconfigured,
    crate = ::coqui_acp_api::guatiao
)]
pub struct AntigravityAccounts {
    inner: StdioAccounts,
    settings: AgySettings,
    /// The models `agy models` last listed, and when.
    listed: Mutex<Option<(Instant, ModelListing)>>,
}

/// How long the models `agy models` listed are kept.
const LISTED_FOR: Duration = Duration::from_secs(600);

impl From<AgySettings> for AntigravityAccounts {
    fn from(settings: AgySettings) -> Self {
        let mut stdio = StdioAccountSettings::new();
        stdio.executable.clone_from(&settings.executable);
        stdio.renew_poll_ms = settings.renew_poll_ms;
        stdio.command_timeout_ms = settings.command_timeout_ms;
        Self {
            inner: StdioAccounts::new(&STDIO, stdio),
            settings,
            listed: Mutex::new(None),
        }
    }
}

impl AntigravityAccounts {
    /// A provider configured as `settings` say.
    #[must_use]
    pub fn new(settings: AgySettings) -> Self {
        settings.into()
    }

    fn unconfigured() -> Self {
        Self::new(AgySettings::default())
    }
}

/// The ways to sign in.
fn logins() -> Vec<LoginMethodInfo> {
    let mut method = LoginMethodInfo::new(SIGN_IN, "Sign in to Antigravity", HARNESS_LOGIN);
    method.description = "Runs Antigravity's own sign-in and opens Google's page for it, then reads the login it stores. When a login is already stored, nothing is run.".to_string();
    method.steps = alloc::vec![OPEN_URL.to_string(), ASK.to_string()];
    // The page shows a code to paste, so any browser will do.
    method.remote = true;
    alloc::vec![method]
}

impl coqui_acp_api::AccountProviderOffers for AntigravityAccounts {}

impl AccountProvider for AntigravityAccounts {
    fn describe(&self) -> Result<AccountProviderInfo, ProviderError> {
        let mut info = AccountProviderInfo::new("Antigravity accounts");
        info.description = "Antigravity keeps its own login; this provider reads who is signed in from it, and runs Antigravity's sign-in when no one is.".to_string();
        Ok(info)
    }

    fn offers(&self) -> Result<AccountOffer, ProviderError> {
        let mut offer = self.inner.offers()?;
        offer.logins = logins();
        Ok(offer)
    }

    fn provides(&self, account: AccountRef) -> Result<Vec<String>, ProviderError> {
        self.inner.provides(account)
    }

    fn login(
        &self,
        request: LoginRequest,
        spawner: Object<dyn ProcessSpawner>,
        prompter: Object<dyn LoginPrompter>,
    ) -> Result<LoginOutcome, ProviderError> {
        if request.method != SIGN_IN {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_BAD_VALUE,
                "Antigravity offers no such way to sign in",
            ));
        }
        let stored = reader(&self.settings);
        if let Some(signed) = signed_in(&stored) {
            return Ok(outcome(&signed));
        }
        let settings = self.settings.clone();
        let dir = request.state_dir;
        login::run(spawner, prompter, request.timeout_ms, move |ctx| {
            sign_in(ctx, &settings, &dir, &stored)
        })
    }

    fn renew(
        &self,
        request: RenewRequest,
        spawner: Object<dyn ProcessSpawner>,
    ) -> Result<RenewReport, ProviderError> {
        self.inner.renew(request, spawner)
    }

    fn watch(
        &self,
        request: WatchRequest,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<Object<dyn AccountWatch>, ProviderError> {
        self.inner.watch(request, spawner, keeper)
    }

    fn usage(
        &self,
        query: AccountUsageQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<AccountUsage, ProviderError> {
        self.inner.usage(query, spawner, keeper)
    }

    fn models(
        &self,
        query: AccountModelsQuery,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
    ) -> Result<ModelListing, ProviderError> {
        // The program lists its models with a command of its own, so the automatic account's models are known with nothing
        // started; any other account is the harness's to answer.
        if query.account.kind != HARNESS_LOGIN {
            return self.inner.models(query, spawner, keeper);
        }
        query.account.check_id()?;
        drop(keeper);
        let mut held = lock(&self.listed);
        if let Some((at, listing)) = held.as_ref()
            && at.elapsed() < LISTED_FOR
        {
            return Ok(listing.clone());
        }
        let spawn = ThroughSpawner::shared(Arc::new(spawner));
        let listing = list_models(
            &spawn,
            &self.settings.program(),
            Duration::from_millis(self.settings.command_timeout_ms),
        );
        if listing.known {
            *held = Some((Instant::now(), listing.clone()));
        }
        Ok(listing)
    }

    fn signed_in(&self, query: SignedInQuery) -> Result<SignedInCheck, ProviderError> {
        Ok(stored_login(&self.settings, query.environment.expose()))
    }
}

/// Whether a whole sign-in is stored where `settings` say it is read (its home, its `.gemini` folder, its keyring), with the home the
/// query's environment names when the settings name none. Nothing is refreshed, requested or started, and the answer names no path.
fn stored_login(settings: &AgySettings, environment: &Environment) -> SignedInCheck {
    let mut reading = LoginSettings::new()
        .keyring(if settings.keyring {
            Keyring::Os
        } else {
            Keyring::Off
        })
        .keyring_timeout(Duration::from_millis(settings.keyring_timeout_ms));
    match (&settings.home, &settings.gemini_dir) {
        (Some(home), _) => reading = reading.home(home),
        (None, Some(_)) => {}
        (None, None) => match crate::signed_in::home(environment) {
            Some(home) => reading = reading.home(home),
            None => {
                return SignedInCheck::unknown(
                    "the home folder Antigravity keeps its login under could not be worked out",
                );
            }
        },
    }
    if let Some(dir) = &settings.gemini_dir {
        reading = reading.gemini_dir(dir);
    }
    match has_stored_login(&reading) {
        Ok(true) => SignedInCheck::signed_in(),
        Ok(false) => SignedInCheck::signed_out(
            "Antigravity's keyring entry and its login files under .gemini hold no whole sign-in",
        ),
        Err(error) => SignedInCheck::unknown(match (error.step, error.cause) {
            (Step::Keyring, Cause::Io(std::io::ErrorKind::TimedOut)) => {
                "the keyring did not answer in time"
            }
            (Step::Keyring, _) => "the keyring could not be read",
            _ => "a login file could not be read",
        }),
    }
}

/// The stored login, when one is: a login that cannot be read counts as none here, since the sign-in makes a new one.
fn signed_in(stored: &Arc<Mutex<AgyLogin>>) -> Option<SignedIn> {
    match lock(stored).read(&[]) {
        Ok(LoginReading::SignedIn(signed)) => Some(signed),
        _ => None,
    }
}

/// The automatic `local` account a stored login is, named by its email when the login says it.
fn outcome(signed: &SignedIn) -> LoginOutcome {
    let mut outcome = LoginOutcome::new(HARNESS_LOGIN, Credentials::new());
    outcome.label = signed
        .account
        .email
        .clone()
        .or_else(|| signed.account.name.clone());
    outcome.checked = signed.usage.is_ok();
    outcome
}

/// Runs the program's sign-in in `dir` until a login is stored, relaying the page it prints and a code it asks for.
fn sign_in(
    ctx: &Ctx<'_>,
    settings: &AgySettings,
    dir: &str,
    stored: &Arc<Mutex<AgyLogin>>,
) -> Result<LoginOutcome, ProviderError> {
    let launch = Launch::new(settings.program())
        .args(settings.login_args.iter().map(String::as_str))
        .cwd(dir);
    let child = ctx.spawn(&launch)?;
    let cli = child.input();
    let result = follow(ctx, settings, &cli, stored);
    cli.kill();
    result
}

fn follow(
    ctx: &Ctx<'_>,
    settings: &AgySettings,
    cli: &Arc<Cli>,
    stored: &Arc<Mutex<AgyLogin>>,
) -> Result<LoginOutcome, ProviderError> {
    let hosts: Vec<&str> = settings.login_hosts.iter().map(String::as_str).collect();
    let poll = Duration::from_millis(settings.login_poll_ms);
    let mut looked = Instant::now();
    let mut pending: Vec<u8> = Vec::new();
    let mut opened: Vec<String> = Vec::new();
    loop {
        ctx.check()?;
        let ended = match cli.next(PIECE_WAIT) {
            Next::Piece(piece) => {
                pending.extend_from_slice(&piece.bytes);
                false
            }
            Next::Idle => false,
            Next::Ended => true,
        };
        while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line).into_owned();
            heard(ctx, cli, &line, &hosts, &mut opened)?;
        }
        if pending.len() > LINE_LIMIT {
            pending.clear();
        }
        if ended || looked.elapsed() >= poll {
            looked = Instant::now();
            if let Some(signed) = signed_in(stored) {
                return Ok(outcome(&signed));
            }
        }
        if ended {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_BAD_VALUE,
                "login refused: Antigravity's sign-in ended and no login is stored",
            ));
        }
    }
}

/// One line of the sign-in's output: a page to open is offered to the person once, and a request for the code the page shows
/// is asked of them and typed in.
fn heard(
    ctx: &Ctx<'_>,
    cli: &Cli,
    line: &str,
    hosts: &[&str],
    opened: &mut Vec<String>,
) -> Result<(), ProviderError> {
    if let Some(url) = address_in(line, hosts) {
        if !opened.contains(&url) {
            ctx.open_url(OpenUrl::new(url.clone()))?;
            opened.push(url);
        }
        return Ok(());
    }
    let shown = plain(line);
    if !asks_for_code(&shown) {
        return Ok(());
    }
    let answer = ctx.ask(code_form(shown.trim()))?;
    let code = answer
        .secrets
        .expose()
        .get(CODE)
        .unwrap_or_default()
        .trim()
        .to_owned();
    cli.write(alloc::format!("{code}\n").as_bytes())
        .map_err(|error| {
            ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                &alloc::format!("Antigravity's sign-in does not read its input ({error})"),
            )
        })
}

/// The form that asks for the authorization code the sign-in page shows, which `what` quotes: one secret, answered sealed.
pub(crate) fn code_form(what: &str) -> LoginForm {
    LoginForm::secret_described("Sign in to Antigravity", CODE, "Authorization code", what)
}

/// The field of [`code_form`], and the key the answer holds the code under.
const CODE: &str = "code";

/// Whether a line the sign-in printed asks for the authorization code its page shows.
fn asks_for_code(line: &str) -> bool {
    let line = line.to_ascii_lowercase();
    line.contains("authorization code") && (line.contains("paste") || line.contains("enter"))
}

/// How Antigravity's account provider and its usage reader are configured: the program, how its sign-in is run, and where and
/// how its stored login is read. Every address is Google's own by default and every limit has a default and no floor.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct AgySettings {
    /// The program it signs in and renews with, and whose strings hold the OAuth client a refresh uses: a path, or a name
    /// looked up on the `PATH`. `agy` when absent.
    pub executable: Option<String>,
    /// A search path supplied by the host, used to find `agy` when `executable` is unset.
    /// The process resolves `agy` by name when this path does not find it.
    pub search_path: Option<String>,
    /// How often, in milliseconds, a watch looks at the file an account keeps its login in.
    #[map(default = 30_000)]
    pub renew_poll_ms: u64,
    /// The longest, in milliseconds, a command of the program's own (a renewal) may run.
    #[map(default = 60_000)]
    pub command_timeout_ms: u64,
    /// The arguments that run the program's own sign-in.
    #[map(default = login_args())]
    pub login_args: Vec<String>,
    /// How often, in milliseconds, the stored login is looked at while the sign-in runs.
    #[map(default = 1_000)]
    pub login_poll_ms: u64,
    /// The hosts a page the sign-in prints may be on to be offered to the person; empty offers any page that is not this
    /// computer's.
    #[map(default = login_hosts())]
    pub login_hosts: Vec<String>,
    /// The home whose `.gemini` folder holds the login files. `USERPROFILE` on Windows, else `HOME`, when absent.
    pub home: Option<String>,
    /// The `.gemini` folder itself, in place of `<home>/.gemini`.
    pub gemini_dir: Option<String>,
    /// Whether the operating system's keyring is read for the login (Windows' Credential Manager, the Keychain, the Secret
    /// Service); the files are read either way.
    #[map(default = true)]
    pub keyring: bool,
    /// How long, in milliseconds, the keyring may take to answer before the files are read instead.
    #[map(default = 5_000)]
    pub keyring_timeout_ms: u64,
    /// The program whose strings hold the OAuth client an expired token is refreshed with, in place of `executable`.
    pub client_program: Option<String>,
    /// Google's token endpoint.
    #[map(default = token_url())]
    pub token_url: String,
    /// Google's userinfo endpoint.
    #[map(default = userinfo_url())]
    pub userinfo_url: String,
    /// The Cloud Code service, whatever the sign-in; when absent, `CLOUD_CODE_URL`, else the sign-in's own.
    pub service: Option<String>,
    /// The Cloud Code service of a personal account.
    #[map(default = consumer_service())]
    pub consumer_service: String,
    /// The Cloud Code service of a Google Cloud sign-in.
    #[map(default = gcp_service())]
    pub gcp_service: String,
    /// The `User-Agent` of each request.
    #[map(default = user_agent())]
    pub user_agent: String,
    /// How long, in milliseconds, each request may take, connection included.
    #[map(default = 15_000)]
    pub timeout_ms: u64,
    /// The most of an answer's body that is read, in bytes; an answer past it is malformed.
    #[map(default = 4_194_304)]
    pub max_answer_bytes: u64,
}

fn login_args() -> Vec<String> {
    alloc::vec!["acp".into(), "--login".into()]
}

fn login_hosts() -> Vec<String> {
    alloc::vec!["accounts.google.com".into()]
}

fn token_url() -> String {
    antigravity::TOKEN_URL.into()
}

fn userinfo_url() -> String {
    antigravity::USERINFO_URL.into()
}

fn consumer_service() -> String {
    antigravity::CONSUMER_SERVICE.into()
}

fn gcp_service() -> String {
    antigravity::GCP_SERVICE.into()
}

fn user_agent() -> String {
    antigravity::USER_AGENT.into()
}

impl Default for AgySettings {
    fn default() -> Self {
        Self {
            executable: None,
            search_path: None,
            renew_poll_ms: 30_000,
            command_timeout_ms: 60_000,
            login_args: login_args(),
            login_poll_ms: 1_000,
            login_hosts: login_hosts(),
            home: None,
            gemini_dir: None,
            keyring: true,
            keyring_timeout_ms: 5_000,
            client_program: None,
            token_url: token_url(),
            userinfo_url: userinfo_url(),
            service: None,
            consumer_service: consumer_service(),
            gcp_service: gcp_service(),
            user_agent: user_agent(),
            timeout_ms: 15_000,
            max_answer_bytes: 4_194_304,
        }
    }
}

impl AgySettings {
    /// The program the sign-in runs: `executable`, else `agy` where the search path finds it, else its bare name for the system
    /// to look up.
    fn program(&self) -> String {
        self.executable
            .clone()
            .filter(|program| !program.is_empty())
            .or_else(|| self.found().map(|path| path.to_string_lossy().into_owned()))
            .unwrap_or_else(|| DEF.program.into())
    }

    /// `agy` as the search path the host gave finds it, when it gave one.
    fn found(&self) -> Option<PathBuf> {
        let search = self
            .search_path
            .as_deref()
            .filter(|path| !path.is_empty())?;
        crate::process::find_in(
            search.as_ref(),
            &[],
            &std::env::var("PATHEXT").unwrap_or_default(),
            DEF.program,
        )
    }

    /// Reads the stored login and its usage with the shared reader for these settings.
    ///
    /// `models` gives the session's model ids and names for matching usage buckets.
    /// The reader starts no process. See [AgyLogin::read] for errors.
    ///
    /// # Errors
    ///
    /// The stored login could not be read.
    pub fn read_login(&self, models: &[AcpModel]) -> Result<LoginReading, LoginError> {
        lock(&reader(self)).read(models)
    }

    /// How the stored login is read with these settings.
    fn reading(&self) -> LoginSettings {
        let mut settings = LoginSettings::new()
            .keyring(if self.keyring {
                Keyring::Os
            } else {
                Keyring::Off
            })
            .keyring_timeout(Duration::from_millis(self.keyring_timeout_ms))
            .token_url(self.token_url.as_str())
            .userinfo_url(self.userinfo_url.as_str())
            .consumer_service(self.consumer_service.as_str())
            .gcp_service(self.gcp_service.as_str())
            .user_agent(self.user_agent.as_str())
            .timeout(Duration::from_millis(self.timeout_ms))
            .body(usize::try_from(self.max_answer_bytes).unwrap_or(usize::MAX));
        if let Some(home) = &self.home {
            settings = settings.home(home);
        }
        if let Some(dir) = &self.gemini_dir {
            settings = settings.gemini_dir(dir);
        }
        if let Some(service) = &self.service {
            settings = settings.service(service.as_str());
        }
        let client = self
            .client_program
            .as_ref()
            .or(self.executable.as_ref())
            .filter(|program| !program.is_empty());
        settings.client(match client {
            Some(program) => ClientSource::Program(PathBuf::from(program)),
            None => self
                .found()
                .map_or(ClientSource::Find, ClientSource::Program),
        })
    }

    /// What tells one reader's settings from another's: every field the reading uses.
    fn key(&self) -> String {
        alloc::format!(
            "{:?}",
            (
                (&self.executable, &self.search_path),
                &self.home,
                &self.gemini_dir,
                self.keyring,
                self.keyring_timeout_ms,
                &self.client_program,
                (&self.token_url, &self.userinfo_url, &self.service),
                (&self.consumer_service, &self.gcp_service, &self.user_agent),
                (self.timeout_ms, self.max_answer_bytes),
            )
        )
    }
}

/// The readers of this process, one for each set of settings.
static READERS: Mutex<Vec<(String, Arc<Mutex<AgyLogin>>)>> = Mutex::new(Vec::new());

/// The reader kept in this process for `settings`, made the first time they are asked for.
fn reader(settings: &AgySettings) -> Arc<Mutex<AgyLogin>> {
    let key = settings.key();
    let mut readers = lock(&READERS);
    if let Some((_, reader)) = readers.iter().find(|(each, _)| *each == key) {
        return Arc::clone(reader);
    }
    let reader = Arc::new(Mutex::new(AgyLogin::new(settings.reading())));
    readers.push((key, Arc::clone(&reader)));
    reader
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_offers_its_own_sign_in_and_the_local_account() {
        let offer = AntigravityAccounts::new(AgySettings::default())
            .offers()
            .expect("an offer");
        assert!(offer.local, "{offer:?}");
        assert_eq!(offer.logins.len(), 1);
        assert_eq!(offer.logins[0].id, SIGN_IN);
        assert_eq!(offer.logins[0].title, "Sign in to Antigravity");
        assert_eq!(offer.logins[0].produces, HARNESS_LOGIN);
    }

    #[test]
    fn the_code_form_asks_for_one_required_secret_named_code_and_quotes_what_the_page_says() {
        use coqui_acp_api::guatiao::schema::SchemaRef;

        let form = code_form("Enter the authorization code");
        assert_eq!(form.title, "Sign in to Antigravity");
        let schema = SchemaRef::new(&form.schema).expect("a schema");
        let fields: Vec<_> = schema.fields().collect();
        assert_eq!(fields.len(), 1);
        let code = &fields[0];
        assert_eq!(code.key(), "code");
        assert_eq!(code.title(), "Authorization code");
        assert_eq!(code.description(), "Enter the authorization code");
        assert!(code.is_sensitive());
        assert!(code.is_required());
    }

    /// A keeper that is never told anything.
    struct Deaf;

    impl AccountKeeper for Deaf {
        fn renewed(&self, _: coqui_acp_api::AccountRenewal) -> Result<(), ProviderError> {
            Ok(())
        }

        fn lost(&self, _: coqui_acp_api::AccountLoss) -> Result<(), ProviderError> {
            Ok(())
        }
    }

    fn models_of(accounts: &AntigravityAccounts) -> ModelListing {
        accounts
            .models(
                AccountModelsQuery::new(coqui_acp_api::AccountGrant::new("local", HARNESS_LOGIN)),
                crate::LocalSpawner::new().into_object(),
                Deaf.into_object(),
            )
            .expect("a listing")
    }

    #[test]
    fn a_program_that_is_not_there_has_no_models_to_list() {
        let accounts = AntigravityAccounts::new(AgySettings {
            executable: Some("coqui-acp-no-such-agy-program".into()),
            ..AgySettings::default()
        });
        let listing = models_of(&accounts);
        assert!(!listing.known);
        assert_eq!(
            listing.unknown_kind,
            Some(coqui_acp_api::UnknownKind::NotInstalled)
        );
    }

    #[test]
    #[ignore = "needs Antigravity (agy) installed"]
    fn the_installed_program_lists_its_models_with_nothing_started() {
        let listing = models_of(&AntigravityAccounts::new(AgySettings::default()));
        assert!(listing.known, "{listing:?}");
        assert!(
            listing
                .models
                .iter()
                .any(|model| model.id.contains("argon"))
        );
    }

    #[test]
    fn a_line_that_asks_for_the_code_is_told_from_one_that_does_not() {
        assert!(asks_for_code(
            "Paste the authorization code shown in your browser:"
        ));
        assert!(asks_for_code("Enter the authorization code: "));
        assert!(!asks_for_code("Waiting for you to sign in..."));
        assert!(!asks_for_code("Authorization code submission timed out."));
    }
    #[test]
    fn a_stored_login_is_looked_for_where_the_settings_say_and_the_answer_names_no_path() {
        let folder =
            std::env::temp_dir().join(format!("coqui-acp-agy-signed-in-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let settings = AgySettings {
            gemini_dir: Some(folder.to_string_lossy().into_owned()),
            keyring: false,
            ..AgySettings::default()
        };
        let answer = AntigravityAccounts::new(settings)
            .signed_in(SignedInQuery::new())
            .expect("an answer");
        assert_eq!(answer.state, coqui_acp_api::SignedInState::SignedOut);
        let reason = answer.reason.expect("a reason");
        assert!(
            !reason.contains(&*folder.to_string_lossy()),
            "the answer says where it looked: {reason}"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }
    use coqui_acp_api::guatiao::Value;

    #[test]
    fn an_empty_configuration_is_the_defaults_and_each_field_is_its_own() {
        let parsed = AgySettings::from_value(&Value::from(coqui_acp_api::guatiao::Map::new()))
            .expect("the defaults parse");
        assert_eq!(parsed, AgySettings::default());
        assert_eq!(parsed.login_args, ["acp", "--login"]);
        assert!(parsed.keyring);
        assert_eq!(parsed.token_url, antigravity::TOKEN_URL);
    }

    #[test]
    fn agy_is_found_on_the_search_path_the_host_gave_and_an_explicit_program_wins() {
        let folder = std::env::temp_dir().join(alloc::format!(
            "coqui-acp-agy-search-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&folder).expect("a folder");
        let stand_in = folder.join(alloc::format!("agy{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&stand_in, b"stand-in").expect("written");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755))
                .expect("runnable");
        }
        let searched = AgySettings {
            search_path: Some(folder.to_string_lossy().into_owned()),
            ..AgySettings::default()
        };
        // The control: no search path, and nothing in this process's own is `agy` here.
        assert_eq!(AgySettings::default().found(), None);
        assert_eq!(searched.found().as_deref(), Some(stand_in.as_path()));
        assert_eq!(searched.program(), stand_in.to_string_lossy());
        let explicit = AgySettings {
            executable: Some("/opt/agy".into()),
            ..searched
        };
        assert_eq!(explicit.program(), "/opt/agy");
        std::fs::remove_dir_all(&folder).expect("removed");
    }

    #[test]
    fn a_key_account_never_runs_agy_models_or_reads_the_google_login() {
        use coqui_acp_api::{AccountGrant, standard};
        let accounts = AntigravityAccounts::new(AgySettings {
            executable: Some("coqui-acp-no-such-agy-program".into()),
            keyring: false,
            ..AgySettings::default()
        });
        for grant in [
            AccountGrant::new("g", "gemini-api-key")
                .provides([standard::GEMINI_API])
                .credentials(Credentials::from_iter([("api_key", "AIza-fake")]))
                .state_dir("/some/dir"),
            AccountGrant::new("g", super::super::API_KEY)
                .credentials(Credentials::from_iter([("api_key", "AIza-fake")]))
                .state_dir("/some/dir"),
        ] {
            // Models: coqui-acp-gemini lists them, not `agy models`.
            let models_err = accounts
                .models(
                    AccountModelsQuery::new(grant.clone()),
                    crate::LocalSpawner::new().into_object(),
                    Deaf.into_object(),
                )
                .expect_err("a key account is not owned by antigravity_accounts");
            assert_eq!(
                u32::from(models_err.status),
                u32::from(Status::GUATIAO_ERR_BAD_VALUE)
            );

            // Usage: never reads the Google login for a key account.
            let usage_err = accounts
                .usage(
                    AccountUsageQuery::new(grant.clone()),
                    crate::LocalSpawner::new().into_object(),
                    Deaf.into_object(),
                )
                .expect_err("a key account has no Google-login usage");
            assert_eq!(
                u32::from(usage_err.status),
                u32::from(Status::GUATIAO_ERR_BAD_VALUE)
            );

            assert!(accounts.provides(grant.reference()).is_err());
        }

        // Setting GEMINI_API_KEY in the environment does not count as a Google sign-in.
        let folder =
            std::env::temp_dir().join(format!("coqui-acp-agy-key-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let accounts = AntigravityAccounts::new(AgySettings {
            gemini_dir: Some(folder.to_string_lossy().into_owned()),
            keyring: false,
            ..AgySettings::default()
        });
        let query = SignedInQuery::new()
            .environment(Environment::from_iter([("GEMINI_API_KEY", "AIza-fake")]));
        let answer = accounts.signed_in(query).expect("an answer");
        assert_eq!(answer.state, coqui_acp_api::SignedInState::SignedOut);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn one_reader_is_kept_for_the_same_settings_and_another_for_others() {
        let first = AgySettings {
            home: Some("first-home".into()),
            keyring: false,
            ..AgySettings::default()
        };
        let other = AgySettings {
            home: Some("other-home".into()),
            ..first.clone()
        };
        assert!(Arc::ptr_eq(&reader(&first), &reader(&first.clone())));
        assert!(!Arc::ptr_eq(&reader(&first), &reader(&other)));
        // How the sign-in runs is no part of how the login is read.
        let polled = AgySettings {
            login_poll_ms: 5,
            ..first.clone()
        };
        assert!(Arc::ptr_eq(&reader(&first), &reader(&polled)));
    }
}
