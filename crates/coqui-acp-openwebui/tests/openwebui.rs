//! An Open WebUI account against a loopback stand-in for the server: each way to sign in, what a server that will not let a program
//! in says, the models and token totals it reports, and the key going only to the address of the account.
//!
//! The stand-in is written from Open WebUI's source and compared with a running 0.14.0 by `tests/live.rs`.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "tests name what they use from std"
)]

use std::sync::{Mutex, PoisonError};

use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountLoss, AccountModelsQuery, AccountProvider, AccountRef,
    AccountRenewal, AccountUsageQuery, Coverage, Credentials, LoginAnswer, LoginForm, LoginOutcome,
    LoginPrompter, LoginRequest, OpenUrl, ProcessSpawner, RenewRequest, Unit, UnknownKind,
    WatchRequest,
};
use coqui_acp_harness::LocalSpawner;
use coqui_acp_openwebui::account::{API_KEY, KIND, LDAP, PASSWORD, SET_KEY};
use coqui_acp_openwebui::standin::{
    EMAIL, JWT, KEY, Keys, OpenWebUi, PASSWORD as SECRET, Signin, Switches,
};
use coqui_acp_openwebui::{LIBRARY, OpenWebUiAccounts};
use serde_json::{Value, json};

fn value(json: &serde_json::Value) -> coqui_acp_api::guatiao::Value {
    guatiao_serde::from_serde(json.clone()).expect("JSON is a value")
}

/// The person: types what the form asks, and records what they were shown.
struct Person {
    key: String,
    user: String,
    password: String,
    asked: Mutex<Vec<String>>,
    said: Mutex<Vec<String>>,
}

impl Person {
    fn new(user: &str) -> Self {
        Self {
            key: KEY.to_owned(),
            user: user.to_owned(),
            password: SECRET.to_owned(),
            asked: Mutex::default(),
            said: Mutex::default(),
        }
    }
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
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(form.title.clone());
        let mut secrets = Credentials::new();
        let values = if form.title.starts_with("Sign in") {
            secrets.insert("password", self.password.clone());
            json!({"user": self.user})
        } else {
            secrets.insert("api_key", format!(" {}\n", self.key));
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

fn grant(address: &str, key: &str) -> AccountGrant {
    AccountGrant::new("id-one", KIND)
        .settings(value(&json!({"base_url": address})))
        .credentials(Credentials::from_iter([(API_KEY, key)]))
        .provides(["openai-api", "anthropic-api"])
}

/// Signs in by `method` at `server`, as `person`; the person outlives the call, as the host's does.
fn sign_in(
    method: &str,
    server: &OpenWebUi,
    person: &'static Person,
) -> Result<LoginOutcome, ProviderError> {
    OpenWebUiAccounts.login(
        LoginRequest::new(method, "unused").inputs(value(&json!({"base_url": server.address}))),
        spawner(),
        person.into_object(),
    )
}

fn person(user: &str) -> &'static Person {
    Box::leak(Box::new(Person::new(user)))
}

fn key_of(outcome: &LoginOutcome) -> String {
    outcome
        .credentials
        .expose()
        .get(API_KEY)
        .expect("a key")
        .to_owned()
}

fn refusal(result: Result<LoginOutcome, ProviderError>) -> String {
    let error = result.expect_err("refused");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE, "{error:?}");
    let said = error.message().to_owned();
    assert!(said.starts_with("login refused"), "{said}");
    for secret in [SECRET, KEY, JWT] {
        assert!(!said.contains(secret), "a secret is in {said}");
    }
    said
}

#[test]
fn the_kind_is_offered_by_this_library_and_provides_both_apis() {
    assert_eq!(LIBRARY, "coqui-acp-openwebui");
    let offer = OpenWebUiAccounts.offers().expect("an offer");
    let ids: Vec<&str> = offer.kinds.iter().map(|kind| kind.id.as_str()).collect();
    assert_eq!(ids, [KIND]);
    assert_eq!(offer.kinds[0].provides, ["openai-api", "anthropic-api"]);
    let ways: Vec<&str> = offer.logins.iter().map(|way| way.id.as_str()).collect();
    assert_eq!(ways, [SET_KEY, PASSWORD, LDAP]);
    assert_eq!(offer.usage, [KIND]);
    assert_eq!(
        OpenWebUiAccounts
            .provides(AccountRef::new("id-one", KIND))
            .expect("provides"),
        ["openai-api", "anthropic-api"]
    );
    assert_eq!(
        OpenWebUiAccounts
            .provides(AccountRef::new("id-one", "openai-api-key"))
            .expect_err("not its kind")
            .status,
        Status::GUATIAO_ERR_BAD_VALUE
    );
}

