//! The Claude Code account provider against the stand-in: signing in, renewing, watching and reading plan limits, and
//! that it keeps every rule of the kind. A harness applies an account the provider made.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a test names what it uses from std"
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use coqui_acp_api::contract::AccountContract;
use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError, Registry};
use coqui_acp_api::guatiao::{Map, Value};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountLoss, AccountModelsQuery, AccountProvider, AccountRef,
    AccountRenewal, AccountUsageQuery, Credentials, HARNESS_LOGIN, LoginAnswer, LoginForm,
    LoginPrompter, LoginRequest, OpenUrl, ProcessSpawner, RenewRequest, SessionCopyRequest,
    TakesRenewed, WatchRequest,
};
use coqui_acp_claude::harness::event::{Content, Event};
use coqui_acp_claude::{
    AccountSettings, ClaudeAccounts, ClaudeLaunch, ClaudeSession, ClaudeSettings, PlainSpawn,
    accounts,
};
use coqui_acp_harness::LocalSpawner;
use coqui_acp_harness::account::{Accounts, Files};

const CANARY: &str = "sk-canary-7f3a91c04b";

/// A whole pasted code: the authorization code, a `#` and the state.
fn whole() -> String {
    format!("{CANARY}#stand-in-state")
}

/// A code as a phone copies it, up to the `#`.
const CODE_ALONE: &str = "stand-in-code-0123456789abcdefghijklmnop";

/// A code with its state cut off: it has the `#`, so it reaches Claude Code, which refuses it.
fn half() -> String {
    format!("{CANARY}#")
}

fn profile() -> PathBuf {
    let tests = std::env::current_exe().expect("the test knows where it is");
    tests
        .ancestors()
        .skip(1)
        .find(|folder| folder.join("examples").is_dir())
        .expect("a test binary is below target/<profile>, which holds examples/")
        .to_path_buf()
}

