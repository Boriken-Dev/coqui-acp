//! The Codex account provider against the stand-in: signing in, renewing, watching and reading plan limits, and that it
//! keeps every rule of the kind. A harness applies an account the provider made.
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
use coqui_acp_codex::harness::event::{Content, Event};
use coqui_acp_codex::{
    AccountSettings, CodexAccounts, CodexLaunch, CodexSession, CodexSettings, PlainSpawn, accounts,
};
use coqui_acp_harness::LocalSpawner;
use coqui_acp_harness::account::{Accounts, Files};

const CANARY: &str = "sk-canary-7f3a91c04b";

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
        .join(format!("fake_codex{}", std::env::consts::EXE_SUFFIX))
        .to_string_lossy()
        .into_owned()
}

fn library() -> PathBuf {
    profile().join("examples").join(format!(
        "{}codex_provider{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    ))
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "coqui-acp-codex-prov-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn provider() -> CodexAccounts {
    CodexAccounts::new(AccountSettings {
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

const LOGIN_FILE: &str = r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":null,"tokens":{"id_token":"i","access_token":"stand-in-access-1","refresh_token":"stand-in-refresh-1"}}"#;

const JWT_FILE: &str = r#"{"auth_mode":"chatgpt","OPENAI_API_KEY":null,"tokens":{"id_token":"i","access_token":"eyJhbGciOiJub25lIn0.eyJleHAiOjQxMDI0NDQ4MDB9.","refresh_token":"stand-in-refresh-2","account_id":"acct-A"}}"#;

#[derive(Clone)]
struct Person {
    secret: String,
    shown: Arc<Mutex<Vec<String>>>,
    codes: Arc<Mutex<Vec<Option<String>>>>,
    /// What the person pastes when asked for the address, one for each time, `{valid}` standing for the callback of
    /// the page they were shown; when none is left, that callback.
    addresses: Arc<Mutex<std::collections::VecDeque<String>>>,
    /// The title of each form the sign-in put to the person.
    titles: Arc<Mutex<Vec<String>>>,
    /// A person whose browser comes back to Codex by itself, and who never answers the address form.
    never: bool,
}

impl Person {
    fn new(secret: &str) -> Self {
        Self {
            secret: secret.to_string(),
            shown: Arc::default(),
            codes: Arc::default(),
            addresses: Arc::default(),
            titles: Arc::default(),
            never: false,
        }
    }

    fn pasting(secret: &str, addresses: &[&str]) -> Self {
        let person = Self::new(secret);
        person
            .addresses
            .lock()
            .unwrap()
            .extend(addresses.iter().map(ToString::to_string));
        person
    }

    /// The callback the browser would end on after the page it was shown.
    fn valid(&self) -> String {
        let shown = self.shown.lock().unwrap();
        let page = shown
            .iter()
            .find(|url| url.contains("redirect_uri"))
            .expect("the page");
        let port = page.split("localhost%3A").nth(1).expect("a port");
        let port: String = port.chars().take_while(char::is_ascii_digit).collect();
        format!(
            "http://127.0.0.1:{port}/auth/callback?code=stand-in-code&scope=openid+profile&state=stand-in-state"
        )
    }
}

impl LoginPrompter for Person {
    fn say(&self, text: &str) -> Result<(), ProviderError> {
        self.shown.lock().unwrap().push(text.to_string());
        Ok(())
    }

    fn open_url(&self, open: OpenUrl) -> Result<(), ProviderError> {
        self.shown.lock().unwrap().push(open.url);
        self.codes.lock().unwrap().push(open.user_code);
        Ok(())
    }

    fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        let schema = coqui_acp_harness::provider::to_json(&form.schema);
        self.titles.lock().unwrap().push(form.title.clone());
        let mut secrets = Credentials::new();
        for (name, property) in schema["properties"].as_object().expect("fields") {
            assert_eq!(property["writeOnly"], true, "only secrets are asked");
            if name == "address" {
                if self.never {
                    std::thread::sleep(Duration::from_secs(4));
                    return Err(ProviderError::new(Status::GUATIAO_ERR_GONE, "gone"));
                }
                let pasted = self.addresses.lock().unwrap().pop_front();
                let pasted = pasted.unwrap_or_else(|| "{valid}".to_string());
                let other = self.valid().replace("stand-in-state", "somebody-elses");
                secrets.insert(
                    name.clone(),
                    pasted
                        .replace("{other}", &other)
                        .replace("{valid}", &self.valid()),
                );
                continue;
            }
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

fn login(
    method: &str,
    dir: &Path,
    person: &Person,
) -> Result<coqui_acp_api::LoginOutcome, ProviderError> {
    provider().login(
        LoginRequest::new(method, dir.to_string_lossy()).timeout_ms(300_000),
        spawner(dir),
        person.clone().into_object(),
    )
}

#[test]
fn both_chatgpt_sign_ins_relay_the_page_and_the_device_code_and_read_the_login_they_wrote() {
    for (method, wants_code) in [("chatgpt", false), ("chatgpt-device", true)] {
        let dir = scratch(&format!("in-{method}"));
        let person = Person::new(CANARY);
        let outcome =
            login(method, &dir, &person).unwrap_or_else(|e| panic!("{method}: {}", e.message()));
        assert_eq!(outcome.kind, "codex-chatgpt");
        assert!(outcome.checked);
        let file = outcome
            .credentials
            .expose()
            .get("auth_file")
            .expect("the login")
            .to_string();
        assert!(file.contains("stand-in-refresh-1"));
        let shown = person.shown.lock().unwrap().clone();
        assert!(
            shown
                .iter()
                .any(|s| s.starts_with("https://auth.openai.com/")),
            "{method}: {shown:?}"
        );
        let codes = person.codes.lock().unwrap().clone();
        assert_eq!(
            codes,
            [wants_code.then(|| "ABCD-12345".to_string())],
            "{method}"
        );
        if method == "chatgpt" {
            let seen = std::fs::read_to_string(dir.join("fake-callback")).unwrap();
            assert_eq!(seen.trim(), "callback accepted");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_browser_sign_in_is_finished_from_the_pasted_address_and_it_is_in_no_message() {
    let dir = scratch("paste");
    let person = Person::new(CANARY);
    let outcome = login("chatgpt", &dir, &person).expect("signed in");
    assert!(outcome.checked);
    let titles = person.titles.lock().unwrap().clone();
    assert_eq!(titles.len(), 1, "{titles:?}");
    assert!(titles[0].contains("paste the address your browser ends on"));
    assert!(titles[0].contains("http://127.0.0.1:"), "{titles:?}");
    let shown = person.shown.lock().unwrap().join("\n");
    for text in titles.iter().chain([&shown]) {
        assert!(!text.contains("stand-in-code"), "{text}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_address_that_is_not_the_waiting_callback_is_refused_with_a_reason_and_asked_again() {
    let dir = scratch("refuse");
    let person = Person::pasting(
        CANARY,
        &[
            "https://127.0.0.1:1/auth/callback?code=stand-in-code&state=stand-in-state",
            "http://evil.example:1455/auth/callback?code=stand-in-code&state=stand-in-state",
            "{valid}&state=again",
        ],
    );
    login("chatgpt", &dir, &person).expect_err("three refused in a row");
    let titles = person.titles.lock().unwrap().clone();
    assert_eq!(titles.len(), 3, "{titles:?}");
    assert!(
        titles[1].starts_with("That address was not taken: "),
        "{titles:?}"
    );
    assert!(titles[2].contains("127.0.0.1"), "{titles:?}");
    for title in &titles {
        assert!(
            !title.contains("evil.example") && !title.contains("stand-in-code"),
            "{title}"
        );
    }
    // Nothing that was refused reached the login server.
    assert!(!dir.join("fake-callback").exists());
    let _ = std::fs::remove_dir_all(&dir);

    let dir = scratch("refuse-then");
    let person = Person::pasting(
        CANARY,
        &["http://127.0.0.1:1/auth/callback?code=stand-in-code&state=stand-in-state"],
    );
    let outcome = login("chatgpt", &dir, &person).expect("the second address is the callback");
    assert!(outcome.checked);
    assert_eq!(person.titles.lock().unwrap().len(), 2);
    let seen = std::fs::read_to_string(dir.join("fake-callback")).unwrap();
    assert_eq!(seen.trim(), "callback accepted");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_state_of_another_sign_in_is_refused_and_never_requested() {
    let dir = scratch("state");
    let person = Person::pasting(CANARY, &["{other}", "{valid}"]);
    login("chatgpt", &dir, &person).expect("the second address is the callback");
    let titles = person.titles.lock().unwrap().clone();
    assert!(titles[1].contains("state differs"), "{titles:?}");
    let seen = std::fs::read_to_string(dir.join("fake-callback")).unwrap();
    assert_eq!(
        seen.trim(),
        "callback accepted",
        "the other state reached the login server"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_browser_on_this_machine_finishes_the_sign_in_without_the_address() {
    let dir = scratch("local");
    std::fs::write(dir.join("fake-login"), "local").unwrap();
    let mut person = Person::new(CANARY);
    person.never = true;
    let started = std::time::Instant::now();
    let outcome = login("chatgpt", &dir, &person).expect("signed in");
    assert!(outcome.checked);
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "it waited for the form"
    );
    assert!(!dir.join("fake-callback").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_token_is_saved_on_standard_input_and_a_refused_one_names_neither_secret_nor_page() {
    let dir = scratch("in-access-token");
    let outcome = login("access-token", &dir, &Person::new(CANARY)).expect("accepted");
    assert_eq!(outcome.kind, "codex-access-token");
    assert_eq!(
        outcome.credentials.expose().get("access_token"),
        Some(CANARY)
    );
    let text = std::fs::read_to_string(dir.join("fake-codex.log")).unwrap();
    assert!(!text.contains(CANARY));
    assert!(text.contains("--with-access-token"));
    let _ = std::fs::remove_dir_all(&dir);
    let dir = scratch("refused");
    let error = login("access-token", &dir, &Person::new("bad-token-value")).expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    assert!(error.message().starts_with("login refused: "));
    assert!(error.message().contains("JWT") && !error.message().contains("bad-token-value"));
    let error = login("no-such-method", &dir, &Person::new(CANARY)).expect_err("unknown");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_command_a_sign_in_started_is_ended_when_the_sign_in_is() {
    let dir = scratch("late");
    // `codex login --with-access-token` takes 2.5 s and then writes the token.
    std::fs::write(dir.join("fake-login"), "sleep").unwrap();
    let error = provider()
        .login(
            LoginRequest::new("access-token", dir.to_string_lossy()).timeout_ms(700),
            spawner(&dir),
            Person::new(CANARY).into_object(),
        )
        .expect_err("it ran out of time");
    assert_eq!(error.status, Status::GUATIAO_ERR_GONE);
    std::thread::sleep(Duration::from_millis(3500));
    assert!(
        !dir.join("auth.json").exists(),
        "the command outlived the sign-in and wrote the key"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_refusal_that_quotes_part_of_the_key_shows_none_of_it() {
    let dir = scratch("echo");
    std::fs::write(dir.join("fake-login"), "echo").unwrap();
    let key = "sk-live-abcdef0123456789";
    let error = provider()
        .login(
            LoginRequest::new("access-token", dir.to_string_lossy()).timeout_ms(300_000),
            spawner(&dir),
            Person::new(key).into_object(),
        )
        .expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    assert_eq!(error.message(), "login refused: it was not accepted");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renew_refreshes_the_login_and_a_refused_refresh_is_lost() {
    let provider = provider();
    let dir = scratch("renew");
    // The harness placed the login in the home, as it does when it starts on the account.
    std::fs::write(dir.join("auth.json"), LOGIN_FILE).unwrap();
    let grant = AccountGrant::new("acct", "codex-chatgpt")
        .credentials(credentials_of(&[("auth_file", LOGIN_FILE)]))
        .state_dir(dir.to_string_lossy());
    let report = provider
        .renew(RenewRequest::new(grant.clone()), spawner(&dir))
        .expect("renewed");
    let text = report
        .credentials
        .expect("a new login")
        .expose()
        .get("auth_file")
        .expect("the file")
        .to_string();
    assert!(text.contains("stand-in-refresh-2") && !text.contains("stand-in-refresh-1"));
    for scripted in ["refuse-blank", "refuse-delete"] {
        let refusing = scratch(scripted);
        std::fs::write(refusing.join("fake-refresh"), scripted).unwrap();
        std::fs::write(refusing.join("auth.json"), LOGIN_FILE).unwrap();
        let grant = AccountGrant::new("acct", "codex-chatgpt")
            .credentials(credentials_of(&[("auth_file", LOGIN_FILE)]))
            .state_dir(refusing.to_string_lossy());
        let error = provider
            .renew(RenewRequest::new(grant), spawner(&refusing))
            .expect_err("lost");
        assert_eq!(error.status, Status::GUATIAO_ERR_GONE, "{scripted}");
        assert!(!error.message().contains("stand-in"));
        let _ = std::fs::remove_dir_all(&refusing);
    }
    let token = AccountGrant::new("k", "codex-access-token")
        .credentials(credentials_of(&[("access_token", CANARY)]))
        .state_dir(dir.to_string_lossy());
    let error = provider
        .renew(RenewRequest::new(token), spawner(&dir))
        .expect_err("unsupported");
    assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_watch_tells_a_login_renewed_behind_the_hosts_back_and_one_deleted_is_lost() {
    let provider = provider();
    let dir = scratch("watch");
    // The harness placed the login before the watch began.
    std::fs::write(dir.join("auth.json"), LOGIN_FILE).unwrap();
    let grant = AccountGrant::new("acct", "codex-chatgpt")
        .credentials(credentials_of(&[("auth_file", LOGIN_FILE)]))
        .state_dir(dir.to_string_lossy())
        .revision(5);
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
    let rotated = LOGIN_FILE.replace("stand-in-refresh-1", "stand-in-refresh-2");
    std::fs::write(dir.join("auth.json"), &rotated).unwrap();
    wait_for(|| !heard.renewed.lock().unwrap().is_empty());
    {
        let renewed = heard.renewed.lock().unwrap();
        assert_eq!(renewed.len(), 1);
        assert_eq!(renewed[0].from_revision, 5);
        assert_eq!(
            renewed[0].credentials.expose().get("auth_file"),
            Some(rotated.as_str())
        );
    }
    std::fs::remove_file(dir.join("auth.json")).unwrap();
    wait_for(|| !heard.lost.lock().unwrap().is_empty());
    assert_eq!(heard.lost.lock().unwrap().len(), 1);
    assert_eq!(heard.renewed.lock().unwrap().len(), 1);
    watch.stop().expect("stopped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_watch_says_when_the_access_token_ends_and_a_login_of_another_account_is_lost() {
    let provider = provider();
    let dir = scratch("identity");
    let before = JWT_FILE.replace("stand-in-refresh-2", "stand-in-refresh-1");
    std::fs::write(dir.join("auth.json"), &before).unwrap();
    let grant = AccountGrant::new("acct", "codex-chatgpt")
        .credentials(credentials_of(&[("auth_file", &before)]))
        .state_dir(dir.to_string_lossy());
    let heard = Heard::default();
    let watch = provider
        .watch(
            WatchRequest::new(grant),
            spawner(&dir),
            heard.clone().into_object(),
        )
        .expect("watched");
    std::fs::write(dir.join("auth.json"), JWT_FILE).unwrap();
    wait_for(|| !heard.renewed.lock().unwrap().is_empty());
    {
        let renewed = heard.renewed.lock().unwrap();
        assert_eq!(renewed.len(), 1);
        assert_eq!(
            renewed[0].expires_at.as_deref(),
            Some("2100-01-01T00:00:00Z")
        );
    }
    // Someone else's login in the home is no renewal of this account.
    std::fs::write(dir.join("auth.json"), JWT_FILE.replace("acct-A", "acct-B")).unwrap();
    wait_for(|| !heard.lost.lock().unwrap().is_empty());
    assert_eq!(heard.renewed.lock().unwrap().len(), 1);
    assert_eq!(heard.lost.lock().unwrap().len(), 1);
    watch.stop().expect("stopped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_watch_never_puts_the_grants_copy_back_and_tells_a_login_that_is_gone_at_once() {
    let provider = provider();
    let dir = scratch("watch-gone");
    let grant = AccountGrant::new("acct", "codex-chatgpt")
        .credentials(credentials_of(&[("auth_file", LOGIN_FILE)]))
        .state_dir(dir.to_string_lossy());
    let heard = Heard::default();
    let watch = provider
        .watch(
            WatchRequest::new(grant),
            spawner(&dir),
            heard.clone().into_object(),
        )
        .expect("watched");
    wait_for(|| !heard.lost.lock().unwrap().is_empty());
    assert_eq!(heard.lost.lock().unwrap().len(), 1);
    assert!(!dir.join("auth.json").exists());
    watch.stop().expect("stopped");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_kind_with_no_login_file_has_nothing_to_watch() {
    let dir = scratch("nowatch");
    let grant = AccountGrant::new("acct", "codex-access-token")
        .credentials(credentials_of(&[("access_token", CANARY)]))
        .state_dir(dir.to_string_lossy());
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
        .provides(["codex"])
        .credentials(credentials_of(&[("token", CANARY)]))
        .state_dir(dir.to_string_lossy());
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
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let addr = listener.local_addr().expect("its address");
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
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nx-ratelimit-limit-requests: 500\r\nx-ratelimit-remaining-requests: 499\r\nx-ratelimit-reset-requests: 120ms\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    addr
}

const DOCUMENT: &str = r#"{"plan_type":"plus","rate_limit":{"allowed":true,"limit_reached":false,"primary_window":{"used_percent":17,"limit_window_seconds":18000,"reset_after_seconds":3600,"reset_at":4102450000},"secondary_window":{"used_percent":42,"limit_window_seconds":604800,"reset_after_seconds":90000,"reset_at":4102500000}},"additional_rate_limits":[],"credits":{"has_credits":false,"unlimited":false,"balance":null}}"#;

#[test]
fn a_logins_plan_windows_are_its_usage() {
    let addr = stand_in(DOCUMENT);
    let provider = CodexAccounts::new(AccountSettings {
        executable: fake(),
        usage_endpoint: Some(format!("http://{addr}/backend-api")),
        ..AccountSettings::default()
    });
    let dir = scratch("usage");
    let grant = AccountGrant::new("acct", "codex-chatgpt")
        .credentials(credentials_of(&[("auth_file", JWT_FILE)]))
        .state_dir(dir.to_string_lossy());
    let usage = provider
        .usage(
            AccountUsageQuery::new(grant.clone()),
            spawner(&dir),
            Heard::default().into_object(),
        )
        .expect("read");
    assert!(usage.supported);
    assert_eq!(usage.account.as_deref(), Some("acct"));
    let ids: Vec<&str> = usage.buckets.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["codex:five_hour", "codex:weekly"]);
    assert_eq!(usage.revision, 1);
    // The second reading is made in a later second than the first, so the time each stamps differs.
    let clock = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after the epoch")
            .as_secs()
    };
    let first = clock();
    while clock() == first {
        std::thread::sleep(Duration::from_millis(10));
    }
    let again = provider
        .usage(
            AccountUsageQuery::new(grant),
            spawner(&dir),
            Heard::default().into_object(),
        )
        .expect("read");
    assert_eq!(again.revision, 1, "nothing changed");
    assert!(!format!("{usage:?}").contains("stand-in-refresh"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_openai_api_key_is_the_vendors_account_and_every_verb_refuses_it() {
    let dir = scratch("key-refused");
    let provider = provider();
    let offer = provider.offers().expect("offered");
    assert!(offer.kind("codex-api-key").is_none());
    assert!(offer.logins.iter().all(|way| way.id != "api-key"));
    assert!(!offer.reports_usage("codex-api-key"));
    let key = || {
        AccountGrant::new("k", "codex-api-key")
            .credentials(credentials_of(&[("api_key", CANARY)]))
            .state_dir(dir.to_string_lossy())
    };
    let bad = Status::GUATIAO_ERR_BAD_VALUE;
    assert_eq!(
        provider
            .provides(AccountRef::new("k", "codex-api-key"))
            .expect_err("provides")
            .status,
        bad
    );
    assert_eq!(
        provider
            .renew(RenewRequest::new(key()), spawner(&dir))
            .expect_err("renew")
            .status,
        bad
    );
    let watch = provider.watch(
        WatchRequest::new(key()),
        spawner(&dir),
        Heard::default().into_object(),
    );
    assert_eq!(watch.map(|_| ()).expect_err("watch").status, bad);
    let usage = provider.usage(
        AccountUsageQuery::new(key()),
        spawner(&dir),
        Heard::default().into_object(),
    );
    assert_eq!(usage.expect_err("usage").status, bad);
    let models = provider.models(
        AccountModelsQuery::new(key()),
        spawner(&dir),
        Heard::default().into_object(),
    );
    assert_eq!(models.expect_err("models").status, bad);
    let login = provider.login(
        LoginRequest::new("api-key", dir.to_string_lossy()),
        spawner(&dir),
        Person::new(CANARY).into_object(),
    );
    assert_eq!(login.expect_err("login").status, bad);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The suite, run in a process of its own whose home is the suite's, so that no test sets a variable of this one.
#[test]
fn the_provider_keeps_every_rule_of_the_kind_against_the_stand_in() {
    let dir = scratch("contract");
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
        .env_remove("CODEX_HOME")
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
    let mut registry = Registry::new("coqui-acp-codex-tests", "1.0");
    registry
        .load_file(&library())
        .expect("the library loads once cargo built it");
    let mut settings = Map::new();
    settings.set("executable", Value::from(fake().as_str()));
    settings.set("renew_poll_ms", 100);
    settings.set(
        "usage_endpoint",
        Value::from(format!("http://{addr}/backend-api").as_str()),
    );
    let provider = registry
        .offer::<dyn AccountProvider>("codex_accounts")
        .expect("the library offers it")
        .expect("its table is this kind")
        .instantiate(&Value::from(settings))
        .expect("the settings are taken");
    let outcome = AccountContract::new("codex").program(true).run(&provider);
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
    CodexAccounts::new(AccountSettings {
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

#[test]
fn it_offers_the_login_of_its_program_as_the_automatic_local_account() {
    let offer = provider().offers().expect("offered");
    assert!(offer.local && offer.reports_usage(HARNESS_LOGIN));
    assert!(
        offer.kind(HARNESS_LOGIN).is_none(),
        "it cannot sign in to it"
    );
}

#[test]
fn the_local_account_lists_models_and_reads_usage_through_the_spawner_it_is_given() {
    let dir = scratch("reads-home");
    // A login the stand-in did not make: Codex is signed in.
    std::fs::write(dir.join("auth.json"), "a login").expect("a login");
    let environment: coqui_acp_api::Environment =
        [("CODEX_HOME", dir.to_string_lossy().into_owned())]
            .into_iter()
            .collect();
    let listing = listing_of(fake(), environment.clone());
    assert!(listing.known, "{listing:?}");
    assert_eq!(listing.models[0].id, "gpt-standin");
    assert_eq!(listing.models[0].efforts, ["low", "high"]);
    assert_eq!(listing.models[0].default_effort.as_deref(), Some("low"));
    assert!(listing.models[0].is_default);
    let usage = provider()
        .usage(
            AccountUsageQuery::new(AccountGrant::new("local", HARNESS_LOGIN))
                .environment(environment),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
        .expect("answered");
    assert!(usage.supported && !usage.buckets.is_empty(), "{usage:?}");
    assert_eq!(usage.account.as_deref(), Some("local"));
    assert!(usage.revision > 0 && usage.observed_at > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_account_it_does_not_keep_is_refused_as_a_bad_value_by_models_and_usage() {
    // A login with no credential or directory is not a grant the kind takes.
    let error = provider()
        .models(
            AccountModelsQuery::new(AccountGrant::new("a", "codex-chatgpt")),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
        .expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
    let error = provider()
        .models(
            AccountModelsQuery::new(AccountGrant::new("a", "no-such-kind")),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
        .expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
}

#[test]
fn a_token_is_saved_once_for_a_home_however_often_its_models_are_listed() {
    let provider = provider();
    let dir = scratch("once");
    let grant = AccountGrant::new("acct", "codex-access-token")
        .credentials(credentials_of(&[("access_token", CANARY)]))
        .state_dir(dir.to_string_lossy());
    for _ in 0..3 {
        provider
            .models(
                AccountModelsQuery::new(grant.clone()),
                spawner(&dir),
                Heard::default().into_object(),
            )
            .expect("listed");
    }
    let saves = log(&dir)
        .iter()
        .filter(|e| e["args"] == serde_json::json!(["login", "--with-access-token"]))
        .count();
    assert_eq!(saves, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_local_account_models_of_a_program_that_is_not_installed_say_so_by_kind() {
    let dir = scratch("models-missing");
    let missing = dir.join("no-such-codex");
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
fn the_local_account_models_of_a_codex_nobody_is_signed_in_to_say_so() {
    let dir = scratch("models-signed-out");
    let environment: coqui_acp_api::Environment =
        [("CODEX_HOME", dir.to_string_lossy().into_owned())]
            .into_iter()
            .collect();
    let out = listing_of(fake(), environment.clone());
    assert!(out.known && out.signed_out, "{out:?}");
    assert!(!out.models.is_empty() && out.unknown_kind.is_none());
    std::fs::write(dir.join("auth.json"), "a login").expect("a login");
    let signed_in = listing_of(fake(), environment);
    assert!(signed_in.known && !signed_in.signed_out, "{signed_in:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The commands the stand-in logged in `dir`.
fn log(dir: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join("fake-codex.log"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).expect("a log line"))
        .collect()
}

/// A loopback server that answers every request with `body` and keeps each request's head.
fn recording_stand_in(body: &'static str) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let addr = listener.local_addr().expect("its address");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&seen);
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
            kept.lock()
                .unwrap()
                .push(String::from_utf8_lossy(&bytes).into_owned());
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (addr, seen)
}

/// The local account's query, with `CODEX_HOME` the test's own folder.
fn local_query(home: &Path) -> AccountUsageQuery {
    let environment: coqui_acp_api::Environment =
        [("CODEX_HOME", home.to_string_lossy().into_owned())]
            .into_iter()
            .collect();
    AccountUsageQuery::new(AccountGrant::new("local", HARNESS_LOGIN)).environment(environment)
}

/// A provider whose Codex program does not exist, so that starting it is an error, and whose limits are at `addr`.
fn without_a_program(addr: SocketAddr) -> CodexAccounts {
    CodexAccounts::new(AccountSettings {
        executable: "no-such-codex-program".into(),
        usage_endpoint: Some(format!("http://{addr}/backend-api")),
        ..AccountSettings::default()
    })
}

#[test]
fn the_local_accounts_usage_is_read_from_its_stored_login_with_no_codex_process() {
    let (addr, seen) = recording_stand_in(DOCUMENT);
    let home = scratch("stored-home");
    std::fs::write(home.join("auth.json"), JWT_FILE).expect("a login");
    let usage = without_a_program(addr)
        .usage(
            local_query(&home),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
        .expect("answered");
    assert!(usage.supported, "{usage:?}");
    assert_eq!(usage.account.as_deref(), Some("local"));
    let ids: Vec<&str> = usage.buckets.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["codex:five_hour", "codex:weekly"]);
    assert!(usage.revision > 0 && usage.observed_at > 0);
    let requests = seen.lock().unwrap();
    assert_eq!(requests.len(), 1, "{requests:?}");
    let head = requests[0].to_ascii_lowercase();
    assert!(head.starts_with("get /backend-api/wham/usage "), "{head}");
    assert!(head.contains("chatgpt-account-id: acct-a"), "{head}");
    assert!(
        head.contains("authorization: bearer eyjhbgcioijub25lin0."),
        "{head}"
    );
    // The login is the person's: it is read and never written.
    assert_eq!(
        std::fs::read_to_string(home.join("auth.json")).expect("still there"),
        JWT_FILE
    );
    assert!(!format!("{usage:?}").contains("stand-in-refresh"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_stored_login_whose_token_expired_is_left_to_codex_and_nothing_is_sent() {
    let (addr, seen) = recording_stand_in(DOCUMENT);
    let home = scratch("stored-expired");
    let expired = JWT_FILE.replace("eyJleHAiOjQxMDI0NDQ4MDB9", "eyJleHAiOjF9");
    assert_ne!(expired, JWT_FILE);
    std::fs::write(home.join("auth.json"), &expired).expect("a login");
    // With no program to ask, an expired login is read as having no allowances.
    let usage = without_a_program(addr)
        .usage(
            local_query(&home),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
        .expect("answered");
    assert!(usage.buckets.is_empty(), "{usage:?}");
    // With the stand-in program, Codex is asked and answers.
    let provider = CodexAccounts::new(AccountSettings {
        executable: fake(),
        usage_endpoint: Some(format!("http://{addr}/backend-api")),
        ..AccountSettings::default()
    });
    let usage = provider
        .usage(
            local_query(&home),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
        .expect("answered");
    assert!(!usage.buckets.is_empty(), "Codex answered: {usage:?}");
    assert!(seen.lock().unwrap().is_empty(), "no token went out");
    assert_eq!(
        std::fs::read_to_string(home.join("auth.json")).expect("still there"),
        expired
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_stored_api_key_has_no_plan_limits_and_starts_nothing() {
    let (addr, seen) = recording_stand_in(DOCUMENT);
    let home = scratch("stored-key");
    std::fs::write(
        home.join("auth.json"),
        r#"{"auth_mode":"apikey","OPENAI_API_KEY":"sk-canary-7f3a91c04b"}"#,
    )
    .expect("a login");
    let usage = without_a_program(addr)
        .usage(
            local_query(&home),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
        .expect("answered");
    assert!(usage.buckets.is_empty(), "{usage:?}");
    assert!(seen.lock().unwrap().is_empty());
    assert!(!format!("{usage:?}").contains(CANARY));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_login_file_past_the_limit_is_left_to_codex() {
    let (addr, seen) = recording_stand_in(DOCUMENT);
    let home = scratch("stored-large");
    std::fs::write(home.join("auth.json"), JWT_FILE).expect("a login");
    let provider = CodexAccounts::new(AccountSettings {
        executable: "no-such-codex-program".into(),
        usage_endpoint: Some(format!("http://{addr}/backend-api")),
        login_file_limit: 16,
        ..AccountSettings::default()
    });
    let usage = provider
        .usage(
            local_query(&home),
            LocalSpawner::new().into_object(),
            Heard::default().into_object(),
        )
        .expect("answered");
    assert!(usage.buckets.is_empty(), "{usage:?}");
    assert!(seen.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&home);
}

/// `CodexAccounts::signed_in` for the Codex home `home`, with the variables Codex signs in by emptied (an empty value is no
/// login) and `extra` set over that.
fn signed_in_with(home: &Path, extra: &[(&str, &str)]) -> coqui_acp_api::SignedInCheck {
    provider()
        .signed_in(
            coqui_acp_api::SignedInQuery::new().environment(signed_in_environment(home, extra)),
        )
        .expect("it answers")
}

fn signed_in_environment(home: &Path, extra: &[(&str, &str)]) -> coqui_acp_api::Environment {
    let mut environment = coqui_acp_api::Environment::new();
    for name in coqui_acp_codex::signed_in::SIGN_IN_VARIABLES {
        environment.insert(*name, "");
    }
    environment.insert("CODEX_HOME", home.to_string_lossy().into_owned());
    for (name, value) in extra {
        environment.insert(*name, *value);
    }
    environment
}

#[test]
fn an_auth_file_with_a_login_is_signed_in_and_shows_nothing_of_it() {
    let home = scratch("signed-in-file");
    std::fs::write(home.join("auth.json"), JWT_FILE).expect("a login");
    let answer = signed_in_with(&home, &[]);
    assert_eq!(answer, coqui_acp_api::SignedInCheck::signed_in());
    assert!(!format!("{answer:?}").contains("access_token"));
    assert_eq!(
        std::fs::read_to_string(home.join("auth.json")).unwrap(),
        JWT_FILE,
        "the login is read, never written"
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn no_auth_file_or_an_empty_one_is_signed_out_and_the_reason_holds_no_path() {
    let home = scratch("signed-in-none");
    let missing = signed_in_with(&home, &[]);
    assert_eq!(missing.state, coqui_acp_api::SignedInState::SignedOut);
    let reason = missing.reason.expect("a reason");
    assert!(reason.contains("auth.json"), "{reason}");
    assert!(reason.contains("CODEX_API_KEY"), "{reason}");
    assert!(!reason.contains(&*home.to_string_lossy()), "{reason}");
    for text in ["", "{}", "\n"] {
        std::fs::write(home.join("auth.json"), text).unwrap();
        assert_eq!(
            signed_in_with(&home, &[]).state,
            coqui_acp_api::SignedInState::SignedOut,
            "{text:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_key_variable_counts_by_its_name_and_never_by_its_value() {
    let home = scratch("signed-in-variable");
    for name in coqui_acp_codex::signed_in::SIGN_IN_VARIABLES {
        let answer = signed_in_with(&home, &[(name, CANARY)]);
        assert_eq!(answer, coqui_acp_api::SignedInCheck::by_variable(*name));
        assert!(!format!("{answer:?}").contains(CANARY));
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_login_kept_in_the_keyring_is_asked_for_by_presence_under_the_name_codex_keeps_it() {
    use coqui_acp_codex::signed_in::{check, keyring_user};
    use coqui_acp_harness::keyring::Presence;
    use std::cell::RefCell;
    let home = scratch("signed-in-keyring");
    let environment = signed_in_environment(&home, &[]);
    let asked: RefCell<Vec<(String, String)>> = RefCell::new(Vec::new());
    let ask = |answer: Presence| {
        asked.borrow_mut().clear();
        let lookup = |service: &str, user: &str, _wait: Duration| {
            asked.borrow_mut().push((service.into(), user.into()));
            answer.clone()
        };
        check(&environment, Duration::from_secs(1), &lookup)
    };
    // The default store is the file: the keyring is not asked.
    assert_eq!(
        ask(Presence::Present).state,
        coqui_acp_api::SignedInState::SignedOut
    );
    assert!(asked.borrow().is_empty());
    for store in ["keyring", "auto"] {
        std::fs::write(
            home.join("config.toml"),
            format!("cli_auth_credentials_store = \"{store}\"\n"),
        )
        .unwrap();
        assert_eq!(
            ask(Presence::Present),
            coqui_acp_api::SignedInCheck::signed_in(),
            "{store}"
        );
        let user = keyring_user(&home);
        assert!(user.starts_with("cli|") && user.len() == 4 + 16, "{user}");
        assert_eq!(*asked.borrow(), [("Codex Auth".to_owned(), user)]);
        // Not found, or a keyring that did not answer, is not signed out: the name was not measured.
        for answer in [Presence::Absent, Presence::Unknown("slow".into())] {
            let said = ask(answer);
            assert_eq!(said.state, coqui_acp_api::SignedInState::Unknown, "{store}");
            assert!(!said.reason.unwrap().contains(&*home.to_string_lossy()));
        }
    }
    // In `auto` a file with a login answers first; in `keyring` it is not where Codex looks.
    std::fs::write(home.join("auth.json"), JWT_FILE).unwrap();
    assert_eq!(
        ask(Presence::Absent),
        coqui_acp_api::SignedInCheck::signed_in(),
        "auto, with the file"
    );
    std::fs::write(
        home.join("config.toml"),
        "cli_auth_credentials_store = \"keyring\"\n",
    )
    .unwrap();
    assert_eq!(
        ask(Presence::Absent).state,
        coqui_acp_api::SignedInState::Unknown
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_codex_list_with_no_model_is_a_failed_listing_that_says_why() {
    let dir = scratch("models-empty");
    std::fs::write(dir.join("auth.json"), "a login").expect("a login");
    let environment: coqui_acp_api::Environment =
        [("CODEX_HOME", dir.to_string_lossy().into_owned())]
            .into_iter()
            .collect();
    let listed = |answer: &str| {
        std::fs::write(dir.join("fake-models"), answer).expect("the list");
        listing_of(fake(), environment.clone())
    };
    for (answer, why) in [
        (r#"{"data":[]}"#, "Codex's model list is empty"),
        (
            r#"{"data":[{"displayName":"a"},{"model":""},{"model":"h","hidden":true}]}"#,
            "no entry of Codex's model list has an id (2 read)",
        ),
    ] {
        let listing = listed(answer);
        assert!(!listing.known && listing.models.is_empty(), "{listing:?}");
        assert_eq!(
            listing.unknown_kind,
            Some(coqui_acp_api::UnknownKind::Failed)
        );
        assert_eq!(listing.unknown_because.as_deref(), Some(why));
    }
    // An empty page after one with a model ends the list.
    let paged = listed(r#"{"data":[{"displayName":"a"},{"model":"one"}],"nextCursor":"2"}"#);
    assert!(paged.known, "{paged:?}");
    assert_eq!(paged.models.len(), 1, "{paged:?}");
    assert_eq!(paged.models[0].id, "one");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A JWT that ends in 2100, its payload `{"exp":4102444800}`; nothing signs it.
const ENDS_IN_2100: &str = "eyJhbGciOiJub25lIn0.eyJleHAiOjQxMDI0NDQ4MDB9.sig";

/// A kept ChatGPT login as `codex login` writes it. Every member that must not reach a session holds the canary.
fn kept_login(access: &str) -> String {
    format!(
        r#"{{"auth_mode":"chatgpt","OPENAI_API_KEY":"{CANARY}","tokens":{{"id_token":"stand-in-id","access_token":"{access}","refresh_token":"{CANARY}","account_id":"stand-in-account","other":"{CANARY}"}},"last_refresh":"2026-12-01T00:00:00Z","another":"{CANARY}"}}"#
    )
}

fn login_grant(text: &str) -> AccountGrant {
    AccountGrant::new("acct", "codex-chatgpt")
        .credentials(credentials_of(&[("auth_file", text)]))
        .state_dir("kept")
}

#[test]
fn a_session_copy_of_a_chatgpt_login_has_an_empty_refresh_token_and_no_other_secret() {
    let copy = provider()
        .session_copy(SessionCopyRequest::new(login_grant(&kept_login(
            ENDS_IN_2100,
        ))))
        .expect("copied");
    let credentials = copy.credentials.expose();
    assert_eq!(credentials.keys().collect::<Vec<_>>(), ["auth_file"]);
    let file: serde_json::Value =
        serde_json::from_str(credentials.get("auth_file").expect("the file")).expect("JSON");
    assert_eq!(
        file,
        serde_json::json!({
            "auth_mode": "chatgpt",
            "OPENAI_API_KEY": null,
            "tokens": {
                "id_token": "stand-in-id",
                "access_token": ENDS_IN_2100,
                "refresh_token": "",
                "account_id": "stand-in-account",
            },
            "last_refresh": "2026-12-01T00:00:00Z",
        })
    );
    assert!(
        copy.expires_at
            .is_some_and(|at| at.starts_with("2100-01-01T00:00:00"))
    );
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
    let token = AccountGrant::new("acct", "codex-access-token")
        .credentials(credentials_of(&[("access_token", CANARY)]));
    assert_eq!(refused(token), Status::GUATIAO_ERR_UNSUPPORTED);
    for kind in ["codex-api-key", "harness-login"] {
        let grant = AccountGrant::new("acct", kind);
        assert_eq!(refused(grant), Status::GUATIAO_ERR_BAD_VALUE, "{kind}");
    }
    let empty = AccountGrant::new("acct", "codex-chatgpt");
    assert_eq!(refused(empty), Status::GUATIAO_ERR_BAD_VALUE);
    assert_eq!(
        refused(login_grant(&kept_login(""))),
        Status::GUATIAO_ERR_GONE
    );
}

/// The copy crosses the library's boundary, a start on it places the copy and nothing else, and the stand-in answers.
#[test]
fn codex_runs_on_a_session_copy_made_by_the_loaded_library() {
    let mut registry = Registry::new("coqui-acp-codex-tests", "1.0");
    registry.load_file(&library()).expect("the library loads");
    let offered = registry
        .offer::<dyn AccountProvider>("codex_accounts")
        .expect("the library offers it")
        .expect("its table is this crate's kind")
        .instantiate(&Value::from(Map::new()))
        .expect("the settings fit");
    let copy = offered
        .session_copy(SessionCopyRequest::new(login_grant(&kept_login(
            ENDS_IN_2100,
        ))))
        .expect("copied");

    let dir = scratch("session-copy");
    let grant = AccountGrant::new("acct", "codex-chatgpt")
        .credentials(copy.credentials.expose().clone())
        .state_dir(dir.to_string_lossy());
    let files = Files::new(Arc::new(spawner(&dir)));
    let mut launch = CodexLaunch::new(&dir);
    launch.executable = fake().into();
    let hold = accounts::apply(&grant, &mut launch, &files)
        .expect("applied")
        .hold(&Arc::new(Accounts::new()), &files)
        .expect("placed")
        .expect("a login is held");
    let placed = std::fs::read_to_string(dir.join("auth.json")).expect("the copy");
    assert!(!placed.contains(CANARY), "no renewal token in the session");

    let (sender, events) = mpsc::channel();
    let session = CodexSession::start(&launch, &PlainSpawn, CodexSettings::new(), move |event| {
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
fn the_kinds_say_how_codex_takes_a_renewed_token() {
    let offer = accounts::offer();
    let takes = |kind: &str| offer.kind(kind).expect("listed").takes_renewed;
    assert_eq!(takes("codex-chatgpt"), Some(TakesRenewed::ReadsFile));
    assert_eq!(takes("codex-access-token"), None);
    assert_eq!(
        accounts::catalog()
            .kind("codex-chatgpt")
            .expect("listed")
            .takes_renewed,
        Some(TakesRenewed::ReadsFile),
        "the harness says the same"
    );
}