#[test]
fn a_typed_key_is_checked_against_the_model_list_and_the_address_is_completed() {
    let server = OpenWebUi::start(Switches::default());
    let outcome = sign_in(SET_KEY, &server, person(EMAIL)).expect("signed in");
    assert_eq!(outcome.kind, KIND);
    assert_eq!(key_of(&outcome), KEY);
    assert!(outcome.checked && outcome.expires_at.is_none());
    assert!(!format!("{outcome:?}").contains(KEY));
    // The key is never in the settings, and the address is the API's.
    let settings: Value = guatiao_serde::adapt::from_value(&outcome.settings).expect("settings");
    assert_eq!(
        settings,
        json!({"base_url": format!("{}/api", server.address)})
    );
    let models = server.calls("GET", "/api/models");
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].authorization, format!("Bearer {KEY}"));
}

#[test]
fn a_key_the_server_refuses_or_a_bad_address_makes_no_account() {
    let server = OpenWebUi::start(Switches {
        keys: Keys::Has("sk-someone-elses".to_owned()),
        ..Switches::default()
    });
    // The server knows another key only: the typed one is `KEY`, which `known` still accepts, so test a wrong one by a person.
    let mut wrong = Person::new(EMAIL);
    wrong.key = "sk-wrong".to_owned();
    let wrong: &'static Person = Box::leak(Box::new(wrong));
    let said = refusal(sign_in(SET_KEY, &server, wrong));
    assert!(said.contains("did not accept"), "{said}");
    let bad = OpenWebUiAccounts.login(
        LoginRequest::new(SET_KEY, "unused").inputs(value(&json!({"base_url": "ftp://x"}))),
        spawner(),
        person(EMAIL).into_object(),
    );
    assert_eq!(
        bad.expect_err("refused").status,
        Status::GUATIAO_ERR_BAD_VALUE
    );
    let unknown = sign_in("auth-token", &server, person(EMAIL));
    assert_eq!(
        unknown.expect_err("no such method").status,
        Status::GUATIAO_ERR_BAD_VALUE
    );
}

#[test]
fn a_redirect_is_not_followed_and_the_key_goes_nowhere_else() {
    let server = OpenWebUi::start(Switches {
        redirect_models: true,
        ..Switches::default()
    });
    refusal(sign_in(SET_KEY, &server, person(EMAIL)));
    assert_eq!(server.seen().len(), 1, "{:?}", server.seen());
}

#[test]
fn a_password_sign_in_makes_the_accounts_key_and_keeps_neither_password_nor_session() {
    let server = OpenWebUi::start(Switches::default());
    let outcome = sign_in(PASSWORD, &server, person(EMAIL)).expect("signed in");
    assert_eq!(key_of(&outcome), KEY);
    assert_eq!(outcome.label.as_deref(), Some(EMAIL));
    assert!(outcome.checked && outcome.expires_at.is_none());
    let text = format!("{outcome:?}");
    assert!(!text.contains(SECRET) && !text.contains(JWT) && !text.contains(KEY));
    // The account had no key, so one was read, found missing and made, in that order.
    let routes: Vec<String> = server
        .seen()
        .iter()
        .map(|each| format!("{} {}", each.method, each.path))
        .collect();
    assert_eq!(
        routes,
        [
            "GET /api/config",
            "POST /api/v1/auths/signin",
            "GET /api/v1/auths/api_key",
            "POST /api/v1/auths/api_key",
            "GET /api/models",
        ]
    );
    // The password is in the sign-in's body and nowhere else; the session is a bearer only on the key routes.
    for each in server.seen() {
        assert_eq!(
            each.body.contains(SECRET),
            each.path == "/api/v1/auths/signin",
            "{each:?}"
        );
        assert!(!each.authorization.contains(SECRET));
    }
    assert_eq!(
        server.calls("GET", "/api/v1/auths/api_key")[0].authorization,
        format!("Bearer {JWT}")
    );
    assert_eq!(
        server.calls("GET", "/api/models")[0].authorization,
        format!("Bearer {KEY}")
    );
}

#[test]
fn an_account_that_has_a_key_never_gets_another_and_keeps_the_session_it_signed_in_with() {
    let server = OpenWebUi::start(Switches {
        keys: Keys::Has(KEY.to_owned()),
        ..Switches::default()
    });
    let who = person(EMAIL);
    let outcome = sign_in(PASSWORD, &server, who).expect("signed in");
    // The server answers a read of the key with a hint (`sk-…cdef`): not a key a program can send.
    let held = key_of(&outcome);
    assert_eq!(held, JWT);
    assert!(outcome.expires_at.is_some() && outcome.checked);
    // A POST would have replaced the key every other program holds.
    assert!(server.calls("POST", "/api/v1/auths/api_key").is_empty());
    let said = who.said.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("already has an API key"), "{said:?}");
}

