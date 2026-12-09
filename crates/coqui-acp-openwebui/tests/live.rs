//! The provider against a running Open WebUI, for a maintainer who has one: `OPENWEBUI_LIVE_URL` (its address, on this machine),
//! `OPENWEBUI_LIVE_EMAIL` and `OPENWEBUI_LIVE_PASSWORD` name an administrator made for the test, and `OPENWEBUI_LIVE_KEYS` is
//! `on` or `off` as the server's `ENABLE_API_KEYS` is. Ignored otherwise; it reads nothing of a person's own.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    clippy::print_stdout,
    reason = "tests name what they use from std and report what they saw"
)]

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::sync::{Mutex, PoisonError};

use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountLoss, AccountModelsQuery, AccountProvider, AccountRenewal,
    AccountUsageQuery, Credentials, LoginAnswer, LoginForm, LoginOutcome, LoginPrompter,
    LoginRequest, OpenUrl, ProcessSpawner,
};
use coqui_acp_harness::LocalSpawner;
use coqui_acp_openwebui::OpenWebUiAccounts;
use coqui_acp_openwebui::account::{API_KEY, KIND, LDAP, PASSWORD, SET_KEY};
use serde_json::{Value, json};

fn value(json: &Value) -> coqui_acp_api::guatiao::Value {
    guatiao_serde::from_serde(json.clone()).expect("JSON is a value")
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"))
}

struct Person {
    secret: String,
    user: String,
    password: String,
    said: Mutex<Vec<String>>,
}

impl LoginPrompter for &'static Person {
    fn say(&self, text: &str) -> Result<(), ProviderError> {
        self.said
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(text.to_owned());
        Ok(())
    }

    fn open_url(&self, _open: OpenUrl) -> Result<(), ProviderError> {
        Err(ProviderError::new(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "a sign-in here needs no page",
        ))
    }

    fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        let mut secrets = Credentials::new();
        let values = if form.title.starts_with("Sign in") {
            secrets.insert("password", self.password.clone());
            json!({"user": self.user})
        } else {
            secrets.insert("api_key", self.secret.clone());
            json!({})
        };
        Ok(LoginAnswer::new(value(&values), secrets))
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(false)
    }
}

struct NoKeeper;

impl AccountKeeper for NoKeeper {
    fn renewed(&self, _renewal: AccountRenewal) -> Result<(), ProviderError> {
        Ok(())
    }

    fn lost(&self, _loss: AccountLoss) -> Result<(), ProviderError> {
        Ok(())
    }
}

fn spawner() -> Object<dyn ProcessSpawner> {
    LocalSpawner::new().into_object()
}

fn person(secret: &str) -> &'static Person {
    Box::leak(Box::new(Person {
        secret: secret.to_owned(),
        user: env("OPENWEBUI_LIVE_EMAIL"),
        password: env("OPENWEBUI_LIVE_PASSWORD"),
        said: Mutex::default(),
    }))
}

fn sign_in(
    method: &str,
    address: &str,
    person: &'static Person,
) -> Result<LoginOutcome, ProviderError> {
    let result = OpenWebUiAccounts.login(
        LoginRequest::new(method, "unused").inputs(value(&json!({"base_url": address}))),
        spawner(),
        person.into_object(),
    );
    if let Err(error) = &result {
        println!("{method} refused: {}", error.message());
    }
    result
}

fn key_of(outcome: &LoginOutcome) -> String {
    outcome
        .credentials
        .expose()
        .get(API_KEY)
        .expect("a key")
        .to_owned()
}

fn grant(address: &str, key: &str) -> AccountGrant {
    AccountGrant::new("id-live", KIND)
        .settings(value(&json!({"base_url": address})))
        .credentials(Credentials::from_iter([(API_KEY, key)]))
}

/// One plain HTTP/1.1 call to a server on this machine: the status and the body.
fn http(
    address: &str,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (u16, Value) {
    let host = address.trim_start_matches("http://");
    let mut stream = TcpStream::connect(host).expect("the server");
    let auth = bearer.map_or(String::new(), |b| format!("Authorization: Bearer {b}\r\n"));
    let text = body.map(Value::to_string).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{auth}Accept: application/json\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )
    .expect("sent");
    let mut raw = String::new();
    stream.read_to_string(&mut raw).expect("read");
    let (head, rest) = raw.split_once("\r\n\r\n").expect("a response");
    let status = head
        .split(' ')
        .nth(1)
        .expect("status")
        .parse()
        .expect("number");
    (status, serde_json::from_str(rest).unwrap_or(Value::Null))
}

