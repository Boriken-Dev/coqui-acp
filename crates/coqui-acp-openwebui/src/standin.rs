//! A stand-in Open WebUI on loopback: the routes the provider calls, with a switch for each state a real server can be in. It is
//! written from Open WebUI's source and compared with a running 0.14.0 (`tests/live.rs`).
//!
//! Available to hosts through the `standin` feature.
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "a loopback server uses std"
)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

/// The key a person made in Open WebUI.
pub const KEY: &str = "sk-0123456789abcdef0123456789abcdef";
/// The session token a sign-in returns.
pub const JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJpZCI6InVzZXIifQ.signature";
/// The email and password the stand-in accepts.
pub const EMAIL: &str = "person@example.com";
/// The password the stand-in accepts, for the email and for the LDAP user `ldapuser`.
pub const PASSWORD: &str = "correct horse battery";

/// What a sign-in answers.
#[derive(Debug, Clone)]
pub enum Signin {
    /// A session, with an end time or none (`JWT_EXPIRES_IN=-1`).
    Session(Option<i64>),
    /// Two-factor sign-in: `enroll`, `verify` or `recover`.
    Mfa(&'static str),
    /// An account no administrator approved.
    Pending,
    /// Password sign-in is switched off.
    Off,
    /// Too many attempts.
    Limited,
}

/// What the account's key route answers.
#[derive(Debug, Clone)]
pub enum Keys {
    /// The account has this key.
    Has(String),
    /// The account has none; a POST makes one.
    None,
    /// The server (or the user's permissions) allows no API keys.
    Off,
}

/// The switches.
#[derive(Debug, Clone)]
pub struct Switches {
    /// Whether the server's configuration offers the email and password form.
    pub login_form: bool,
    /// Whether the server's configuration offers LDAP.
    pub ldap: bool,
    /// What a sign-in answers.
    pub signin: Signin,
    /// What the account's key route answers.
    pub keys: Keys,
    /// Whether `/api/v1/users/usage` exists (a server before 0.12 has none).
    pub usage: bool,
    /// Whether the server answers its model list with a redirect.
    pub redirect_models: bool,
}

impl Default for Switches {
    fn default() -> Self {
        Self {
            login_form: true,
            ldap: false,
            signin: Signin::Session(Some(4_102_444_800)),
            keys: Keys::None,
            usage: true,
            redirect_models: false,
        }
    }
}

/// One request the stand-in saw.
#[derive(Debug, Clone)]
pub struct Seen {
    /// The HTTP method.
    pub method: String,
    /// The request path.
    pub path: String,
    /// The `Authorization` header, empty when none was sent.
    pub authorization: String,
    /// The request body.
    pub body: String,
}

#[derive(Debug)]
struct State {
    switches: Switches,
    seen: Vec<Seen>,
}

/// The stand-in server.
#[derive(Debug)]
pub struct OpenWebUi {
    /// The server's root address, `http://127.0.0.1:<port>`.
    pub address: String,
    state: Arc<Mutex<State>>,
}

impl OpenWebUi {
    /// Starts a server on an ephemeral loopback port with these switches.
    pub fn start(switches: Switches) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = format!("http://{}", listener.local_addr().expect("an address"));
        let state = Arc::new(Mutex::new(State {
            switches,
            seen: Vec::new(),
        }));
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, &shared);
            }
        });
        Self { address, state }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every request so far, oldest first.
    pub fn seen(&self) -> Vec<Seen> {
        self.lock().seen.clone()
    }

    /// The requests of `method` to `path`.
    pub fn calls(&self, method: &str, path: &str) -> Vec<Seen> {
        self.seen()
            .into_iter()
            .filter(|each| each.method == method && each.path == path)
            .collect()
    }

    /// Changes the switches while the server runs.
    pub fn set(&self, change: impl FnOnce(&mut Switches)) {
        change(&mut self.lock().switches);
    }
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) {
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
    let length: usize = header("content-length").parse().unwrap_or(0);
    let mut body = vec![0_u8; length];
    if stream.read_exact(&mut body).is_err() {
        return;
    }
    let body = String::from_utf8_lossy(&body).into_owned();
    let method = line.split(' ').next().unwrap_or_default().to_owned();
    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let authorization = header("authorization");
    let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
    guard.seen.push(Seen {
        method: method.clone(),
        path: path.clone(),
        authorization: authorization.clone(),
        body: body.clone(),
    });
    let switches = guard.switches.clone();
    let bearer = authorization.strip_prefix("Bearer ").unwrap_or_default();
    let (status, extra, answer) = answer(&switches, &mut guard, &method, &path, bearer, &body);
    drop(guard);
    let answer = answer.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
        answer.len()
    );
}

fn forbidden(detail: &str) -> (&'static str, String, Value) {
    ("403 Forbidden", String::new(), json!({"detail": detail}))
}

