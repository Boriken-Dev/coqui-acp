//! An Anthropic API-key account against a loopback stand-in for the API: signing in with a typed key, the models it lists, the rate
//! limits and a gateway's budget it reports, and the kinds this provider does not make.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "tests name what they use from std, and a server is std's"
)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};

use coqui_acp_anthropic::account::{API_KEY, KIND, SET_KEY};
use coqui_acp_anthropic::{AnthropicAccounts, LIBRARY};
use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountLoss, AccountModelsQuery, AccountProvider, AccountRef,
    AccountRenewal, AccountUsageQuery, Credentials, LoginAnswer, LoginForm, LoginPrompter,
    LoginRequest, OpenUrl, ProcessSpawner, RenewRequest, UnknownKind,
};
use coqui_acp_harness::LocalSpawner;
use serde_json::{Value, json};

fn value(json: &serde_json::Value) -> coqui_acp_api::guatiao::Value {
    guatiao_serde::from_serde(json.clone()).expect("JSON is a value")
}

const KEY: &str = "sk-ant-test-0001";

/// One request the stand-in saw: its request line and the key it carried.
#[derive(Debug, Clone)]
struct Seen {
    line: String,
    key: String,
    version: String,
}

/// A stand-in Anthropic API: `GET /v1/models` for `KEY` with rate-limit headers, and `/key/info` when it plays a gateway.
struct Api {
    address: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Api {
    fn start(gateway: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("an address"));
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, gateway, &log);
            }
        });
        Self { address, seen }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn serve(mut stream: TcpStream, gateway: bool, log: &Mutex<Vec<Seen>>) {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.lines();
    let line = lines.next().unwrap_or_default().to_owned();
    let header = |name: &str| {
        text.lines()
            .filter_map(|each| each.split_once(':'))
            .find(|(each, _)| each.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim().to_owned())
            .unwrap_or_default()
    };
    let key = header("x-api-key");
    let bearer = header("authorization");
    log.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Seen {
            line: line.clone(),
            key: key.clone(),
            version: header("anthropic-version"),
        });
    let path = line.split(' ').nth(1).unwrap_or_default();
    let (status, extra, body) = if path.starts_with("/v1/models") && key == KEY {
        (
            "200 OK",
            "anthropic-ratelimit-requests-limit: 50\r\nanthropic-ratelimit-requests-remaining: 40\r\nanthropic-ratelimit-requests-reset: 2030-01-01T00:00:00Z\r\n",
            json!({"data": [{"id": "claude-a", "display_name": "Claude A"}, {"id": "claude-b"}], "has_more": false}),
        )
    } else if path.starts_with("/key/info") && gateway && bearer == format!("Bearer {KEY}") {
        (
            "200 OK",
            "",
            json!({"info": {"spend": 2.0, "max_budget": 10.0}}),
        )
    } else if path.starts_with("/v1/models") {
        ("401 Unauthorized", "", json!({"error": "no"}))
    } else {
        ("404 Not Found", "", json!({}))
    };
    let body = body.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The person: types the key asked for.
struct Person {
    key: String,
    asked: Mutex<Vec<String>>,
}

impl LoginPrompter for Person {
    fn say(&self, _text: &str) -> Result<(), ProviderError> {
        Ok(())
    }

    fn open_url(&self, _open: OpenUrl) -> Result<(), ProviderError> {
        Err(ProviderError::new(
            Status::GUATIAO_ERR_UNSUPPORTED,
            "a key needs no page",
        ))
    }

