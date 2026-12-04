//! OpenAI API-key accounts against an HTTP stand-in on loopback.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "the stand-in uses std networking and threads"
)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::time::Duration;

use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountLoss, AccountModelsQuery, AccountProvider, AccountRef,
    AccountRenewal, AccountUsageQuery, Credentials, LoginAnswer, LoginForm, LoginPrompter,
    LoginRequest, OpenUrl, ProcessSpawner, RenewRequest, UnknownKind, WatchRequest,
};
use coqui_acp_harness::LocalSpawner;
use coqui_acp_openai::{CREDENTIAL, KIND, OpenAiAccounts};
use serde_json::json;

fn value(json: &serde_json::Value) -> coqui_acp_api::guatiao::Value {
    guatiao_serde::from_serde(json.clone()).expect("JSON is a value")
}

const KEY: &str = "test-openai-key";
const NO_KEY: &str = "test-rejected-key";
const MODELS: &str = r#"{"data":[{"id":"gpt-a"},{"id":"gpt-b"}]}"#;
const RATE_HEADERS: &str = "x-ratelimit-limit-requests: 50\r\nx-ratelimit-remaining-requests: 40\r\nx-ratelimit-reset-requests: 6m0s\r\n";

struct Person;

impl LoginPrompter for Person {
    fn say(&self, _: &str) -> Result<(), ProviderError> {
        Ok(())
    }

    fn open_url(&self, _: OpenUrl) -> Result<(), ProviderError> {
        panic!("typed sign-in opens no page");
    }

    fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        assert_eq!(form.title, "Enter the OpenAI API key");
        let secrets = Credentials::from_iter([(CREDENTIAL, format!(" {KEY}\n"))]);
        Ok(LoginAnswer::new(value(&json!({})), secrets))
    }

    fn cancelled(&self) -> Result<bool, ProviderError> {
        Ok(false)
    }
}

struct Keeper;

impl AccountKeeper for Keeper {
    fn renewed(&self, _: AccountRenewal) -> Result<(), ProviderError> {
        panic!("the key cannot renew");
    }

    fn lost(&self, _: AccountLoss) -> Result<(), ProviderError> {
        panic!("reading the listing does not discard the key");
    }
}

fn spawner() -> Object<dyn ProcessSpawner> {
    LocalSpawner::new().into_object()
}

fn grant(base_url: &str, key: &str) -> AccountGrant {
    AccountGrant::new("id-one", KIND)
        .settings(value(&json!({"base_url": base_url})))
        .credentials(Credentials::from_iter([(CREDENTIAL, key)]))
}

struct Reply {
    path: &'static str,
    key: &'static str,
    status: &'static str,
    headers: &'static str,
    body: &'static str,
}

/// Answers the specified requests in order and checks exactly where the bearer token was sent.
fn with_api(replies: &[Reply], run: impl FnOnce(&str)) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("nonblocking accept");
    let address = format!("http://{}/v1", listener.local_addr().expect("an address"));
    std::thread::scope(|scope| {
        let server = scope.spawn(move || {
            for reply in replies {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(std::time::Instant::now() < deadline, "expected {}", reply.path);
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("accept failed: {error}"),
                    }
                };
                stream.set_nonblocking(false).expect("blocking stream");
                stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).expect("request line");
                assert_eq!(line.split_whitespace().nth(1), Some(reply.path));
                let mut bearer = None;
                for header in reader.lines() {
                    let header = header.expect("header");
                    if header.is_empty() {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':')
                        && name.eq_ignore_ascii_case("authorization")
                    {
                        bearer = Some(value.trim().to_owned());
                    }
                }
                assert_eq!(bearer, Some(format!("Bearer {}", reply.key)));
                write!(
                    stream,
                    "HTTP/1.1 {}\r\nContent-Type: application/json\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n{}",
                    reply.status, reply.headers, reply.body.len(), reply.body,
                )
                .expect("response");
            }
        });
        run(&address);
        server.join().expect("API requests matched");
    });
}

#[test]
fn sign_in_keeps_the_key_in_credentials_and_validates_the_settings() {
    let login = |inputs| {
        OpenAiAccounts.login(
            LoginRequest::new("api-key", "work").inputs(value(&inputs)),
            spawner(),
            Person.into_object(),
        )
    };
    let outcome = login(json!({"base_url": "http://127.0.0.1:9/v1/"})).expect("a typed key");
    assert_eq!(outcome.kind, KIND);
    assert_eq!(outcome.credentials.expose().get(CREDENTIAL), Some(KEY));
    assert_eq!(outcome.label.as_deref(), Some("127.0.0.1:9"));
    assert_eq!(
        outcome.settings,
        value(&json!({"base_url": "http://127.0.0.1:9/v1"}))
    );
    assert!(!format!("{outcome:?}").contains(KEY));
    for inputs in [
        json!({"api_key": KEY}),
        json!({"base_url": "ftp://localhost"}),
        json!({"base_url": format!("http://localhost/v1?key={KEY}")}),
    ] {
        let error = login(inputs).expect_err("invalid inputs");
        assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
        assert!(!error.message().contains(KEY));
    }
}