#[test]
fn where_the_server_gives_no_keys_the_session_is_kept_with_its_end_and_the_person_is_told() {
    let server = OpenWebUi::start(Switches {
        keys: Keys::Off,
        ..Switches::default()
    });
    let who = person(EMAIL);
    let outcome = sign_in(PASSWORD, &server, who).expect("signed in");
    assert_eq!(key_of(&outcome), JWT);
    assert_eq!(outcome.expires_at.as_deref(), Some("2100-01-01T00:00:00Z"));
    let said = who.said.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("ends"), "{said:?}");
    drop(said);
    // A session with no end (`JWT_EXPIRES_IN=-1`) has no end time.
    server.set(|switches| switches.signin = Signin::Session(None));
    let endless = sign_in(PASSWORD, &server, person(EMAIL)).expect("signed in");
    assert_eq!(key_of(&endless), JWT);
    assert!(endless.expires_at.is_none());
}

#[test]
fn what_a_server_that_will_not_let_a_program_in_says_is_said_in_words() {
    for (signin, words) in [
        (Signin::Mfa("verify"), "two-factor"),
        (Signin::Mfa("enroll"), "two-factor"),
        (Signin::Mfa("recover"), "two-factor"),
        (Signin::Pending, "approval"),
        (Signin::Off, "no password sign-in"),
        (Signin::Limited, "too many attempts"),
    ] {
        let server = OpenWebUi::start(Switches {
            signin: signin.clone(),
            ..Switches::default()
        });
        let said = refusal(sign_in(PASSWORD, &server, person(EMAIL)));
        assert!(said.contains(words), "{signin:?}: {said}");
        // Nothing past the sign-in was asked: no key was read or made.
        assert!(
            server.calls("GET", "/api/v1/auths/api_key").is_empty()
                && server.calls("POST", "/api/v1/auths/api_key").is_empty(),
            "{signin:?}"
        );
    }
    let server = OpenWebUi::start(Switches::default());
    let said = refusal(sign_in(PASSWORD, &server, person("someone@example.com")));
    assert!(said.contains("not accepted"), "{said}");
}

#[test]
fn a_server_with_no_login_form_is_told_before_the_password_is_asked() {
    let server = OpenWebUi::start(Switches {
        login_form: false,
        ..Switches::default()
    });
    let who = person(EMAIL);
    let said = refusal(sign_in(PASSWORD, &server, who));
    assert!(said.contains("key method"), "{said}");
    assert!(
        who.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    );
    assert!(server.calls("POST", "/api/v1/auths/signin").is_empty());
}

#[test]
fn ldap_signs_in_where_the_server_has_it_and_is_refused_where_it_has_not() {
    let server = OpenWebUi::start(Switches {
        ldap: true,
        ..Switches::default()
    });
    let outcome = sign_in(LDAP, &server, person("ldapuser")).expect("signed in");
    assert_eq!(key_of(&outcome), KEY);
    assert_eq!(outcome.label.as_deref(), Some("ldapuser"));
    let body = &server.calls("POST", "/api/v1/auths/ldap")[0].body;
    assert!(body.contains("ldapuser") && body.contains(SECRET));
    assert!(server.calls("POST", "/api/v1/auths/signin").is_empty());
    let without = OpenWebUi::start(Switches::default());
    let said = refusal(sign_in(LDAP, &without, person("ldapuser")));
    assert!(said.contains("no LDAP"), "{said}");
    let wrong = refusal(sign_in(LDAP, &server, person("someone")));
    assert!(wrong.contains("not accepted"), "{wrong}");
}