fn keys_of(body: &Value) -> Vec<String> {
    body.as_object()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

fn totals(address: &str, key: &str) -> Value {
    http(address, "GET", "/api/v1/users/usage", Some(key), None).1["totals"].clone()
}

/// The server must be as `OPENWEBUI_LIVE_KEYS` says, and the account must have no key when it is `on`
/// (the run is prepared by deleting it), so the first password sign-in is the one that makes it.
#[test]
#[ignore = "needs a running Open WebUI and its OPENWEBUI_LIVE_* variables"]
fn a_running_open_webui() {
    let address = env("OPENWEBUI_LIVE_URL");
    let keys_on = env("OPENWEBUI_LIVE_KEYS") == "on";
    let base = format!("{address}/api");

    let (status, config) = http(&address, "GET", "/api/config", None, None);
    println!("config {status} keys {:?}", keys_of(&config));
    println!("config features {:?}", keys_of(&config["features"]));

    let first = person("");
    let outcome = sign_in(PASSWORD, &address, first).expect("password sign-in");
    println!("said {:?}", first.said.lock().expect("lock"));
    let key = key_of(&outcome);
    println!(
        "password: key prefix {} length {} expires_at {:?} label {:?} checked {}",
        &key[..3],
        key.len(),
        outcome.expires_at,
        outcome.label,
        outcome.checked
    );
    let debug = format!("{outcome:?}");
    assert!(!debug.contains(&env("OPENWEBUI_LIVE_PASSWORD")));

    if keys_on {
        assert!(key.starts_with("sk-"), "an account key");
        assert!(outcome.expires_at.is_none());
        assert!(first.said.lock().expect("lock").is_empty());

        // The account has a key now: the server shows only a hint of it, so a second sign-in keeps its session.
        let (status, body) = http(&address, "GET", "/api/v1/auths/api_key", Some(&key), None);
        println!("api_key read with the key: {status} {body}");
        let second = person("");
        let again = sign_in(PASSWORD, &address, second).expect("a second sign-in");
        println!(
            "second sign-in: key prefix {} expires_at {:?} said {:?}",
            &key_of(&again)[..3],
            again.expires_at,
            second.said.lock().expect("lock")
        );
        assert!(again.expires_at.is_some());
        assert_eq!(second.said.lock().expect("lock").len(), 1);
        // And it did not replace the key: the first one still works.
        let (status, _) = http(&address, "GET", "/api/models", Some(&key), None);
        assert_eq!(status, 200, "the account's key still works");

        let by_key = sign_in(SET_KEY, &address, person(&format!(" {key}\n"))).expect("key");
        assert_eq!(key_of(&by_key), key);
        let wrong = sign_in(
            SET_KEY,
            &address,
            person("sk-00000000000000000000000000000000"),
        )
        .expect_err("a wrong key");
        println!("wrong key: {}", wrong.message());
        assert!(wrong.message().starts_with("login refused"));
        assert!(!wrong.message().contains("sk-0000"));

        let listing = OpenWebUiAccounts
            .models(
                AccountModelsQuery::new(grant(&base, &key)),
                spawner(),
                NoKeeper.into_object(),
            )
            .expect("models");
        let ids: Vec<&str> = listing.models.iter().map(|m| m.id.as_str()).collect();
        println!(
            "models known {} {ids:?} because {:?}",
            listing.known, listing.unknown_because
        );
        assert!(listing.known);
        let (_, raw) = http(&address, "GET", "/api/models", Some(&key), None);
        println!("models raw first entry {}", raw["data"][0]);

        let before = totals(&address, &key);
        println!("usage totals before an API call {before}");
        let (status, answer) = http(
            &address,
            "POST",
            "/api/chat/completions",
            Some(&key),
            Some(&json!({"model": "stub-model", "messages": [{"role": "user", "content": "hi"}]})),
        );
        println!("API chat completion {status} {answer}");
        let after = totals(&address, &key);
        println!("usage totals after an API call {after}");

        let (status, usage) = http(&address, "GET", "/api/v1/users/usage", Some(&key), None);
        println!(
            "usage raw {status} keys {:?} top_models {}",
            keys_of(&usage),
            usage["top_models"]
        );
        let report = OpenWebUiAccounts
            .usage(
                AccountUsageQuery::new(grant(&base, &key)),
                spawner(),
                NoKeeper.into_object(),
            )
            .expect("usage");
        let ids: Vec<&str> = report.buckets.iter().map(|b| b.id.as_str()).collect();
        println!("usage supported {} buckets {ids:?}", report.supported);
        assert!(report.supported);
        assert!(ids.starts_with(&["tokens", "input_tokens", "output_tokens"]));

        let ldap = sign_in(LDAP, &address, person("")).expect_err("ldap is off");
        assert!(ldap.message().starts_with("login refused"));
    } else {
        assert!(!key.starts_with("sk-"), "a session token");
        assert!(outcome.expires_at.is_some());
        assert_eq!(first.said.lock().expect("lock").len(), 1);
        let (status, body) = http(&address, "GET", "/api/v1/auths/api_key", Some(&key), None);
        println!("api_key route with the JWT {status} {body}");
        let listing = OpenWebUiAccounts
            .models(
                AccountModelsQuery::new(grant(&base, &key)),
                spawner(),
                NoKeeper.into_object(),
            )
            .expect("models");
        println!("models with the JWT known {}", listing.known);
        assert!(listing.known);
        let by_key = sign_in(
            SET_KEY,
            &address,
            person("sk-00000000000000000000000000000000"),
        )
        .expect_err("no keys here");
        println!("key method with keys off: {}", by_key.message());
    }
}