fn answer(
    switches: &Switches,
    state: &mut State,
    method: &str,
    path: &str,
    bearer: &str,
    body: &str,
) -> (&'static str, String, Value) {
    let ok = |value: Value| ("200 OK", String::new(), value);
    let known = |keys: &Keys| {
        bearer == JWT || matches!(keys, Keys::Has(key) if key == bearer) || bearer == KEY
    };
    let unauthorized = || {
        (
            "401 Unauthorized",
            String::new(),
            json!({"detail": "Not authenticated"}),
        )
    };
    match (method, path) {
        ("GET", "/api/config") => ok(json!({
            "version": "0.13.5",
            "features": {
                "enable_login_form": switches.login_form,
                "enable_ldap": switches.ldap,
            },
        })),
        ("POST", "/api/v1/auths/signin") => {
            let sent: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            match &switches.signin {
                Signin::Off => forbidden("Action prohibited"),
                Signin::Limited => (
                    "429 Too Many Requests",
                    String::new(),
                    json!({"detail": "Too many requests"}),
                ),
                _ if sent["email"] != EMAIL || sent["password"] != PASSWORD => (
                    "400 Bad Request",
                    String::new(),
                    json!({"detail": "The email or password provided is incorrect"}),
                ),
                other => session(other),
            }
        }
        ("POST", "/api/v1/auths/ldap") => {
            let sent: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            if !switches.ldap {
                (
                    "400 Bad Request",
                    String::new(),
                    json!({"detail": "LDAP authentication is not enabled"}),
                )
            } else if sent["user"] != "ldapuser" || sent["password"] != PASSWORD {
                (
                    "400 Bad Request",
                    String::new(),
                    json!({"detail": "The email or password provided is incorrect"}),
                )
            } else {
                session(&switches.signin)
            }
        }
        ("GET" | "POST", "/api/v1/auths/api_key") => {
            if bearer != JWT && bearer != KEY {
                return unauthorized();
            }
            match (&switches.keys, method) {
                (Keys::Off, _) => forbidden("API key creation is not allowed"),
                // A read answers a hint of the key (`sk-…` and its last four characters), never the key.
                (Keys::Has(key), "GET") => ok(json!({"api_key": hint(key)})),
                (Keys::None, "GET") => (
                    "404 Not Found",
                    String::new(),
                    json!({"detail": "API key not found"}),
                ),
                // A POST replaces the key the account has.
                (_, _) => {
                    state.switches.keys = Keys::Has(KEY.to_owned());
                    ok(json!({"api_key": KEY}))
                }
            }
        }
        ("GET", "/api/models") => {
            if switches.redirect_models {
                return (
                    "302 Found",
                    "Location: http://127.0.0.1:9/elsewhere\r\n".to_owned(),
                    json!({}),
                );
            }
            if !known(&switches.keys) {
                return unauthorized();
            }
            ok(json!({"data": [
                {"id": "gpt-5", "name": "GPT 5", "info": {"meta": {"description": "A workspace model", "capabilities": {"vision": true}}}},
                {"id": "llama3", "name": "llama3"},
                {"id": "gpt-5", "name": "duplicate"},
            ]}))
        }
        ("GET", "/api/v1/users/usage") => {
            if !known(&switches.keys) {
                return unauthorized();
            }
            if !switches.usage {
                return (
                    "404 Not Found",
                    String::new(),
                    json!({"detail": "Not Found"}),
                );
            }
            ok(json!({
                "totals": {"lifetime_tokens": 1200, "input_tokens": 700, "output_tokens": 500, "messages": 12},
                "top_models": [
                    {"model_id": "gpt-5", "messages": 8, "input_tokens": 500, "output_tokens": 300, "total_tokens": 800},
                    {"model_id": "llama3", "messages": 4, "input_tokens": 200, "output_tokens": 200, "total_tokens": 400},
                ],
            }))
        }
        _ => (
            "404 Not Found",
            String::new(),
            json!({"detail": "Not Found"}),
        ),
    }
}

/// What Open WebUI shows of a key it keeps.
fn hint(key: &str) -> String {
    let tail: String = key
        .chars()
        .skip(key.chars().count().saturating_sub(4))
        .collect();
    format!("{}…{tail}", key.chars().take(3).collect::<String>())
}

fn session(signin: &Signin) -> (&'static str, String, Value) {
    match signin {
        Signin::Session(expires_at) => (
            "200 OK",
            String::new(),
            json!({
                "token": JWT,
                "token_type": "Bearer",
                "expires_at": expires_at,
                "email": EMAIL,
                "role": "user",
                "permissions": {},
            }),
        ),
        Signin::Mfa(step) => (
            "200 OK",
            String::new(),
            json!({"next_step": step, "challenge_token": "x".repeat(24), "expires_in": 300}),
        ),
        Signin::Pending => ("200 OK", String::new(), json!({"next_step": "pending"})),
        Signin::Off | Signin::Limited => unreachable!("answered before"),
    }
}