    fn ask(&self, form: LoginForm) -> Result<LoginAnswer, ProviderError> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(form.title.clone());
        let mut secrets = Credentials::new();
        secrets.insert("api_key", format!(" {}\n", self.key));
        Ok(LoginAnswer::new(value(&json!({})), secrets))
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

fn grant(base: Option<&str>, key: &str) -> AccountGrant {
    let settings = base.map_or_else(|| json!({}), |base| json!({"base_url": base}));
    AccountGrant::new("id-one", KIND)
        .settings(value(&settings))
        .credentials(Credentials::from_iter([(API_KEY, key)]))
        .provides(["anthropic-api"])
}

fn sign_in(method: &str, inputs: &Value) -> Result<coqui_acp_api::LoginOutcome, ProviderError> {
    let person = Person {
        key: KEY.to_owned(),
        asked: Mutex::default(),
    };
    AnthropicAccounts.login(
        LoginRequest::new(method, "unused").inputs(value(inputs)),
        spawner(),
        person.into_object(),
    )
}

#[test]
fn the_kind_is_offered_by_this_library_and_provides_the_anthropic_api() {
    assert_eq!(LIBRARY, "coqui-acp-anthropic");
    let offer = AnthropicAccounts.offers().expect("an offer");
    let ids: Vec<&str> = offer.kinds.iter().map(|kind| kind.id.as_str()).collect();
    assert_eq!(ids, [KIND]);
    assert_eq!(offer.kinds[0].provides, ["anthropic-api"]);
    let ways: Vec<&str> = offer.logins.iter().map(|way| way.id.as_str()).collect();
    assert_eq!(ways, [SET_KEY]);
    assert_eq!(offer.usage, [KIND]);
    let provides = AnthropicAccounts
        .provides(AccountRef::new("id-one", KIND))
        .expect("provides");
    assert_eq!(provides, ["anthropic-api"]);
    assert_eq!(
        AnthropicAccounts
            .provides(AccountRef::new("id-one", "openai-api-key"))
            .expect_err("not its kind")
            .status,
        Status::GUATIAO_ERR_BAD_VALUE
    );
}

#[test]
fn a_typed_key_makes_an_account_and_the_key_is_in_no_outcome_text() {
    let outcome = sign_in(SET_KEY, &json!({})).expect("signed in");
    assert_eq!(outcome.kind, KIND);
    assert_eq!(outcome.credentials.expose().get(API_KEY), Some(KEY));
    assert!(!format!("{outcome:?}").contains(KEY));
    let named =
        sign_in(SET_KEY, &json!({"base_url": "http://127.0.0.1:4000/"})).expect("with an address");
    assert_eq!(named.label.as_deref(), Some("127.0.0.1:4000"));
    // The address is the one the person wrote, without its trailing slash; the key is never in the settings.
    let settings: Value = guatiao_serde::adapt::from_value(&named.settings).expect("settings");
    assert_eq!(settings, json!({"base_url": "http://127.0.0.1:4000"}));
    for bad in [
        sign_in("auth-token", &json!({})),
        sign_in(SET_KEY, &json!({"base_url": "ftp://example.com"})),
        sign_in(SET_KEY, &json!({"api_key": KEY})),
    ] {
        let why = bad.expect_err("refused");
        assert_eq!(why.status, Status::GUATIAO_ERR_BAD_VALUE);
        assert!(!why.message().contains(KEY));
    }
}

#[test]
fn the_models_are_the_apis_list_and_a_refused_key_is_said() {
    let api = Api::start(false);
    let listing = AnthropicAccounts
        .models(
            AccountModelsQuery::new(grant(Some(&api.address), KEY)),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect("an answer");
    assert!(listing.known, "{:?}", listing.unknown_because);
    let ids: Vec<&str> = listing
        .models
        .iter()
        .map(|model| model.id.as_str())
        .collect();
    assert_eq!(ids, ["claude-a", "claude-b"]);
    let refused = AnthropicAccounts
        .models(
            AccountModelsQuery::new(grant(Some(&api.address), "sk-ant-wrong")),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect("an answer");
    assert_eq!(refused.unknown_kind, Some(UnknownKind::Failed));
    let said = refused.unknown_because.expect("why");
    assert!(
        said.contains("401") && !said.contains("sk-ant-wrong"),
        "{said}"
    );
    // The key went to the address of the account, with the API's version header.
    assert!(
        api.seen()
            .iter()
            .all(|each| each.version == "2023-06-01" && each.line.contains("/v1/models"))
    );
}

#[test]
fn usage_is_the_rate_limit_headers_and_behind_an_address_the_gateways_budget() {
    let plain = Api::start(false);
    let report = AnthropicAccounts
        .usage(
            AccountUsageQuery::new(grant(Some(&plain.address), KEY)),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect("a report");
    let ids: Vec<&str> = report
        .buckets
        .iter()
        .map(|bucket| bucket.id.as_str())
        .collect();
    assert_eq!(ids, ["requests"], "{report:?}");
    assert_eq!(report.buckets[0].limit, Some(50));
    assert_eq!(report.buckets[0].remaining, Some(40));
    let gateway = Api::start(true);
    let both = AnthropicAccounts
        .usage(
            AccountUsageQuery::new(grant(Some(&gateway.address), KEY)),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect("a report");
    assert!(
        both.buckets.iter().any(|bucket| bucket.id == "budget"),
        "{both:?}"
    );
    assert!(
        gateway
            .seen()
            .iter()
            .any(|each| each.line.contains("/key/info")),
        "a gateway is asked for the key's budget"
    );
    assert!(
        plain
            .seen()
            .iter()
            .all(|each| !each.line.contains("/key/info") || each.key.is_empty()),
    );
    let wrong = AnthropicAccounts
        .usage(
            AccountUsageQuery::new(grant(Some(&plain.address), "sk-ant-wrong")),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect_err("refused");
    assert!(!wrong.message().contains("sk-ant-wrong"));
}

#[test]
fn nothing_renews_or_is_watched_and_another_kind_is_refused() {
    let renew = AnthropicAccounts
        .renew(RenewRequest::new(grant(None, KEY)), spawner())
        .expect_err("an API key is not renewed");
    assert_eq!(renew.status, Status::GUATIAO_ERR_UNSUPPORTED);
    let other = AccountGrant::new("id-one", "claude-login")
        .credentials(Credentials::from_iter([(API_KEY, KEY)]));
    for refused in [
        AnthropicAccounts
            .models(
                AccountModelsQuery::new(other.clone()),
                spawner(),
                NoKeeper.into_object(),
            )
            .map(|_| ()),
        AnthropicAccounts
            .usage(
                AccountUsageQuery::new(other),
                spawner(),
                NoKeeper.into_object(),
            )
            .map(|_| ()),
    ] {
        assert_eq!(
            refused.expect_err("another kind").status,
            Status::GUATIAO_ERR_BAD_VALUE
        );
    }
}