fn fake() -> String {
    profile()
        .join("examples")
        .join(format!("fake_claude{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

fn library() -> PathBuf {
    profile().join("examples").join(format!(
        "{}claude_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "coqui-acp-claude-prov-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn provider() -> ClaudeAccounts {
    ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        renew_poll_ms: 100,
        ..AccountSettings::default()
    })
}

fn spawner(dir: &Path) -> Object<dyn ProcessSpawner> {
    LocalSpawner::new().files(dir).into_object()
}

fn credentials_of(pairs: &[(&str, &str)]) -> Credentials {
    pairs.iter().copied().collect()
}

fn log(dir: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join("fake-claude.log"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("a log line"))
        .collect()
}

fn names(entry: &serde_json::Value) -> Vec<String> {
    entry["env_names"]
        .as_array()
        .expect("names")
        .iter()
        .map(|n| n.as_str().expect("a name").to_string())
        .collect()
}

/// A keeper that remembers what it was told.
#[derive(Clone, Default)]
struct Heard {
    renewed: Arc<Mutex<Vec<AccountRenewal>>>,
    lost: Arc<Mutex<Vec<AccountLoss>>>,
}

impl AccountKeeper for Heard {
    fn renewed(&self, renewal: AccountRenewal) -> Result<(), ProviderError> {
        self.renewed.lock().unwrap().push(renewal);
        Ok(())
    }

    fn lost(&self, loss: AccountLoss) -> Result<(), ProviderError> {
        self.lost.lock().unwrap().push(loss);
        Ok(())
    }
}

fn wait_for(what: impl Fn() -> bool) {
    let waited = std::time::Instant::now();
    while !what() && waited.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn login_text(access: &str, refresh: &str, expires_ms: u64) -> String {
    format!(
        r#"{{"claudeAiOauth":{{"accessToken":"{access}","refreshToken":"{refresh}","expiresAt":{expires_ms},"scopes":["user:inference","user:profile"]}}}}"#
    )
}

fn login_grant(dir: &Path, text: &str) -> AccountGrant {
    AccountGrant::new("acct", "claude-login")
        .credentials(credentials_of(&[("credentials_file", text)]))
        .state_dir(dir.to_string_lossy())
}

/// A person at a prompter: answers every secret with `secret` and records what it was shown.
#[derive(Clone)]
struct Person {
    secret: String,
    shown: Arc<Mutex<Vec<String>>>,
}

impl Person {
    fn new(secret: &str) -> Self {
        Self {
            secret: secret.to_string(),
            shown: Arc::default(),
        }
    }
}

impl LoginPrompter for Person {
    fn say(&self, text: &str) -> Result<(), ProviderError> {
        self.shown.lock().unwrap().push(text.to_string());
        Ok(())
    }

    fn open_url(&self, open: OpenUrl) -> Result<(), ProviderError> {
        self.shown.lock().unwrap().push(open.url);
        Ok(())
    }

    fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        let schema = coqui_acp_harness::provider::to_json(&form.schema);
        let mut secrets = Credentials::new();
        for (name, property) in schema["properties"].as_object().expect("fields") {
            assert_eq!(property["writeOnly"], true, "only secrets are asked");
            secrets.insert(name.clone(), self.secret.clone());
        }
        Ok(LoginAnswer::new(
            coqui_acp_api::guatiao::Value::from(coqui_acp_api::guatiao::Map::new()),
            secrets,
        ))
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(false)
    }
}

/// A person who has opened the page and has no code to paste: the form stays unanswered until the sign-in is over.
#[derive(Clone)]
struct Browsing(Person);

impl LoginPrompter for Browsing {
    fn say(&self, text: &str) -> Result<(), ProviderError> {
        self.0.say(text)
    }

    fn open_url(&self, open: OpenUrl) -> Result<(), ProviderError> {
        self.0.open_url(open)
    }

    fn ask(&self, _form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        std::thread::sleep(Duration::from_secs(20));
        Err(ProviderError::new(
            Status::GUATIAO_ERR_GONE,
            "login cancelled",
        ))
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(false)
    }
}

fn near_expiry() -> String {
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        + 60_000;
    format!(
        r#"{{"claudeAiOauth":{{"accessToken":"stand-in-access-1","refreshToken":"stand-in-refresh-1","expiresAt":{soon}}}}}"#
    )
}

#[test]
fn renew_refreshes_a_login_in_its_last_minutes_and_leaves_one_that_is_not_due() {
    let provider = provider();
    let dir = scratch("renew");
    // The harness placed the login in the directory, as it does when it starts on the account.
    let text = near_expiry();
    std::fs::write(dir.join(".credentials.json"), &text).unwrap();
    let grant = AccountGrant::new("acct", "claude-login")
        .credentials(credentials_of(&[("credentials_file", &text)]))
        .state_dir(dir.to_string_lossy())
        .revision(2);
    let report = provider
        .renew(RenewRequest::new(grant.clone()), spawner(&dir))
        .expect("renewed");
    let credentials = report.credentials.expect("a new login");
    let text = credentials
        .expose()
        .get("credentials_file")
        .expect("the file")
        .to_string();
    assert!(text.contains("stand-in-access-2") && !text.contains("stand-in-access-1"));
    assert!(report.expires_at.is_some() && report.not_renewed_because.is_none());

    let far =
        r#"{"claudeAiOauth":{"accessToken":"x","refreshToken":"y","expiresAt":4102444800000}}"#;
    let other = scratch("renew-far");
    std::fs::write(other.join(".credentials.json"), far).unwrap();
    let grant = AccountGrant::new("far", "claude-login")
        .credentials(credentials_of(&[("credentials_file", far)]))
        .state_dir(other.to_string_lossy());
    let report = provider
        .renew(RenewRequest::new(grant), spawner(&other))
        .expect("answered");
    assert!(report.credentials.is_none());
    assert!(
        report
            .not_renewed_because
            .is_some_and(|why| why.contains("five minutes"))
    );
    assert!(
        log(&other).is_empty(),
        "nothing was run for a login that is not due"
    );
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&other);
}

#[test]
fn a_refused_refresh_is_a_lost_login_and_never_a_renewal() {
    for scripted in ["refuse-blank", "refuse-delete"] {
        let provider = provider();
        let dir = scratch(scripted);
        std::fs::write(dir.join("fake-refresh"), scripted).unwrap();
        let text = near_expiry();
        std::fs::write(dir.join(".credentials.json"), &text).unwrap();
        let grant = AccountGrant::new("acct", "claude-login")
            .credentials(credentials_of(&[("credentials_file", &text)]))
            .state_dir(dir.to_string_lossy());
        let error = provider
            .renew(RenewRequest::new(grant), spawner(&dir))
            .expect_err("lost");
        assert_eq!(error.status, Status::GUATIAO_ERR_GONE, "{scripted}");
        assert!(!error.message().is_empty() && !error.message().contains("stand-in"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_kind_with_no_renewal_says_so() {
    let dir = scratch("norenew");
    let grant = AccountGrant::new("acct", "claude-oauth-token")
        .credentials(credentials_of(&[("token", CANARY)]));
    let error = provider()
        .renew(RenewRequest::new(grant), spawner(&dir))
        .expect_err("unsupported");
    assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(!error.message().contains(CANARY));
    let _ = std::fs::remove_dir_all(&dir);
}

fn login(
    provider: &ClaudeAccounts,
    method: &str,
    dir: &Path,
    person: &Person,
) -> Result<coqui_acp_api::LoginOutcome, ProviderError> {
    provider.login(
        LoginRequest::new(method, dir.to_string_lossy()).timeout_ms(300_000),
        spawner(dir),
        person.clone().into_object(),
    )
}

#[test]
fn a_subscription_sign_in_relays_the_page_and_the_code_and_reads_the_login_it_wrote() {
    let dir = scratch("signin");
    let person = Person::new(&whole());
    let outcome = login(&provider(), "subscription", &dir, &person).expect("signed in");
    assert_eq!(outcome.kind, "claude-login");
    assert!(outcome.checked && outcome.expires_at.is_some());
    let file = outcome
        .credentials
        .expose()
        .get("credentials_file")
        .expect("the login")
        .to_string();
    assert!(file.contains("stand-in-access-1"));
    let shown = person.shown.lock().unwrap().clone();
    assert!(
        shown
            .iter()
            .any(|s| s.starts_with("https://claude.com/cai/oauth/authorize?")),
        "{shown:?}"
    );
    let commands = std::fs::read_to_string(dir.join("fake-claude.log")).unwrap();
    assert!(
        !commands.contains(CANARY),
        "the code is in no command line or environment"
    );
    for entry in log(&dir) {
        let seen = names(&entry);
        for variable in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ] {
            assert!(!seen.contains(&variable.to_string()));
        }
    }
    // A code the sign-in refuses is a refused login that names no code and no page.
    let refusing = scratch("signin-refused");
    std::fs::write(refusing.join("fake-login"), "refuse").unwrap();
    let error = login(&provider(), "console", &refusing, &person).expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    assert!(error.message().starts_with("login refused: "));
    assert!(!error.message().contains(CANARY) && !error.message().contains("://"));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&refusing);
}

#[test]
fn a_subscription_sign_in_the_browser_finishes_needs_no_code() {
    let dir = scratch("signin-redirect");
    std::fs::write(dir.join("fake-login"), "callback").unwrap();
    let person = Person::new(&whole());
    let started = std::time::Instant::now();
    let outcome = provider()
        .login(
            LoginRequest::new("subscription", dir.to_string_lossy()).timeout_ms(300_000),
            spawner(&dir),
            Browsing(person.clone()).into_object(),
        )
        .expect("signed in by the browser's redirect, with no code");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(outcome.kind, "claude-login");
    assert!(outcome.checked && outcome.expires_at.is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_subscription_sign_in_accepts_the_claude_ai_authorize_page() {
    let dir = scratch("signin-claude-ai");
    std::fs::write(dir.join("fake-login"), "claude.ai").unwrap();
    let person = Person::new(&whole());
    let outcome = login(&provider(), "subscription", &dir, &person).expect("signed in");
    assert_eq!(outcome.kind, "claude-login");
    let shown = person.shown.lock().unwrap().clone();
    assert!(
        shown
            .iter()
            .any(|s| s.starts_with("https://claude.ai/oauth/authorize?")),
        "{shown:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_sign_in_that_never_ends_after_the_code_fails_within_the_limit_with_its_output() {
    struct TimedPerson {
        inner: Person,
        asked_at: Arc<Mutex<Option<std::time::Instant>>>,
    }

    impl LoginPrompter for TimedPerson {
        fn say(&self, text: &str) -> Result<(), ProviderError> {
            self.inner.say(text)
        }

        fn open_url(&self, open: OpenUrl) -> Result<(), ProviderError> {
            self.inner.open_url(open)
        }

        fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
            let answer = self.inner.ask(form)?;
            *self.asked_at.lock().unwrap() = Some(std::time::Instant::now());
            Ok(answer)
        }

        fn cancelled(&self) -> Result<bool, ProviderError> {
            self.inner.cancelled()
        }
    }

    let dir = scratch("signin-hang");
    std::fs::write(dir.join("fake-login"), "hang").unwrap();
    let bounded = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        login_finish_timeout_ms: 400,
        ..AccountSettings::default()
    });
    let asked_at = Arc::new(Mutex::new(None));
    let prompter = TimedPerson {
        inner: Person::new(&whole()),
        asked_at: Arc::clone(&asked_at),
    };
    let error = bounded
        .login(
            LoginRequest::new("subscription", dir.to_string_lossy()).timeout_ms(30_000),
            spawner(&dir),
            prompter.into_object(),
        )
        .expect_err("must fail within the post-code limit");
    let post_code = asked_at.lock().unwrap().expect("code was asked").elapsed();
    assert!(
        post_code < Duration::from_secs(5),
        "waited past the post-code limit: {post_code:?}"
    );
    assert_ne!(error.status, Status::GUATIAO_ERR_GONE, "{error}");
    assert!(
        error.message().contains("Waiting for the browser callback"),
        "expected stand-in's last output in error: {error}"
    );
    assert!(!error.message().contains(CANARY) && !error.message().contains("://"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_sign_in_completes_when_the_cli_reads_code_state_with_input_kept_open() {
    let dir = scratch("signin-readline");
    std::fs::write(dir.join("fake-login"), "readline").unwrap();
    let provider = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        login_finish_timeout_ms: 30_000,
        ..AccountSettings::default()
    });
    let person = Person::new(&whole());
    let outcome = provider
        .login(
            LoginRequest::new("subscription", dir.to_string_lossy()).timeout_ms(300_000),
            spawner(&dir),
            person.into_object(),
        )
        .expect("sign-in must complete with stdin kept open");
    assert_eq!(outcome.kind, "claude-login");
    assert!(outcome.checked && outcome.expires_at.is_some());

    // An incomplete code without `#state` leaves non-TTY Claude Code waiting; the bounded wait ends it and quotes why.
    let incomplete = scratch("signin-readline-incomplete");
    std::fs::write(incomplete.join("fake-login"), "readline").unwrap();
    let bounded = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        login_finish_timeout_ms: 400,
        ..AccountSettings::default()
    });
    let error = bounded
        .login(
            LoginRequest::new("subscription", incomplete.to_string_lossy()).timeout_ms(30_000),
            spawner(&incomplete),
            Person::new(&half()).into_object(),
        )
        .expect_err("incomplete code must fail within the post-code limit");
    assert!(
        error
            .message()
            .contains("That doesn't look like the full code"),
        "expected Claude Code's refusal in error: {error}"
    );
    assert!(!error.message().contains(CANARY));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&incomplete);
}

#[test]
fn a_refused_code_asks_again_with_the_problem_and_a_whole_code_completes_the_sign_in() {
    struct SequencePerson {
        answers: Vec<Result<String, ProviderError>>,
        descriptions: Arc<Mutex<Vec<Option<String>>>>,
    }

    impl LoginPrompter for SequencePerson {
        fn say(&self, _text: &str) -> Result<(), ProviderError> {
            Ok(())
        }

        fn open_url(&self, _open: OpenUrl) -> Result<(), ProviderError> {
            Ok(())
        }

        fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
            let schema = coqui_acp_harness::provider::to_json(&form.schema);
            let description = schema["properties"]["code"]["description"]
                .as_str()
                .map(str::to_string);
            let mut descriptions = self.descriptions.lock().unwrap();
            let index = descriptions.len();
            descriptions.push(description);
            drop(descriptions);
            let secret = match &self.answers[index] {
                Ok(secret) => secret.clone(),
                Err(error) => return Err(ProviderError::new(error.status, error.message())),
            };
            let mut secrets = Credentials::new();
            secrets.insert("code", secret);
            Ok(LoginAnswer::new(
                coqui_acp_api::guatiao::Value::from(Map::new()),
                secrets,
            ))
        }

        fn cancelled(&self) -> Result<bool, ProviderError> {
            Ok(false)
        }
    }

    let dir = scratch("signin-readline-retry");
    std::fs::write(dir.join("fake-login"), "readline").unwrap();
    let descriptions = Arc::new(Mutex::new(Vec::new()));
    let prompter = SequencePerson {
        answers: vec![Ok(half()), Ok(whole())],
        descriptions: Arc::clone(&descriptions),
    };
    let provider = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        login_finish_timeout_ms: 30_000,
        ..AccountSettings::default()
    });
    let started = std::time::Instant::now();
    let outcome = provider
        .login(
            LoginRequest::new("subscription", dir.to_string_lossy()).timeout_ms(60_000),
            spawner(&dir),
            prompter.into_object(),
        )
        .expect("whole code on second attempt must complete sign-in");
    assert!(
        started.elapsed() < Duration::from_secs(8),
        "waited too long: {:?}",
        started.elapsed()
    );
    assert_eq!(outcome.kind, "claude-login");
    assert!(outcome.checked && outcome.expires_at.is_some());
    let seen = descriptions.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "expected initial ask + one retry: {seen:?}");
    assert!(
        seen[0]
            .as_deref()
            .is_some_and(|text| text.starts_with("The code is long and has a #")),
        "initial form says which code: {seen:?}"
    );
    assert!(
        seen[1]
            .as_deref()
            .is_some_and(|text| text.contains("That doesn't look like the full code")),
        "retry form must carry Claude Code's problem text: {seen:?}"
    );
    let commands = std::fs::read_to_string(dir.join("fake-claude.log")).unwrap();
    assert!(!commands.contains(CANARY));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn three_refused_codes_fail_with_the_problem_well_before_the_post_code_limit() {
    struct CountingPerson {
        secret: String,
        descriptions: Arc<Mutex<Vec<Option<String>>>>,
    }

    impl LoginPrompter for CountingPerson {
        fn say(&self, _text: &str) -> Result<(), ProviderError> {
            Ok(())
        }

        fn open_url(&self, _open: OpenUrl) -> Result<(), ProviderError> {
            Ok(())
        }

        fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
            let schema = coqui_acp_harness::provider::to_json(&form.schema);
            let description = schema["properties"]["code"]["description"]
                .as_str()
                .map(str::to_string);
            self.descriptions.lock().unwrap().push(description);
            let mut secrets = Credentials::new();
            secrets.insert("code", self.secret.clone());
            Ok(LoginAnswer::new(
                coqui_acp_api::guatiao::Value::from(Map::new()),
                secrets,
            ))
        }

        fn cancelled(&self) -> Result<bool, ProviderError> {
            Ok(false)
        }
    }

    let dir = scratch("signin-readline-limit");
    std::fs::write(dir.join("fake-login"), "readline").unwrap();
    let descriptions = Arc::new(Mutex::new(Vec::new()));
    let prompter = CountingPerson {
        secret: half(),
        descriptions: Arc::clone(&descriptions),
    };
    let bounded = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        login_finish_timeout_ms: 30_000,
        ..AccountSettings::default()
    });
    let started = std::time::Instant::now();
    let error = bounded
        .login(
            LoginRequest::new("subscription", dir.to_string_lossy()).timeout_ms(60_000),
            spawner(&dir),
            prompter.into_object(),
        )
        .expect_err("three refused codes must fail");
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(8),
        "waited for the post-code limit instead of failing after three refusals: {elapsed:?}"
    );
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE, "{error}");
    assert!(
        error.message().starts_with("login refused: ")
            && error
                .message()
                .contains("That doesn't look like the full code"),
        "expected refusal with problem text: {error}"
    );
    assert!(!error.message().contains(CANARY));
    let seen = descriptions.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "expected at most 3 attempts: {seen:?}");
    assert!(seen[0].is_some());
    for retry in &seen[1..] {
        assert!(
            retry
                .as_deref()
                .is_some_and(|text| text.contains("That doesn't look like the full code")),
            "retry form must carry problem text: {seen:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_emailed_number_or_a_piece_is_turned_back_unsent_and_a_code_copied_without_its_state_signs_in()
{
    struct Sequence {
        answers: Vec<String>,
        descriptions: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl LoginPrompter for Sequence {
        fn say(&self, _text: &str) -> Result<(), ProviderError> {
            Ok(())
        }

        fn open_url(&self, _open: OpenUrl) -> Result<(), ProviderError> {
            Ok(())
        }

        fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
            let schema = coqui_acp_harness::provider::to_json(&form.schema);
            let mut descriptions = self.descriptions.lock().unwrap();
            let index = descriptions.len();
            descriptions.push((
                form.title.to_string(),
                schema["properties"]["code"]["description"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            ));
            drop(descriptions);
            let mut secrets = Credentials::new();
            secrets.insert("code", self.answers[index].clone());
            Ok(LoginAnswer::new(
                coqui_acp_api::guatiao::Value::from(Map::new()),
                secrets,
            ))
        }

        fn cancelled(&self) -> Result<bool, ProviderError> {
            Ok(false)
        }
    }

    let dir = scratch("signin-readline-emailed");
    std::fs::write(dir.join("fake-login"), "readline").unwrap();
    let descriptions = Arc::new(Mutex::new(Vec::new()));
    let prompter = Sequence {
        answers: vec!["482913".into(), "abcdefghijkl".into(), CODE_ALONE.into()],
        descriptions: Arc::clone(&descriptions),
    };
    let provider = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        login_finish_timeout_ms: 30_000,
        ..AccountSettings::default()
    });
    let outcome = provider
        .login(
            LoginRequest::new("subscription", dir.to_string_lossy()).timeout_ms(60_000),
            spawner(&dir),
            prompter.into_object(),
        )
        .expect("a whole code after two turned-back answers must sign in");
    assert!(outcome.checked && outcome.expires_at.is_some());
    let seen = descriptions.lock().unwrap().clone();
    assert_eq!(seen.len(), 3, "{seen:?}");
    for (title, description) in &seen {
        assert_eq!(title, "Paste the code the page shows after you authorize");
        assert!(
            description.contains("has a # in the middle") && description.contains("claude.ai page")
        );
    }
    assert!(
        seen[1]
            .1
            .starts_with("That is the verification code Claude emailed you."),
        "{seen:?}"
    );
    assert!(
        seen[2].1.starts_with("That is not the whole code."),
        "{seen:?}"
    );
    // Only the whole code reached the program: the number and the partial code were never written to it.
    let read = std::fs::read_to_string(dir.join("fake-stdin.log")).unwrap();
    assert_eq!(
        read.trim(),
        format!("{CODE_ALONE}#stand-in"),
        "the program read: {read}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cancelling_the_form_after_a_refused_code_ends_the_sign_in() {
    struct CancelOnRetry {
        attempts: Arc<Mutex<usize>>,
    }

    impl LoginPrompter for CancelOnRetry {
        fn say(&self, _text: &str) -> Result<(), ProviderError> {
            Ok(())
        }

        fn open_url(&self, _open: OpenUrl) -> Result<(), ProviderError> {
            Ok(())
        }

        fn ask(&self, _form: LoginForm) -> Result<LoginAnswer, ProviderError> {
            let mut attempts = self.attempts.lock().unwrap();
            *attempts += 1;
            if *attempts == 1 {
                let mut secrets = Credentials::new();
                secrets.insert("code", CANARY.to_string());
                Ok(LoginAnswer::new(
                    coqui_acp_api::guatiao::Value::from(Map::new()),
                    secrets,
                ))
            } else {
                Err(ProviderError::new(Status::GUATIAO_ERR_GONE, "cancelled"))
            }
        }

        fn cancelled(&self) -> Result<bool, ProviderError> {
            Ok(false)
        }
    }

    let dir = scratch("signin-readline-cancel");
    std::fs::write(dir.join("fake-login"), "readline").unwrap();
    let attempts = Arc::new(Mutex::new(0));
    let provider = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        login_finish_timeout_ms: 30_000,
        ..AccountSettings::default()
    });
    let started = std::time::Instant::now();
    let error = provider
        .login(
            LoginRequest::new("subscription", dir.to_string_lossy()).timeout_ms(60_000),
            spawner(&dir),
            CancelOnRetry {
                attempts: Arc::clone(&attempts),
            }
            .into_object(),
        )
        .expect_err("cancelling retry form must end sign-in");
    assert!(started.elapsed() < Duration::from_secs(8));
    assert_eq!(*attempts.lock().unwrap(), 2);
    assert_eq!(error.status, Status::GUATIAO_ERR_GONE, "{error}");
    assert!(error.message().contains("login cancelled"), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_api_key_and_a_gateway_token_are_not_this_providers_and_every_verb_refuses_them() {
    let dir = scratch("keys-refused");
    let provider = provider();
    let offer = provider.offers().expect("offered");
    let kinds: Vec<&str> = offer.kinds.iter().map(|kind| kind.id.as_str()).collect();
    assert_eq!(
        kinds,
        ["claude-login", "claude-console", "claude-oauth-token"]
    );
    let ways: Vec<&str> = offer.logins.iter().map(|way| way.id.as_str()).collect();
    assert_eq!(ways, ["subscription", "console"]);
    let bad = Status::GUATIAO_ERR_BAD_VALUE;
    for (kind, key, method) in [
        ("anthropic-api-key", "api_key", "api-key"),
        ("anthropic-auth-token", "auth_token", "auth-token"),
    ] {
        assert!(!offer.reports_usage(kind), "{kind}");
        let grant = || {
            AccountGrant::new("k", kind)
                .credentials(credentials_of(&[(key, CANARY)]))
                .state_dir(dir.to_string_lossy())
        };
        let error = provider
            .provides(AccountRef::new("k", kind))
            .expect_err("provides");
        assert_eq!(error.status, bad, "{kind}");
        let error = provider
            .renew(RenewRequest::new(grant()), spawner(&dir))
            .expect_err("renew");
        assert_eq!(error.status, bad, "{kind}");
        let watched = provider.watch(
            WatchRequest::new(grant()),
            spawner(&dir),
            Heard::default().into_object(),
        );
        assert_eq!(watched.map(|_| ()).expect_err("watch").status, bad);
        let usage = provider.usage(
            AccountUsageQuery::new(grant()),
            spawner(&dir),
            Heard::default().into_object(),
        );
        assert_eq!(usage.expect_err("usage").status, bad, "{kind}");
        let models = provider.models(
            AccountModelsQuery::new(grant()),
            spawner(&dir),
            Heard::default().into_object(),
        );
        assert_eq!(models.expect_err("models").status, bad, "{kind}");
        let error = login(&provider, method, &dir, &Person::new(&whole())).expect_err("login");
        assert_eq!(error.status, bad, "{method}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_method_it_cannot_run_is_unsupported_with_the_reason_and_an_unknown_one_is_bad_value() {
    let dir = scratch("methods");
    let error = login(
        &provider(),
        "long-lived-token",
        &dir,
        &Person::new(&whole()),
    )
    .expect_err("unsupported");
    assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(error.message().contains("terminal"));
    let error =
        login(&provider(), "no-such-method", &dir, &Person::new(&whole())).expect_err("unknown");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renew_answers_a_login_newer_than_the_grant_as_the_renewal_it_is() {
    let provider = provider();
    let dir = scratch("newer");
    let held =
        r#"{"claudeAiOauth":{"accessToken":"a1","refreshToken":"r1","expiresAt":4102444800000}}"#;
    let newer =
        r#"{"claudeAiOauth":{"accessToken":"a2","refreshToken":"r2","expiresAt":4102444900000}}"#;
    // The harness renewed the login after the host stored its copy: the directory holds the newer one.
    std::fs::write(dir.join(".credentials.json"), newer).unwrap();
    let grant = AccountGrant::new("acct", "claude-login")
        .credentials(credentials_of(&[("credentials_file", held)]))
        .state_dir(dir.to_string_lossy());
    let report = provider
        .renew(RenewRequest::new(grant), spawner(&dir))
        .expect("answered");
    let credentials = report.credentials.expect("the newer login is the renewal");
    assert_eq!(credentials.expose().get("credentials_file"), Some(newer));
    assert!(report.not_renewed_because.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_command_a_sign_in_started_is_ended_when_the_sign_in_is() {
    let dir = scratch("late");
    // `claude auth status` takes 2.5 s and leaves a mark when it ends.
    std::fs::write(dir.join("fake-status-sleep"), "").unwrap();
    let error = provider()
        .login(
            LoginRequest::new("subscription", dir.to_string_lossy()).timeout_ms(700),
            spawner(&dir),
            Person::new(&whole()).into_object(),
        )
        .expect_err("it ran out of time");
    assert_eq!(error.status, Status::GUATIAO_ERR_GONE);
    assert!(error.message().contains("timed out"));
    std::thread::sleep(Duration::from_millis(3500));
    assert!(
        !dir.join("status-finished").exists(),
        "the command outlived the sign-in"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_watch_tells_a_login_renewed_behind_the_hosts_back_and_one_blanked_is_lost() {
    let provider = provider();
    let dir = scratch("watch");
    let text = login_text("a1", "r1", 4_102_444_800_000);
    // The harness placed the login before the watch began.
    std::fs::write(dir.join(".credentials.json"), &text).unwrap();
    let grant = login_grant(&dir, &text).revision(3);
    let heard = Heard::default();
    let watch = provider
        .watch(
            WatchRequest::new(grant),
            spawner(&dir),
            heard.clone().into_object(),
        )
        .expect("watched");
    std::thread::sleep(Duration::from_millis(400));
    assert!(heard.renewed.lock().unwrap().is_empty() && heard.lost.lock().unwrap().is_empty());
    let rotated = login_text("a2", "r2", 4_102_444_900_000);
    std::fs::write(dir.join(".credentials.json"), &rotated).unwrap();
    wait_for(|| !heard.renewed.lock().unwrap().is_empty());
    {
        let renewed = heard.renewed.lock().unwrap();
        assert_eq!(renewed.len(), 1);
        assert_eq!(renewed[0].from_revision, 3);
        assert_eq!(
            renewed[0].credentials.expose().get("credentials_file"),
            Some(rotated.as_str())
        );
        assert_eq!(
            renewed[0].expires_at.as_deref(),
            Some("2100-01-01T00:01:40Z")
        );
    }
    // A refused refresh blanks both tokens: lost, never renewed.
    std::fs::write(
        dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"","refreshToken":"","expiresAt":1}}"#,
    )
    .unwrap();
    wait_for(|| !heard.lost.lock().unwrap().is_empty());
    assert_eq!(heard.lost.lock().unwrap().len(), 1);
    assert_eq!(heard.renewed.lock().unwrap().len(), 1);
    watch.stop().expect("stopped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_watch_never_puts_the_grants_copy_back_and_tells_a_login_that_is_gone_at_once() {
    let provider = provider();
    let dir = scratch("watch-gone");
    let text = login_text("a1", "r1", 4_102_444_800_000);
    let heard = Heard::default();
    let watch = provider
        .watch(
            WatchRequest::new(login_grant(&dir, &text)),
            spawner(&dir),
            heard.clone().into_object(),
        )
        .expect("watched");
    wait_for(|| !heard.lost.lock().unwrap().is_empty());
    assert_eq!(heard.lost.lock().unwrap().len(), 1);
    assert!(!dir.join(".credentials.json").exists());
    watch.stop().expect("stopped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_kind_with_no_login_file_has_nothing_to_watch() {
    let dir = scratch("nowatch");
    let grant = AccountGrant::new("acct", "claude-oauth-token")
        .credentials(credentials_of(&[("token", CANARY)]));
    let error = provider()
        .watch(
            WatchRequest::new(grant),
            spawner(&dir),
            Heard::default().into_object(),
        )
        .map(|_| ())
        .expect_err("unsupported");
    assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
    assert!(!error.message().contains(CANARY));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_kind_it_does_not_keep_is_bad_value_even_when_a_harness_would_take_its_standard() {
    let dir = scratch("foreign");
    let foreign = AccountGrant::new("acct", "someone-elses-kind")
        .provides(["claude-code"])
        .credentials(credentials_of(&[("token", CANARY)]));
    let error = provider()
        .renew(RenewRequest::new(foreign.clone()), spawner(&dir))
        .expect_err("not its kind");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    let error = provider()
        .usage(
            AccountUsageQuery::new(foreign),
            spawner(&dir),
            Heard::default().into_object(),
        )
        .expect_err("not its kind");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A loopback server that answers every request with `body`.
fn stand_in(body: &'static str) -> SocketAddr {
    stand_in_seen(body).0
}

/// [`stand_in`], and the requests it was sent, as text.
fn stand_in_seen(body: &'static str) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let addr = listener.local_addr().expect("its address");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let heard = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !bytes.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                }
            }
            heard
                .lock()
                .unwrap()
                .push(String::from_utf8_lossy(&bytes).into_owned());
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nanthropic-ratelimit-requests-limit: 50\r\nanthropic-ratelimit-requests-remaining: 7\r\nanthropic-ratelimit-requests-reset: 2026-11-16T20:00:00Z\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (addr, seen)
}

const DOCUMENT: &str = r#"{"five_hour":{"utilization":12.5,"resets_at":"2026-11-16T20:00:00+00:00"},"seven_day":{"utilization":34.0,"resets_at":"2026-11-20T10:00:00+00:00"}}"#;

#[test]
fn a_logins_plan_windows_are_its_usage_and_a_console_login_has_none() {
    let addr = stand_in(DOCUMENT);
    let provider = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        usage_endpoint: Some(format!("http://{addr}")),
        ..AccountSettings::default()
    });
    let dir = scratch("usage");
    let text = login_text("a1", "r1", 4_102_444_800_000);
    let usage = provider
        .usage(
            AccountUsageQuery::new(login_grant(&dir, &text)),
            spawner(&dir),
            Heard::default().into_object(),
        )
        .expect("read");
    assert!(usage.supported);
    assert_eq!(usage.account.as_deref(), Some("acct"));
    let ids: Vec<&str> = usage.buckets.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["five_hour", "seven_day"]);
    assert_eq!(usage.revision, 1);
    let again = provider
        .usage(
            AccountUsageQuery::new(login_grant(&dir, &text)),
            spawner(&dir),
            Heard::default().into_object(),
        )
        .expect("read");
    assert_eq!(again.revision, 1, "nothing changed");
    assert!(!format!("{usage:?}").contains("a1"));

    let console = AccountGrant::new("c", "claude-console")
        .credentials(credentials_of(&[("credentials_file", &text)]))
        .state_dir(dir.to_string_lossy());
    let none = provider
        .usage(
            AccountUsageQuery::new(console),
            spawner(&dir),
            Heard::default().into_object(),
        )
        .expect("answered");
    assert!(!none.supported && none.unsupported_because.is_some() && none.buckets.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The suite, run in a process of its own whose home is the suite's, so that no test sets a variable of this one.
#[test]
fn the_provider_keeps_every_rule_of_the_kind_against_the_stand_in() {
    let dir = scratch("contract");
    // The login Claude Code keeps in this home, which the local account's plan usage is read with.
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(
        dir.join(".claude").join(".credentials.json"),
        login_text("contract-access", "contract-refresh", 4_102_444_800_000),
    )
    .unwrap();
    let out = Command::new(std::env::current_exe().expect("the test knows itself"))
        .args([
            "--exact",
            "the_suite_inside",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("HOME", &dir)
        .env("USERPROFILE", &dir)
        .env("ACP_HARNESS_CHECK_HOME", &dir)
        .env_remove("CLAUDE_CONFIG_DIR")
        .output()
        .expect("the test runs itself");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
#[ignore = "run by the test that sets its environment"]
fn the_suite_inside() {
    let addr = stand_in(DOCUMENT);
    let mut registry = Registry::new("coqui-acp-claude-tests", "1.0");
    registry
        .load_file(&library())
        .expect("the library loads once cargo built it");
    let mut settings = Map::new();
    settings.set("executable", Value::from(fake().as_str()));
    settings.set("renew_poll_ms", 100);
    settings.set(
        "usage_endpoint",
        Value::from(format!("http://{addr}").as_str()),
    );
    let provider = registry
        .offer::<dyn AccountProvider>("claude_accounts")
        .expect("the library offers it")
        .expect("its table is this kind")
        .instantiate(&Value::from(settings))
        .expect("the settings are taken");
    let outcome = AccountContract::new("claude").program(true).run(&provider);
    drop(provider);
    drop(registry);
    if let Err(failures) = outcome {
        panic!("{failures}");
    }
}

/// What the local account's models are for a provider running `executable` with `environment` and nothing else of the
/// host's.
fn listing_of(
    executable: String,
    environment: coqui_acp_api::Environment,
) -> coqui_acp_api::ModelListing {
    ClaudeAccounts::new(AccountSettings {
        executable,
        ..AccountSettings::default()
    })
    .models(
        AccountModelsQuery::new(AccountGrant::new("local", HARNESS_LOGIN)).environment(environment),
        LocalSpawner::new().into_object(),
        Heard::default().into_object(),
    )
    .expect("answered")
}

/// The recordings of Claude Code 2.1.318.
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("2.1.318")
}

/// The replaying stand-in, built beside the tests.
fn replay_program() -> PathBuf {
    profile()
        .join("examples")
        .join(format!("replay_claude{}", std::env::consts::EXE_SUFFIX))
}

#[test]
fn it_offers_the_login_of_its_program_as_the_automatic_local_account() {
    let offer = provider().offers().expect("offered");
    assert!(offer.local && offer.reports_usage(HARNESS_LOGIN));
    assert!(
        offer.kind(HARNESS_LOGIN).is_none(),
        "it cannot sign in to it"
    );
}

/// What the local account's usage is for a provider on `endpoint`, with Claude Code's configuration in `config`.
fn local_usage(
    endpoint: Option<String>,
    config: &Path,
) -> Result<coqui_acp_api::AccountUsage, ProviderError> {
    ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        usage_endpoint: endpoint,
        ..AccountSettings::default()
    })
    .usage(
        AccountUsageQuery::new(AccountGrant::new("local", HARNESS_LOGIN)).environment(
            [("CLAUDE_CONFIG_DIR", config.to_string_lossy().into_owned())]
                .into_iter()
                .collect(),
        ),
        LocalSpawner::new().into_object(),
        Heard::default().into_object(),
    )
}

#[test]
fn the_local_account_reads_plan_usage_with_the_login_in_claude_codes_configuration_directory() {
    let (addr, seen) = stand_in_seen(DOCUMENT);
    let config = scratch("local-usage");
    std::fs::write(
        config.join(".credentials.json"),
        login_text("local-access-9", "local-refresh-9", 4_102_444_800_000),
    )
    .unwrap();
    let usage = local_usage(Some(format!("http://{addr}")), &config).expect("read");
    assert!(usage.supported, "{usage:?}");
    assert_eq!(usage.account.as_deref(), Some("local"));
    let ids: Vec<&str> = usage.buckets.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["five_hour", "seven_day"]);
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(requests[0].starts_with("GET /api/oauth/usage "));
    assert!(
        requests[0]
            .to_ascii_lowercase()
            .contains("authorization: bearer local-access-9"),
        "the figures are read with the login Claude Code keeps"
    );
    assert!(!format!("{usage:?}").contains("local-access-9"));
    assert!(log(&config).is_empty(), "no program was needed");
    // The login is read, never written.
    assert_eq!(
        std::fs::read_to_string(config.join(".credentials.json")).unwrap(),
        login_text("local-access-9", "local-refresh-9", 4_102_444_800_000)
    );
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn the_local_account_renews_an_expired_login_through_claude_code_and_reads_again() {
    let (addr, seen) = stand_in_seen(DOCUMENT);
    let config = scratch("local-usage-renew");
    std::fs::write(
        config.join(".credentials.json"),
        login_text("stand-in-access-1", "stand-in-refresh-1", 1_000),
    )
    .unwrap();
    let usage = local_usage(Some(format!("http://{addr}")), &config).expect("read");
    assert!(usage.supported, "{usage:?}");
    let requests = seen.lock().unwrap().clone();
    assert_eq!(requests.len(), 1, "the expired token was never sent");
    assert!(
        requests[0]
            .to_ascii_lowercase()
            .contains("authorization: bearer stand-in-access-2"),
        "the renewed token was read from the same directory"
    );
    assert!(
        log(&config)
            .iter()
            .any(|entry| entry["args"] == serde_json::json!(["auth", "status"]))
    );
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn the_local_account_with_no_login_file_has_no_usage_and_says_why() {
    let config = scratch("local-usage-none");
    let usage = local_usage(None, &config).expect("answered");
    assert!(!usage.supported && usage.buckets.is_empty());
    assert!(usage.unsupported_because.is_some());
    assert_eq!(usage.account.as_deref(), Some("local"));
    // A login that cannot be renewed is the person's next step, not a figure.
    std::fs::write(
        config.join(".credentials.json"),
        login_text("a", "r", 1_000),
    )
    .unwrap();
    std::fs::write(config.join("fake-refresh"), "refuse-blank").unwrap();
    let (addr, seen) = stand_in_seen(DOCUMENT);
    let error = local_usage(Some(format!("http://{addr}")), &config).expect_err("expired");
    assert_eq!(error.status, Status::GUATIAO_ERR_GONE);
    assert!(seen.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn models_of_an_account_it_does_not_keep_are_refused_as_a_bad_value() {
    let ask = |grant: AccountGrant| {
        provider().models(
            AccountModelsQuery::new(grant),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
    };
    // A login with no credential or directory is not a grant the kind takes.
    let error = ask(AccountGrant::new("a", "claude-login")).expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    let error = ask(AccountGrant::new("a", "no-such-kind")).expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
}

/// What the recorded `initialize` of Claude Code 2.1.318 gives a host that asks for the models before any session: no
/// turn is made, since the stand-in replays only the recording's control answers.
#[test]
fn the_local_account_lists_the_recorded_models_with_versions_and_efforts_and_no_turn() {
    let dir = scratch("models-recorded");
    let environment: coqui_acp_api::Environment = [
        (
            "COQUI_ACP_CLAUDE_REPLAY",
            fixtures()
                .join("cli_session")
                .to_string_lossy()
                .into_owned(),
        ),
        // No login file here, so the account's own list is not asked: the test never reads the person's.
        ("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned()),
    ]
    .into_iter()
    .collect();
    let listing = listing_of(replay_program().to_string_lossy().into_owned(), environment);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(listing.known, "{listing:?}");
    let seen: Vec<_> = listing
        .models
        .iter()
        .map(|model| {
            (
                model.id.as_str(),
                model.name.as_deref().unwrap(),
                model.resolved.as_deref().unwrap(),
                model.version.as_deref().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                "default",
                "Default (Opus 5.5)",
                "claude-opus-5-5",
                "Opus 5.5"
            ),
            ("opus", "Opus 5.5", "claude-opus-5-5", "Opus 5.5"),
            ("fable", "Fable 5.1", "claude-fable-5-1", "Fable 5.1"),
            ("sonnet", "Sonnet 5.5", "claude-sonnet-5-5", "Sonnet 5.5"),
            ("haiku", "Haiku 5.5", "claude-haiku-5-5", "Haiku 5.5"),
        ]
    );
    assert_eq!(
        listing
            .models
            .iter()
            .filter(|model| model.is_default)
            .count(),
        1,
        "only the default entry"
    );
    for model in &listing.models {
        assert_eq!(model.efforts, ["low", "medium", "high", "xhigh", "max"]);
    }
}

#[test]
fn the_local_account_models_of_a_program_that_is_not_installed_say_so_by_kind() {
    let dir = scratch("models-missing");
    let missing = dir.join("no-such-claude");
    let listing = listing_of(
        missing.to_string_lossy().into_owned(),
        coqui_acp_api::Environment::new(),
    );
    assert!(!listing.known, "{listing:?}");
    assert_eq!(
        listing.unknown_kind,
        Some(coqui_acp_api::UnknownKind::NotInstalled)
    );
    assert!(listing.unknown_because.is_some() && listing.models.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_local_account_models_of_a_program_that_cannot_be_run_are_a_failure_with_its_text() {
    // A directory is found, and cannot be started.
    let dir = scratch("models-failed");
    let listing = listing_of(
        dir.to_string_lossy().into_owned(),
        coqui_acp_api::Environment::new(),
    );
    assert!(!listing.known, "{listing:?}");
    assert_eq!(
        listing.unknown_kind,
        Some(coqui_acp_api::UnknownKind::Failed)
    );
    assert!(
        listing
            .unknown_because
            .as_deref()
            .is_some_and(|why| why.contains("could not be")),
        "{listing:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_local_account_models_of_a_claude_code_with_no_login_say_nobody_is_signed_in() {
    let dir = scratch("models-signed-out");
    let environment = |signed_out: bool| -> coqui_acp_api::Environment {
        let mut pairs = vec![("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned())];
        if signed_out {
            pairs.push(("COQUI_ACP_FAKE_CLAUDE_SIGNED_OUT", "1".to_owned()));
        }
        pairs.into_iter().collect()
    };
    let out = listing_of(fake(), environment(true));
    // Claude Code's built-in picker, which it gives with nobody signed in, is not the account's models.
    assert!(
        !out.known && out.signed_out && out.models.is_empty(),
        "{out:?}"
    );
    assert!(
        out.unknown_because
            .as_deref()
            .is_some_and(|why| why.contains("nobody is signed in")),
        "{out:?}"
    );
    let signed_in = listing_of(fake(), environment(false));
    assert!(signed_in.known && !signed_in.signed_out, "{signed_in:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_local_account_of_a_claude_code_that_lists_no_model_says_why_and_never_waits_for_a_session() {
    let dir = scratch("models-none");
    let environment = |signed_out: bool| -> coqui_acp_api::Environment {
        let mut pairs = vec![
            ("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned()),
            ("COQUI_ACP_FAKE_CLAUDE_NO_MODELS", "1".to_owned()),
        ];
        if signed_out {
            pairs.push(("COQUI_ACP_FAKE_CLAUDE_SIGNED_OUT", "1".to_owned()));
        }
        pairs.into_iter().collect()
    };
    let out = listing_of(fake(), environment(true));
    assert!(
        !out.known && out.signed_out && out.models.is_empty(),
        "{out:?}"
    );
    assert!(out.unknown_because.is_some(), "{out:?}");
    let other = listing_of(fake(), environment(false));
    assert!(!other.known && !other.signed_out, "{other:?}");
    assert_eq!(other.unknown_kind, Some(coqui_acp_api::UnknownKind::Failed));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `ClaudeAccounts::signed_in` for Claude Code's configuration in `config`, with every variable Claude Code signs in by
/// emptied (an empty value is no login) and `extra` set over that.
fn signed_in(config: &Path, extra: &[(&str, &str)]) -> coqui_acp_api::SignedInCheck {
    let mut environment = coqui_acp_api::Environment::new();
    for name in coqui_acp_claude::signed_in::SIGN_IN_VARIABLES {
        environment.insert(*name, "");
    }
    environment.insert("CLAUDE_CONFIG_DIR", config.to_string_lossy().into_owned());
    for (name, value) in extra {
        environment.insert(*name, *value);
    }
    provider()
        .signed_in(coqui_acp_api::SignedInQuery::new().environment(environment))
        .expect("it answers")
}

#[test]
fn a_credentials_file_with_a_login_in_it_is_signed_in_and_shows_nothing_of_it() {
    let config = scratch("signed-in-file");
    let text = login_text("si-access-4", "si-refresh-4", 4_102_444_800_000);
    std::fs::write(config.join(".credentials.json"), &text).unwrap();
    let answer = signed_in(&config, &[]);
    assert_eq!(answer, coqui_acp_api::SignedInCheck::signed_in());
    let shown = format!("{answer:?}");
    assert!(!shown.contains("si-access-4") && !shown.contains("si-refresh-4"));
    assert_eq!(
        std::fs::read_to_string(config.join(".credentials.json")).unwrap(),
        text,
        "the login is read, never written"
    );
    assert!(log(&config).is_empty(), "no program was started");
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn no_credentials_file_or_an_empty_one_is_signed_out_with_what_was_looked_at() {
    let config = scratch("signed-in-none");
    let missing = signed_in(&config, &[]);
    assert_eq!(missing.state, coqui_acp_api::SignedInState::SignedOut);
    let reason = missing.reason.expect("a reason");
    assert!(reason.contains("credentials file"), "{reason}");
    assert!(reason.contains("ANTHROPIC_API_KEY"), "{reason}");
    assert!(
        !reason.contains(&*config.to_string_lossy()),
        "a path is a value of the environment: {reason}"
    );
    for text in ["", "  \n", "{}"] {
        std::fs::write(config.join(".credentials.json"), text).unwrap();
        let empty = signed_in(&config, &[]);
        assert_eq!(
            empty.state,
            coqui_acp_api::SignedInState::SignedOut,
            "{text:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn a_sign_in_variable_that_is_set_counts_by_its_name_and_an_empty_one_does_not() {
    let config = scratch("signed-in-variable");
    for name in coqui_acp_claude::signed_in::SIGN_IN_VARIABLES {
        let answer = signed_in(&config, &[(name, CANARY)]);
        assert_eq!(
            answer,
            coqui_acp_api::SignedInCheck::by_variable(*name),
            "{name}"
        );
        assert!(!format!("{answer:?}").contains(CANARY), "{name}");
    }
    let empty = signed_in(&config, &[("ANTHROPIC_API_KEY", "")]);
    assert_eq!(empty.state, coqui_acp_api::SignedInState::SignedOut);
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn a_credentials_file_that_cannot_be_read_is_unknown_not_signed_out() {
    let config = scratch("signed-in-unreadable");
    // A folder where the file should be.
    std::fs::create_dir_all(config.join(".credentials.json")).unwrap();
    let answer = signed_in(&config, &[]);
    assert_eq!(answer.state, coqui_acp_api::SignedInState::Unknown);
    assert!(answer.reason.is_some_and(|reason| !reason.is_empty()));
    let _ = std::fs::remove_dir_all(&config);
}

#[test]
fn the_keychain_is_asked_by_the_name_claude_code_keeps_its_item_under_and_never_read() {
    use coqui_acp_claude::signed_in::{check, keychain_service};
    use coqui_acp_harness::keyring::Presence;
    use std::cell::RefCell;
    let config = scratch("signed-in-keychain");
    let mut environment = coqui_acp_api::Environment::new();
    for name in coqui_acp_claude::signed_in::SIGN_IN_VARIABLES {
        environment.insert(*name, "");
    }
    environment.insert("CLAUDE_CONFIG_DIR", config.to_string_lossy().into_owned());
    environment.insert("USER", "kc-user");
    let asked: RefCell<Vec<(String, String)>> = RefCell::new(Vec::new());
    let ask = |answer: Presence| {
        asked.borrow_mut().clear();
        let lookup = |service: &str, user: &str, _wait: Duration| {
            asked.borrow_mut().push((service.into(), user.into()));
            answer.clone()
        };
        check(&environment, Duration::from_secs(1), Some(&lookup))
    };
    let found = ask(Presence::Present);
    assert_eq!(found, coqui_acp_api::SignedInCheck::signed_in());
    let service = keychain_service(Some(&config.to_string_lossy()));
    assert_eq!(*asked.borrow(), [(service.clone(), "kc-user".to_owned())]);
    assert!(service.starts_with("Claude Code-credentials-") && service.len() == 23 + 1 + 8);
    assert_eq!(keychain_service(None), "Claude Code-credentials");
    // Not found there is unknown: the item's name was not measured on a Mac. A Keychain that failed is unknown too.
    for answer in [Presence::Absent, Presence::Unknown("slow".into())] {
        let said = ask(answer);
        assert_eq!(said.state, coqui_acp_api::SignedInState::Unknown);
        assert!(
            !said.reason.unwrap().contains(&*config.to_string_lossy()),
            "no value of the environment in the reason"
        );
    }
    // A credentials file that holds a login is enough: the Keychain is not asked.
    std::fs::write(config.join(".credentials.json"), "{\"a\":1}").unwrap();
    let from_file = ask(Presence::Absent);
    assert_eq!(from_file, coqui_acp_api::SignedInCheck::signed_in());
    assert!(asked.borrow().is_empty());
    let _ = std::fs::remove_dir_all(&config);
}

/// A loopback stand-in for the model API: each request gets the next of `answers` (status, body), the last again; the
/// requests' text is kept.
fn model_api(answers: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for (index, stream) in listener.incoming().enumerate() {
            let Ok(mut stream) = stream else { return };
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                }
            }
            log.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&bytes).into_owned());
            let (code, body) = &answers[index.min(answers.len() - 1)];
            let _ = write!(
                stream,
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (address, seen)
}

/// The local account's models with the fake Claude Code signed in, a login in its configuration directory and the model
/// API at `endpoint`.
fn confirmed_listing(name: &str, endpoint: &str) -> coqui_acp_api::ModelListing {
    let dir = scratch(name);
    std::fs::write(
        dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"sk-ant-oat01-canary-7c1","refreshToken":"r","expiresAt":99999999999999,"scopes":["user:inference"]}}"#,
    )
    .expect("a login file");
    let environment: coqui_acp_api::Environment =
        [("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned())]
            .into_iter()
            .collect();
    let out = ClaudeAccounts::new(AccountSettings {
        executable: fake(),
        usage_endpoint: Some(endpoint.to_owned()),
        usage_timeout_ms: 5_000,
        ..AccountSettings::default()
    })
    .models(
        AccountModelsQuery::new(AccountGrant::new("local", HARNESS_LOGIN)).environment(environment),
        LocalSpawner::new().into_object(),
        Heard::default().into_object(),
    )
    .expect("answered");
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn page(ids: &[&str], more: bool) -> String {
    let data: Vec<_> = ids
        .iter()
        .map(|id| serde_json::json!({"id": id, "type": "model", "display_name": id}))
        .collect();
    serde_json::json!({"data": data, "has_more": more, "last_id": ids.last()}).to_string()
}

#[test]
fn the_local_accounts_models_are_the_names_its_own_list_holds_read_page_by_page() {
    let (endpoint, seen) = model_api(vec![
        (200, page(&["claude-other-1"], true)),
        (200, page(&["claude-standin"], false)),
    ]);
    let out = confirmed_listing("models-confirmed", &endpoint);
    assert!(out.known && !out.signed_out, "{out:?}");
    assert_eq!(out.models.len(), 1, "{out:?}");
    assert_eq!(out.models[0].id, "default");
    assert_eq!(out.models[0].efforts, ["low", "medium", "high"]);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(
        seen[0].starts_with("GET /v1/models?limit=1000 "),
        "{seen:?}"
    );
    assert!(
        seen[1].contains("after_id=claude-other-1"),
        "the second page is asked after the first's last id: {seen:?}"
    );
    let lower = seen[0].to_ascii_lowercase();
    assert!(lower.contains("authorization: bearer sk-ant-oat01-canary-7c1"));
    assert!(lower.contains("anthropic-beta: oauth-2025-04-20"));
}

#[test]
fn a_name_the_accounts_own_list_lacks_is_not_offered() {
    let (endpoint, _) = model_api(vec![(200, page(&["claude-other-1"], false))]);
    let out = confirmed_listing("models-lacking", &endpoint);
    assert!(!out.known && out.models.is_empty(), "{out:?}");
    assert!(
        out.unknown_because
            .as_deref()
            .is_some_and(|why| why.contains("none of the names")),
        "{out:?}"
    );
}

#[test]
fn a_refused_credential_lists_no_model_and_says_so() {
    let (endpoint, _) = model_api(vec![(401, r#"{"error":"no"}"#.to_owned())]);
    let out = confirmed_listing("models-refused", &endpoint);
    assert!(
        !out.known && out.models.is_empty() && !out.signed_out,
        "{out:?}"
    );
    assert!(
        out.unknown_because
            .as_deref()
            .is_some_and(|why| why.contains("refused") && why.contains("401")),
        "{out:?}"
    );
}

#[test]
fn an_unreachable_anthropic_lists_no_model_instead_of_claude_codes_built_in_names() {
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        format!("http://{}", listener.local_addr().expect("its address"))
    };
    let out = confirmed_listing("models-unreachable", &closed);
    assert!(!out.known && out.models.is_empty(), "{out:?}");
    assert!(
        out.unknown_because
            .as_deref()
            .is_some_and(|why| why.contains("could not be reached")),
        "{out:?}"
    );
}

#[test]
fn a_claude_code_list_with_no_model_is_a_failed_listing_that_says_why() {
    let dir = scratch("models-none");
    let environment: coqui_acp_api::Environment =
        [("CLAUDE_CONFIG_DIR", dir.to_string_lossy().into_owned())]
            .into_iter()
            .collect();
    for (models, why) in [
        ("[]", "Claude Code's model list is empty"),
        (
            r#"[{"displayName":"a"},{"value":""}]"#,
            "no entry of Claude Code's model list has an id (2 read)",
        ),
    ] {
        std::fs::write(dir.join("fake-models"), models).expect("the list");
        let listing = listing_of(fake(), environment.clone());
        assert!(!listing.known && listing.models.is_empty(), "{listing:?}");
        assert_eq!(
            listing.unknown_kind,
            Some(coqui_acp_api::UnknownKind::Failed)
        );
        assert_eq!(listing.unknown_because.as_deref(), Some(why));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_accounts_own_list_with_no_model_is_a_failed_listing_that_says_why() {
    for (name, body, why) in [
        (
            "own-empty",
            r#"{"data":[]}"#,
            "the account's own model list is empty",
        ),
        (
            "own-no-id",
            r#"{"data":[{"type":"model"},{"id":""}]}"#,
            "no entry of the account's own model list has an id (2 read)",
        ),
    ] {
        let (endpoint, _) = model_api(vec![(200, body.to_owned())]);
        let listing = confirmed_listing(name, &endpoint);
        assert!(!listing.known && listing.models.is_empty(), "{listing:?}");
        assert_eq!(listing.unknown_because.as_deref(), Some(why));
    }
    // An empty page after one that holds the model is the end of the list.
    let (endpoint, _) = model_api(vec![
        (200, page(&["claude-standin"], true)),
        (200, page(&[], false)),
    ]);
    let listing = confirmed_listing("own-then-empty", &endpoint);
    assert!(listing.known && listing.models.len() == 1, "{listing:?}");
}

/// A kept subscription login as Claude Code writes it, with an MCP server's sign-in beside it. Every token that renews
/// something holds the canary.
fn kept_login() -> String {
    format!(
        r#"{{"claudeAiOauth":{{"accessToken":"stand-in-access-1","refreshToken":"{CANARY}","refreshTokenExpiresAt":4102531200000,"expiresAt":4102444800000,"scopes":["user:inference"],"subscriptionType":"max"}},"mcpOAuth":{{"server":{{"refreshToken":"{CANARY}"}}}}}}"#
    )
}

#[test]
fn a_session_copy_of_a_login_keeps_its_access_token_and_nothing_that_renews_it() {
    let grant = login_grant(Path::new("kept"), &kept_login());
    let copy = provider()
        .session_copy(SessionCopyRequest::new(grant))
        .expect("copied");
    let credentials = copy.credentials.expose();
    assert_eq!(credentials.keys().collect::<Vec<_>>(), ["credentials_file"]);
    let file: serde_json::Value =
        serde_json::from_str(credentials.get("credentials_file").expect("the file")).expect("JSON");
    assert_eq!(
        file,
        serde_json::json!({"claudeAiOauth": {
            "accessToken": "stand-in-access-1",
            "expiresAt": 4_102_444_800_000_u64,
            "scopes": ["user:inference"],
            "subscriptionType": "max",
        }})
    );
    assert!(
        copy.expires_at
            .is_some_and(|at| at.starts_with("2100-01-01T00:00:00"))
    );
}

#[test]
fn a_session_copy_of_a_long_lived_token_is_the_token() {
    let grant = AccountGrant::new("acct", "claude-oauth-token")
        .credentials(credentials_of(&[("token", CANARY)]));
    let copy = provider()
        .session_copy(SessionCopyRequest::new(grant))
        .expect("copied");
    let credentials = copy.credentials.expose();
    assert_eq!(credentials.keys().collect::<Vec<_>>(), ["token"]);
    assert_eq!(credentials.get("token"), Some(CANARY));
    assert!(copy.expires_at.is_none());
}

#[test]
fn a_kind_not_run_and_a_login_with_no_access_token_have_no_session_copy() {
    let refused = |grant: AccountGrant| {
        let error = provider()
            .session_copy(SessionCopyRequest::new(grant))
            .expect_err("refused");
        assert!(!error.message().contains(CANARY), "{}", error.message());
        error.status
    };
    let console = AccountGrant::new("acct", "claude-console")
        .credentials(credentials_of(&[("credentials_file", &kept_login())]));
    assert_eq!(refused(console), Status::GUATIAO_ERR_UNSUPPORTED);
    for kind in ["anthropic-api-key", "anthropic-auth-token", "harness-login"] {
        let grant = AccountGrant::new("acct", kind);
        assert_eq!(refused(grant), Status::GUATIAO_ERR_BAD_VALUE, "{kind}");
    }
    let empty = AccountGrant::new("acct", "claude-login");
    assert_eq!(refused(empty), Status::GUATIAO_ERR_BAD_VALUE);
    let ended = login_text("", CANARY, 0);
    assert_eq!(
        refused(login_grant(Path::new("kept"), &ended)),
        Status::GUATIAO_ERR_GONE
    );
}

/// The copy crosses the library's boundary, a start on it places the copy and nothing else, and the stand-in answers.
#[test]
fn claude_runs_on_a_session_copy_made_by_the_loaded_library() {
    let mut registry = Registry::new("coqui-acp-claude-tests", "1.0");
    registry.load_file(&library()).expect("the library loads");
    let offered = registry
        .offer::<dyn AccountProvider>("claude_accounts")
        .expect("the library offers it")
        .expect("its table is this crate's kind")
        .instantiate(&Value::from(Map::new()))
        .expect("the settings fit");
    let kept = login_grant(Path::new("kept"), &kept_login());
    let copy = offered
        .session_copy(SessionCopyRequest::new(kept))
        .expect("copied");

    let dir = scratch("session-copy");
    let grant = AccountGrant::new("acct", "claude-login")
        .credentials(copy.credentials.expose().clone())
        .state_dir(dir.to_string_lossy());
    let files = Files::new(Arc::new(spawner(&dir)));
    let mut launch = ClaudeLaunch::new(&dir);
    launch.executable = fake().into();
    let hold = accounts::apply(&grant, &mut launch, &files)
        .expect("applied")
        .hold(&Arc::new(Accounts::new()), &files)
        .expect("placed")
        .expect("a login is held");
    let placed = std::fs::read_to_string(dir.join(".credentials.json")).expect("the copy");
    assert!(!placed.contains(CANARY) && !placed.contains("refresh"));

    let (sender, events) = mpsc::channel();
    let session = ClaudeSession::start(&launch, &PlainSpawn, ClaudeSettings::new(), move |event| {
        sender.send(event).is_ok()
    })
    .expect("started");
    session
        .prompt(&[Content::Text("on a copy".into())])
        .expect("sent");
    let mut said = String::new();
    loop {
        match events
            .recv_timeout(Duration::from_secs(20))
            .expect("the turn did not end")
        {
            Event::MessageChunk { text, .. } => said.push_str(&text),
            Event::TurnEnd(_) => break,
            _ => {}
        }
    }
    assert!(said.contains("on a copy"), "{said}");
    session.close();
    hold.finish();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_kinds_say_how_claude_takes_a_renewed_token() {
    let offer = accounts::offer();
    let takes = |kind: &str| offer.kind(kind).expect("listed").takes_renewed;
    assert_eq!(takes("claude-login"), Some(TakesRenewed::ReadsFile));
    assert_eq!(takes("claude-oauth-token"), Some(TakesRenewed::NextStart));
    assert_eq!(takes("claude-console"), None);
    assert_eq!(
        accounts::catalog()
            .kind("claude-login")
            .expect("listed")
            .takes_renewed,
        Some(TakesRenewed::ReadsFile),
        "the harness says the same"
    );
}