#[test]
fn the_model_list_comes_from_the_keys_endpoint() {
    with_api(
        &[
            Reply {
                path: "/v1/models",
                key: KEY,
                status: "200 OK",
                headers: "",
                body: MODELS,
            },
            Reply {
                path: "/v1/models",
                key: NO_KEY,
                status: "401 Unauthorized",
                headers: "",
                body: "{}",
            },
        ],
        |base| {
            let models = |key| {
                OpenAiAccounts
                    .models(
                        AccountModelsQuery::new(grant(base, key)),
                        spawner(),
                        Keeper.into_object(),
                    )
                    .expect("model listing")
            };
            let known = models(KEY);
            assert!(known.known);
            let ids: Vec<_> = known.models.iter().map(|model| model.id.as_str()).collect();
            assert_eq!(ids, ["gpt-a", "gpt-b"]);
            let refused = models(NO_KEY);
            assert_eq!(refused.unknown_kind, Some(UnknownKind::Failed));
            let reason = refused.unknown_because.expect("reason");
            assert!(
                reason.contains("401") && !reason.contains(NO_KEY),
                "{reason}"
            );
        },
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}/v1", listener.local_addr().expect("an address"));
    drop(listener);
    let failed = OpenAiAccounts
        .models(
            AccountModelsQuery::new(grant(&address, KEY)),
            spawner(),
            Keeper.into_object(),
        )
        .expect("model listing");
    assert_eq!(failed.unknown_kind, Some(UnknownKind::Failed));
}

#[test]
fn rate_headers_and_gateway_budget_are_reported_when_present() {
    with_api(
        &[
            Reply {
                path: "/v1/models",
                key: KEY,
                status: "200 OK",
                headers: RATE_HEADERS,
                body: MODELS,
            },
            Reply {
                path: "/key/info",
                key: KEY,
                status: "200 OK",
                headers: "",
                body: r#"{"info":{"spend":2.0,"max_budget":10.0}}"#,
            },
            Reply {
                path: "/v1/models",
                key: KEY,
                status: "200 OK",
                headers: "",
                body: MODELS,
            },
            Reply {
                path: "/key/info",
                key: KEY,
                status: "404 Not Found",
                headers: "",
                body: "{}",
            },
            Reply {
                path: "/v1/models",
                key: NO_KEY,
                status: "401 Unauthorized",
                headers: "",
                body: "{}",
            },
            Reply {
                path: "/key/info",
                key: NO_KEY,
                status: "401 Unauthorized",
                headers: "",
                body: "{}",
            },
        ],
        |base| {
            let usage = |key| {
                OpenAiAccounts.usage(
                    AccountUsageQuery::new(grant(base, key)),
                    spawner(),
                    Keeper.into_object(),
                )
            };
            let report = usage(KEY).expect("usage report");
            let requests = report
                .buckets
                .iter()
                .find(|bucket| bucket.id == "requests")
                .expect("requests");
            assert_eq!(requests.limit, Some(50));
            assert_eq!(requests.remaining, Some(40));
            assert!(report.buckets.iter().any(|bucket| bucket.id == "budget"));
            let absent = usage(KEY).expect("unsupported report");
            assert!(!absent.supported && absent.buckets.is_empty());
            let refused = usage(NO_KEY).expect_err("refused");
            assert_eq!(refused.status, Status::GUATIAO_ERR_GONE);
            assert!(!refused.message().contains(NO_KEY));
        },
    );
}

#[test]
fn the_provider_owns_the_openai_standard_and_the_key_neither_renews_nor_watches() {
    let account = grant("http://127.0.0.1:9/v1", KEY);
    assert_eq!(
        OpenAiAccounts
            .provides(account.reference())
            .expect("provides"),
        ["openai-api"]
    );
    assert_eq!(
        OpenAiAccounts
            .provides(AccountRef::new("id-other", "codex-chatgpt"))
            .expect_err("another provider owns it")
            .status,
        Status::GUATIAO_ERR_BAD_VALUE,
    );
    assert_eq!(
        OpenAiAccounts
            .renew(RenewRequest::new(account.clone()), spawner())
            .expect_err("unsupported")
            .status,
        Status::GUATIAO_ERR_UNSUPPORTED,
    );
    let Err(refused) =
        OpenAiAccounts.watch(WatchRequest::new(account), spawner(), Keeper.into_object())
    else {
        panic!("a key has nothing to watch");
    };
    assert_eq!(refused.status, Status::GUATIAO_ERR_UNSUPPORTED);
}