#[test]
fn the_models_are_the_servers_list_and_a_refused_key_is_said() {
    let server = OpenWebUi::start(Switches::default());
    let listing = OpenWebUiAccounts
        .models(
            AccountModelsQuery::new(grant(&format!("{}/api", server.address), KEY)),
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
    assert_eq!(ids, ["gpt-5", "llama3"]);
    let first = &listing.models[0];
    assert_eq!(first.name.as_deref(), Some("GPT 5"));
    assert_eq!(first.description.as_deref(), Some("A workspace model"));
    assert_eq!(first.capabilities, ["image_input"]);
    // A capability the server did not list is not reported, and a name equal to the id is no name.
    assert!(listing.models[1].capabilities.is_empty() && listing.models[1].name.is_none());
    // The address a person typed without `/api` works too.
    let typed = OpenWebUiAccounts
        .models(
            AccountModelsQuery::new(grant(&server.address, KEY)),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect("an answer");
    assert!(typed.known);
    let refused = OpenWebUiAccounts
        .models(
            AccountModelsQuery::new(grant(&server.address, "sk-wrong")),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect("an answer");
    assert!(!refused.known && refused.models.is_empty());
    assert_eq!(refused.unknown_kind, Some(UnknownKind::Failed));
    let said = refused.unknown_because.expect("why");
    assert!(
        said.contains("sign in again") && !said.contains("sk-wrong"),
        "{said}"
    );
    assert!(
        server
            .seen()
            .iter()
            .all(|each| each.path == "/api/models" && each.method == "GET")
    );
}

#[test]
fn usage_is_the_token_totals_with_no_limit_the_server_never_gave() {
    let server = OpenWebUi::start(Switches::default());
    let report = OpenWebUiAccounts
        .usage(
            AccountUsageQuery::new(grant(&server.address, KEY)),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect("a report");
    assert!(report.supported);
    assert_eq!(report.account.as_deref(), Some("id-one"));
    let ids: Vec<&str> = report
        .buckets
        .iter()
        .map(|bucket| bucket.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "tokens",
            "input_tokens",
            "output_tokens",
            "model:gpt-5",
            "model:llama3"
        ]
    );
    let used: Vec<Option<u64>> = report.buckets.iter().map(|bucket| bucket.used).collect();
    assert_eq!(
        used,
        [Some(1200), Some(700), Some(500), Some(800), Some(400)]
    );
    for bucket in &report.buckets {
        assert_eq!(bucket.unit, Unit::Tokens);
        assert!(
            bucket.limit.is_none() && bucket.remaining.is_none(),
            "{bucket:?}"
        );
        assert!(bucket.observed_at > 0);
    }
    assert_eq!(
        report.buckets[3].models,
        Coverage::Only {
            models: vec!["gpt-5".to_owned()]
        }
    );
    assert_eq!(report.observed_at, report.buckets[0].observed_at);
}

#[test]
fn a_server_without_totals_says_so_and_a_refused_key_is_an_error_without_the_key() {
    let server = OpenWebUi::start(Switches {
        usage: false,
        ..Switches::default()
    });
    let report = OpenWebUiAccounts
        .usage(
            AccountUsageQuery::new(grant(&server.address, KEY)),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect("an answer");
    assert!(!report.supported && report.buckets.is_empty());
    assert!(report.unsupported_because.is_some());
    let wrong = OpenWebUiAccounts
        .usage(
            AccountUsageQuery::new(grant(&server.address, "sk-wrong")),
            spawner(),
            NoKeeper.into_object(),
        )
        .expect_err("refused");
    assert!(!wrong.message().contains("sk-wrong"));
}

#[test]
fn nothing_renews_or_is_watched_and_another_kind_is_refused() {
    let renew = OpenWebUiAccounts
        .renew(
            RenewRequest::new(grant("http://127.0.0.1:9", KEY)),
            spawner(),
        )
        .expect_err("a key is not renewed");
    assert_eq!(renew.status, Status::GUATIAO_ERR_UNSUPPORTED);
    let Err(watch) = OpenWebUiAccounts.watch(
        WatchRequest::new(grant("http://127.0.0.1:9", KEY)),
        spawner(),
        NoKeeper.into_object(),
    ) else {
        panic!("a key has nothing to watch, and nothing refused");
    };
    assert_eq!(watch.status, Status::GUATIAO_ERR_UNSUPPORTED);
    let other = AccountGrant::new("id-one", "claude-login")
        .credentials(Credentials::from_iter([(API_KEY, KEY)]));
    for refused in [
        OpenWebUiAccounts
            .models(
                AccountModelsQuery::new(other.clone()),
                spawner(),
                NoKeeper.into_object(),
            )
            .map(|_| ()),
        OpenWebUiAccounts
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

/// An address that answers every request with `body`.
fn answering(body: &'static str) -> String {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    address
}

#[test]
fn a_server_list_with_no_model_is_a_failed_listing_that_says_why() {
    let ask = |body: &'static str| {
        OpenWebUiAccounts
            .models(
                AccountModelsQuery::new(grant(&answering(body), KEY)),
                spawner(),
                NoKeeper.into_object(),
            )
            .expect("a listing")
    };
    for (body, why) in [
        (r#"{"data":[]}"#, "the server's model list is empty"),
        (
            r#"{"data":[{"name":"a"},{"id":""}]}"#,
            "no entry of the server's model list has an id (2 read)",
        ),
    ] {
        let listing = ask(body);
        assert!(!listing.known && listing.models.is_empty(), "{listing:?}");
        assert_eq!(listing.unknown_kind, Some(UnknownKind::Failed));
        assert_eq!(listing.unknown_because.as_deref(), Some(why));
    }
    let mixed = ask(r#"{"data":[{"name":"a"},{"id":"one"}]}"#);
    assert!(mixed.known && mixed.models.len() == 1, "{mixed:?}");
}
