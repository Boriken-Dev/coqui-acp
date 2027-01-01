//! The hook plugin: what Claude Code's own hooks tell the adapter that its output stream does not.
//!
//! A session started with [`HookSettings`] gets a plugin of its own, written to a private directory of this machine and loaded
//! with `--plugin-dir`, so nothing is written to the person's settings. Its hooks are `http` hooks to a loopback listener
//! ([`HookReceiver`]) that only a request carrying the session's secret reaches. A hook never answers: it only reports, and the
//! listener replies `{}`, so a hook can neither grant nor refuse a call; the ACP request stays the one gate.
//!
//! Measured on Claude Code 2.1.330 against a loopback stand-in for the model: `StopFailure` fires for a 400, 429, 500 and 529
//! answer and not for a 401 or a 402, and its post arrives a few tens of milliseconds after the turn's `result` line, so a turn's
//! end waits for it, briefly ([`HookSettings::wait`]). `PostModelSwitch` and `Notification` did not fire in any run: their
//! handlers are in place for a version that sends them. A hook's `url` takes no variable, so the file is written for each session.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::net::{Ipv4Addr, SocketAddr};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use core::time::Duration;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Instant;

use coqui_acp_api::usage::{LimitHit, LimitKind, Source};
use coqui_acp_harness::event::{Event, TurnEnd};
use serde_json::{Value, json};

/// The environment variable that carries the session's secret to the hooks: a hook's header names it, and the secret is never
/// written to the plugin's files.
pub const TOKEN_VARIABLE: &str = "COQUI_ACP_HOOK_TOKEN";

/// The header a hook sends the secret in.
const TOKEN_HEADER: &str = "x-coqui-token";

/// The events the plugin listens to. `SessionStart` is left out: Claude Code runs no http hook for it.
const EVENTS: &[&str] = &[
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
    "PostCompact",
    "PostModelSwitch",
    "Notification",
];

/// The `TurnMeta` keys the hooks write, in the harness's namespaced form.
pub const META_STOP_ERROR: &str = "claude:stop_error";
/// The subagents that ended in the turn: a list of `{agent_id, agent_type, text?}`.
pub const META_SUBAGENTS: &str = "claude:subagents";
/// The compactions of the turn: a list of `{trigger}`.
pub const META_COMPACTIONS: &str = "claude:compactions";
/// A model change inside the turn that Claude Code made by itself: `{from, to, source}`.
pub const META_MODEL_SWITCH: &str = "claude:model_switch";
/// Claude Code waited out a usage limit, or gave up: the `Notification` type.
pub const META_QUOTA_AUTO_RESUME: &str = "claude:quota_auto_resume";

/// How the hook plugin runs. Every value is a setting with a default, and any value is taken.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct HookSettings {
    /// How long a turn that failed waits for its `StopFailure` before it ends without it. Default 500 ms.
    pub wait: Duration,
    /// The largest request body the listener reads, in bytes; a larger one is refused. Default 1 MiB.
    pub max_body: usize,
    /// How long a connection may send nothing before it is given up. Default 5 s.
    pub read_timeout: Duration,
    /// How long a connection may take for its whole request, counted from when it was accepted; past it the connection is closed
    /// and its place is free. Default 10 s, which is as long as Claude Code waits for a hook's answer.
    pub request_timeout: Duration,
    /// The connections the listener serves at once; another is closed unanswered. Default 16.
    pub max_connections: usize,
    /// What else the plugin carries besides its hooks. Default nothing.
    pub content: PluginContent,
}

/// A subagent definition the plugin carries, run by Claude Code as `coqui-acp:<name>` on a Claude model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RoleAgent {
    /// Its name: lower-case letters, digits and dashes, the file's name.
    pub name: String,
    /// When Claude Code should use it, one line.
    pub description: String,
    /// A model alias or id (`haiku`, `sonnet`, `opus`); Claude Code's own when absent.
    pub model: Option<String>,
    /// Its instructions.
    pub instructions: String,
}

impl RoleAgent {
    /// A definition with no model of its own.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        description: impl Into<String>,
        instructions: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            model: None,
            instructions: instructions.into(),
        }
    }

    /// Whether the name can be a file's name and an agent's: letters, digits and dashes, 1 to 64, starting with a letter.
    #[must_use]
    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 64
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    }

    /// The agent's file: front matter with the values quoted as JSON strings (which YAML reads), then the instructions.
    fn file(&self) -> String {
        let mut text = format!(
            "---\nname: {}\ndescription: {}\n",
            json!(self.name),
            json!(one_line(&self.description))
        );
        if let Some(model) = &self.model {
            text.push_str(&format!("model: {}\n", json!(one_line(model))));
        }
        text.push_str("---\n");
        text.push_str(&self.instructions);
        text.push('\n');
        text
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the plugin carries beside its hooks: a skill, subagent definitions and what a compaction is told to keep.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PluginContent {
    /// The skill `coqui-acp:delegate`, which teaches the agent to hand a task to another agent or role with the delegation tools
    /// (`delegate_targets`, `delegate_task`, `task_status`, `cancel`) a host gives it. Loaded on demand, not in every prompt.
    pub delegate_skill: bool,
    /// Subagent definitions. They run on Claude models only: a role served by another harness goes through the delegation tool.
    pub roles: Vec<RoleAgent>,
    /// Instructions for every compaction (`PreCompact` stdout), such as the role and the current task to keep in the summary.
    pub compact_instructions: Option<String>,
}

/// The text of the delegate skill.
const DELEGATE_SKILL: &str = "---
name: delegate
description: Hand a self-contained task to another agent, model or role (planner, executor, reviewer) through the delegation tools and read back its result. Use it when the work suits another role better, or can run beside yours.
---
Use the delegation tools you were given: `delegate_targets` lists the sources, accounts and models you can hand work to and the roles the person defined; `delegate_task` starts a task; `task_status` reads it (or waits for it); `cancel` stops it.

1. Say the whole task in `task`: the other agent sees nothing of this conversation unless you pass it. Name the files it needs, what done looks like and what it must not touch.
2. Pick `role` when the person defined one for this kind of work; otherwise a `source` from `delegate_targets`. Do not name a model the list does not offer.
3. Read the result with `task_status` and check it before you rely on it. A task that failed or ran out of allowance can be handed to the same role again.
4. Do not delegate what you can do faster yourself, and never hand over a secret.
";

impl HookSettings {
    /// The defaults.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            wait: Duration::from_millis(500),
            max_body: 1024 * 1024,
            read_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(10),
            max_connections: 16,
            content: PluginContent {
                delegate_skill: false,
                roles: Vec::new(),
                compact_instructions: None,
            },
        }
    }
}

impl Default for HookSettings {
    fn default() -> Self {
        Self::new()
    }
}

/// What `StopFailure`'s `error` says went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StopError {
    /// `rate_limit`: a 429.
    RateLimit,
    /// `authentication_failed`.
    AuthenticationFailed,
    /// `oauth_org_not_allowed`.
    OauthOrgNotAllowed,
    /// `account_on_hold`.
    AccountOnHold,
    /// `billing_error`.
    BillingError,
    /// `invalid_request`, a 400: a prompt that is too long among them.
    InvalidRequest,
    /// `model_not_found`.
    ModelNotFound,
    /// `server_error`: a 5xx, 529 included.
    ServerError,
    /// `max_output_tokens`: the turn's cap, not an allowance.
    MaxOutputTokens,
    /// `cloud_credential_error`.
    CloudCredentialError,
    /// Any other name, as Claude Code gave it.
    Other(String),
}

impl StopError {
    /// Reads Claude Code's name for the error.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "rate_limit" => Self::RateLimit,
            "authentication_failed" => Self::AuthenticationFailed,
            "oauth_org_not_allowed" => Self::OauthOrgNotAllowed,
            "account_on_hold" => Self::AccountOnHold,
            "billing_error" => Self::BillingError,
            "invalid_request" => Self::InvalidRequest,
            "model_not_found" => Self::ModelNotFound,
            "server_error" => Self::ServerError,
            "max_output_tokens" => Self::MaxOutputTokens,
            "cloud_credential_error" => Self::CloudCredentialError,
            other => Self::Other(other.to_string()),
        }
    }

    /// Claude Code's name for it.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::RateLimit => "rate_limit",
            Self::AuthenticationFailed => "authentication_failed",
            Self::OauthOrgNotAllowed => "oauth_org_not_allowed",
            Self::AccountOnHold => "account_on_hold",
            Self::BillingError => "billing_error",
            Self::InvalidRequest => "invalid_request",
            Self::ModelNotFound => "model_not_found",
            Self::ServerError => "server_error",
            Self::MaxOutputTokens => "max_output_tokens",
            Self::CloudCredentialError => "cloud_credential_error",
            Self::Other(name) => name,
        }
    }
}

/// A turn that ended in an API error, as `StopFailure` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StopFailure {
    /// What went wrong.
    pub error: StopError,
    /// The HTTP status and body, when Claude Code gave them.
    pub details: Option<String>,
    /// The error as Claude Code worded it for the person: the turn's last message.
    pub message: Option<String>,
    /// The effort level in force, when the event named it.
    pub effort: Option<String>,
}

impl StopFailure {
    /// The limit this failure states, and whether the work can go on elsewhere; `None` when it is no limit (a server error, the
    /// turn's own output cap, an unknown model, a request that was wrong for another reason).
    ///
    /// A login that is out (`authentication_failed`, `account_on_hold`, ...) is the member's, not the work's, so another one can
    /// take the work. `rate_limit` is only the API's own rate limit here: a plan's window, which a `rate_limit_event` states, is
    /// kept when the stream already named it.
    ///
    /// A full context window is not told here: the event has only words for it, which the model may have written. The `result`
    /// line's `terminal_reason` says it.
    #[must_use]
    pub fn limit(&self) -> Option<(LimitKind, bool)> {
        match &self.error {
            StopError::RateLimit => Some((LimitKind::RateLimit, true)),
            StopError::BillingError => Some((LimitKind::Credit, true)),
            StopError::AuthenticationFailed
            | StopError::OauthOrgNotAllowed
            | StopError::AccountOnHold
            | StopError::CloudCredentialError => Some((LimitKind::Unclassified, true)),
            StopError::InvalidRequest
            | StopError::ModelNotFound
            | StopError::ServerError
            | StopError::MaxOutputTokens
            | StopError::Other(_) => None,
        }
    }

    fn from_input(input: &Value) -> Self {
        let text = |key: &str| input.get(key).and_then(Value::as_str).map(str::to_string);
        Self {
            error: StopError::from_name(input.get("error").and_then(Value::as_str).unwrap_or("")),
            details: text("error_details"),
            message: text("last_assistant_message"),
            effort: input
                .pointer("/effort/level")
                .and_then(Value::as_str)
                .map(str::to_string),
        }
    }
}

/// One thing Claude Code's hooks reported.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum HookEvent {
    /// The turn ended in an API error.
    StopFailure(StopFailure),
    /// A subagent started.
    SubagentStart {
        /// Its id.
        agent_id: String,
        /// Its type, `general-purpose` or a definition's name.
        agent_type: String,
    },
    /// A subagent ended.
    SubagentStop {
        /// Its id.
        agent_id: String,
        /// Its type.
        agent_type: String,
        /// Its last message.
        message: Option<String>,
    },
    /// A compaction is about to run (`manual` or `auto`).
    PreCompact {
        /// What started it.
        trigger: String,
    },
    /// A compaction ran.
    PostCompact {
        /// What started it.
        trigger: String,
    },
    /// Claude Code changed the model by itself, or the person did.
    ModelSwitch {
        /// The model before.
        from: String,
        /// The model after.
        to: String,
        /// `command`, `picker`, `sdk`, `auto` or `resume`.
        source: String,
    },
    /// A notice of Claude Code's; `quota_auto_resume_*` are its waits for a usage limit.
    Notification {
        /// The notice's type.
        kind: String,
    },
    /// An event this crate does not read, by name.
    Other(String),
}

impl HookEvent {
    /// Reads a hook's request body, the JSON Claude Code gives a hook on its standard input.
    #[must_use]
    pub fn from_json(input: &Value) -> Self {
        let text = |key: &str| {
            input
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        match input
            .get("hook_event_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "StopFailure" => Self::StopFailure(StopFailure::from_input(input)),
            "SubagentStart" => Self::SubagentStart {
                agent_id: text("agent_id"),
                agent_type: text("agent_type"),
            },
            "SubagentStop" => Self::SubagentStop {
                agent_id: text("agent_id"),
                agent_type: text("agent_type"),
                message: input
                    .get("last_assistant_message")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            },
            "PreCompact" => Self::PreCompact {
                trigger: text("trigger"),
            },
            "PostCompact" => Self::PostCompact {
                trigger: text("trigger"),
            },
            "PostModelSwitch" => Self::ModelSwitch {
                from: text("from_model"),
                to: text("to_model"),
                source: text("source"),
            },
            "Notification" => Self::Notification {
                kind: input
                    .get("notification_type")
                    .or_else(|| input.get("type"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            },
            other => Self::Other(other.to_string()),
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a session's hooks have said since its turn began: the failure the turn's end waits for, and the facts the turn's answer
/// carries as `_meta`.
#[derive(Debug, Default)]
pub struct HookState {
    inner: Mutex<Inner>,
    arrived: Condvar,
}

#[derive(Debug, Default)]
struct Inner {
    failures: VecDeque<StopFailure>,
    subagents: Vec<Value>,
    compactions: Vec<Value>,
}

impl HookState {
    /// A new turn begins: what the hooks said before is not its.
    pub fn begin_turn(&self) {
        *locked(&self.inner) = Inner::default();
    }

    /// Takes in one event, and says the `TurnMeta` that records it, when it is one a turn's answer carries.
    #[must_use]
    pub fn take(&self, event: HookEvent) -> Option<Event> {
        let mut inner = locked(&self.inner);
        let (key, value) = match event {
            HookEvent::StopFailure(failure) => {
                inner.failures.push_back(failure);
                // Never more than a few: an old one belongs to a turn nobody waits for.
                while inner.failures.len() > 4 {
                    inner.failures.pop_front();
                }
                self.arrived.notify_all();
                return None;
            }
            HookEvent::SubagentStop {
                agent_id,
                agent_type,
                message,
            } => {
                inner
                    .subagents
                    .push(json!({"agent_id": agent_id, "agent_type": agent_type, "text": message}));
                (META_SUBAGENTS, Value::Array(inner.subagents.clone()))
            }
            HookEvent::PostCompact { trigger } => {
                inner.compactions.push(json!({ "trigger": trigger }));
                (META_COMPACTIONS, Value::Array(inner.compactions.clone()))
            }
            HookEvent::ModelSwitch { from, to, source } => (
                META_MODEL_SWITCH,
                json!({"from": from, "to": to, "source": source}),
            ),
            HookEvent::Notification { kind } if kind.starts_with("quota_auto_resume") => {
                (META_QUOTA_AUTO_RESUME, Value::String(kind))
            }
            HookEvent::SubagentStart { .. }
            | HookEvent::PreCompact { .. }
            | HookEvent::Notification { .. }
            | HookEvent::Other(_) => return None,
        };
        Some(Event::TurnMeta([(key.to_string(), value)].into()))
    }

    /// The failure of the turn that just ended, waiting up to `wait` for it: Claude Code's hook arrives after the `result` line.
    #[must_use]
    pub fn failure(&self, wait: Duration) -> Option<StopFailure> {
        let deadline = Instant::now() + wait;
        let mut inner = locked(&self.inner);
        loop {
            if let Some(failure) = inner.failures.pop_front() {
                return Some(failure);
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            if left.is_zero() {
                return None;
            }
            inner = self
                .arrived
                .wait_timeout(inner, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// Folds a turn's `StopFailure` into the events that end it: the failure as `TurnMeta` under [`META_STOP_ERROR`], and, when
/// it states a limit, the turn's end as that limit (a failed turn becomes `Limited`; a limit the stream already stated keeps its
/// own kind, window and reset when that is the more exact).
pub fn refine(events: &mut Vec<Event>, failure: &StopFailure) {
    let Some(at) = events
        .iter()
        .position(|event| matches!(event, Event::TurnEnd(_)))
    else {
        return;
    };
    let mut meta = json!({ "error": failure.error.name() });
    if let Some(details) = &failure.details {
        meta["details"] = json!(details);
    }
    let stated = failure.limit();
    if let Event::TurnEnd(end) = &mut events[at] {
        match (end.clone(), stated) {
            (TurnEnd::Limited(mut hit), Some((kind, continuable))) => {
                // A plan window the stream named is exact; the API's rate limit is only the word `rate_limit`.
                if !(kind == LimitKind::RateLimit && hit.kind == Some(LimitKind::UsageQuota)) {
                    hit.kind = Some(kind);
                    hit.continuable = Some(continuable);
                }
                hit.source = Source::Reported;
                *end = TurnEnd::Limited(hit);
            }
            (TurnEnd::Failed(said), Some((kind, continuable))) => {
                let mut hit = LimitHit::new(0).kind(kind).continuable(continuable);
                hit.text = Some(failure.message.clone().unwrap_or(said.message));
                *end = TurnEnd::Limited(hit);
            }
            _ => {}
        }
    }
    events.insert(
        at,
        Event::TurnMeta([(META_STOP_ERROR.to_string(), meta)].into()),
    );
}

/// The listener a session's hooks post to: loopback only, one secret, bodies bounded, replies `{}`.
#[derive(Debug)]
pub struct HookReceiver {
    address: SocketAddr,
    token: String,
    stop: Arc<AtomicBool>,
}

type Handler = Arc<dyn Fn(HookEvent) + Send + Sync>;

impl HookReceiver {
    /// Starts listening on a free loopback port; `handler` gets each event on a thread of the listener's.
    ///
    /// # Errors
    ///
    /// The socket or its thread could not be made.
    pub fn start(
        settings: &HookSettings,
        handler: impl Fn(HookEvent) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let stop = Arc::new(AtomicBool::new(false));
        let handler: Handler = Arc::new(handler);
        let served = Arc::new(AtomicUsize::new(0));
        let (secret, settings, ending) = (token.clone(), settings.clone(), Arc::clone(&stop));
        thread::Builder::new()
            .name("coqui-acp-claude-hooks".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if ending.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(stream) = stream else { continue };
                    let accepted = Instant::now();
                    if served.fetch_add(1, Ordering::SeqCst) >= settings.max_connections {
                        served.fetch_sub(1, Ordering::SeqCst);
                        continue;
                    }
                    let (secret, settings, handler, served) = (
                        secret.clone(),
                        settings.clone(),
                        Arc::clone(&handler),
                        Arc::clone(&served),
                    );
                    let spawned = thread::Builder::new()
                        .name("coqui-acp-claude-hook".into())
                        .spawn(move || {
                            let _ = serve(stream, accepted, &secret, &settings, &handler);
                            served.fetch_sub(1, Ordering::SeqCst);
                        });
                    if spawned.is_err() {
                        // The closure that would have counted it down never ran.
                        return;
                    }
                }
            })?;
        Ok(Self {
            address,
            token,
            stop,
        })
    }

    /// The address the hooks post to.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}/hook", self.address)
    }

    /// The session's secret, which the hooks' header carries.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl Drop for HookReceiver {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // The accept loop is blocked: one connection wakes it to see the flag.
        let _ = TcpStream::connect_timeout(&self.address, Duration::from_millis(500));
    }
}

/// Answers one request; the handler is told only of one with the right secret and a body that is a JSON object.
fn serve(
    stream: TcpStream,
    accepted: Instant,
    token: &str,
    settings: &HookSettings,
    handler: &Handler,
) -> io::Result<()> {
    let mut stream = Timed {
        stream,
        accepted,
        pause: settings.read_timeout,
        whole: settings.request_timeout,
    };
    let request = read_request(&mut stream, settings.max_body);
    let unread = request.is_err();
    let status = match request {
        Err(status) => status,
        Ok((request, body)) => {
            if request.method != "POST" || request.path != "/hook" {
                "404 Not Found"
            } else if !same_secret(request.token.as_deref().unwrap_or_default(), token) {
                "401 Unauthorized"
            } else if let Some(value) = serde_json::from_slice::<Value>(&body)
                .ok()
                .filter(Value::is_object)
            {
                handler(HookEvent::from_json(&value));
                "200 OK"
            } else {
                "400 Bad Request"
            }
        }
    };
    let body = "{}";
    let answer = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    // The answer fits the socket's own buffer, so a client that reads nothing does not hold this up.
    stream
        .stream
        .set_write_timeout(Some(settings.read_timeout))?;
    stream.stream.write_all(answer.as_bytes())?;
    if unread {
        // Close the response first. Unread request bytes can otherwise reset the connection and erase the refusal.
        stream.stream.shutdown(Shutdown::Write)?;
        // Reuse the request's deadline and discard at most 64 KiB, regardless of the declared body size.
        let _ = io::copy(&mut stream.take(64 * 1024), &mut io::sink());
    }
    Ok(())
}

/// A connection whose reads end when it has been silent for `pause`, or when `whole` has passed since it was accepted.
struct Timed {
    stream: TcpStream,
    accepted: Instant,
    pause: Duration,
    whole: Duration,
}

impl Read for Timed {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self
            .whole
            .checked_sub(self.accepted.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or(io::ErrorKind::TimedOut)?;
        self.stream.set_read_timeout(Some(left.min(self.pause)))?;
        self.stream.read(buffer)
    }
}

struct Request {
    method: String,
    path: String,
    token: Option<String>,
}

/// Reads the request line, the headers and a body of `content-length` bytes, no more than `max_body`.
fn read_request(
    stream: &mut impl Read,
    max_body: usize,
) -> Result<(Request, Vec<u8>), &'static str> {
    const MAX_HEAD: usize = 16 * 1024;
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break at;
        }
        if buffer.len() > MAX_HEAD {
            return Err("431 Request Header Fields Too Large");
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err("400 Bad Request"),
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
        }
    };
    let head = core::str::from_utf8(&buffer[..head_end]).map_err(|_| "400 Bad Request")?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (
        first.next().unwrap_or_default().to_string(),
        first.next().unwrap_or_default().to_string(),
    );
    let mut length = None;
    let mut token = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        if name == "content-length" {
            length = value.parse::<usize>().ok();
        } else if name == TOKEN_HEADER {
            token = Some(value.to_string());
        }
    }
    let length = length.ok_or("411 Length Required")?;
    if length > max_body {
        return Err("413 Payload Too Large");
    }
    let mut body = buffer[head_end + 4..].to_vec();
    while body.len() < length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err("400 Bad Request"),
            Ok(read) => body.extend_from_slice(&chunk[..read]),
        }
    }
    body.truncate(length);
    Ok((
        Request {
            method,
            path,
            token,
        },
        body,
    ))
}

/// Whether two secrets are the same, taking as long for a near miss as for a far one.
fn same_secret(given: &str, expected: &str) -> bool {
    let (given, expected) = (given.as_bytes(), expected.as_bytes());
    let mut difference = given.len() ^ expected.len();
    for (at, byte) in expected.iter().enumerate() {
        difference |= usize::from(byte ^ given.get(at).copied().unwrap_or(0));
    }
    difference == 0
}

/// A session's plugin on disk, removed with it.
#[derive(Debug)]
pub struct PluginDir(PathBuf);

impl PluginDir {
    /// Writes the plugin in a new directory of the system's temporary directory, its hooks posting to `url` with the secret from
    /// [`TOKEN_VARIABLE`]. The directory is readable by this user alone on Unix.
    ///
    /// # Errors
    ///
    /// The files could not be written.
    pub fn write(url: &str, content: &PluginContent) -> io::Result<Self> {
        let path =
            std::env::temp_dir().join(format!("coqui-acp-claude-{}-plugin", uuid::Uuid::new_v4()));
        let dir = Self(path);
        create_private_dir(&dir.0)?;
        let manifest = dir.0.join(".claude-plugin");
        create_private_dir(&manifest)?;
        std::fs::write(manifest.join("plugin.json"), plugin_manifest().to_string())?;
        let hooks = dir.0.join("hooks");
        create_private_dir(&hooks)?;
        std::fs::write(
            hooks.join("hooks.json"),
            hooks_config(url, content).to_string(),
        )?;
        if content.delegate_skill {
            let skill = dir.0.join("skills").join("delegate");
            std::fs::create_dir_all(&skill)?;
            std::fs::write(skill.join("SKILL.md"), DELEGATE_SKILL)?;
        }
        if !content.roles.is_empty() {
            let agents = dir.0.join("agents");
            create_private_dir(&agents)?;
            for role in &content.roles {
                if RoleAgent::valid_name(&role.name) {
                    std::fs::write(agents.join(format!("{}.md", role.name)), role.file())?;
                }
            }
        }
        if let Some(text) = &content.compact_instructions {
            std::fs::write(dir.0.join(COMPACT_FILE), text)?;
        }
        Ok(dir)
    }

    /// The directory `--plugin-dir` names.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for PluginDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// `.claude-plugin/plugin.json`. The name cannot start with `claude-`, which `claude plugin validate` refuses.
#[must_use]
pub fn plugin_manifest() -> Value {
    json!({
        "name": "coqui-acp",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Reports Claude Code's own events to the coqui-acp adapter that started it. It never answers a hook.",
    })
}

/// The file a compaction's instructions are in, beside the manifest's directory.
const COMPACT_FILE: &str = "compact-instructions.txt";

/// `hooks/hooks.json`: an http hook per event the plugin listens to (`StopFailure`, `SubagentStart`, `SubagentStop`, `PreCompact`, `PostCompact`, `PostModelSwitch`, `Notification`) to `url`, sending the secret from [`TOKEN_VARIABLE`]; with compaction
/// instructions, also a command hook on `PreCompact` that prints them (an http hook's reply cannot carry them: Claude Code
/// appends a command's plain standard output to the compaction's instructions).
#[must_use]
pub fn hooks_config(url: &str, content: &PluginContent) -> Value {
    let mut hooks = serde_json::Map::new();
    for event in EVENTS {
        hooks.insert(
            (*event).to_string(),
            json!([{"hooks": [{
                "type": "http",
                "url": url,
                "timeout": 10,
                "headers": {"X-Coqui-Token": format!("${TOKEN_VARIABLE}")},
                "allowedEnvVars": [TOKEN_VARIABLE],
            }]}]),
        );
    }
    if content.compact_instructions.is_some()
        && let Some(groups) = hooks.get_mut("PreCompact").and_then(Value::as_array_mut)
    {
        groups.push(json!({"hooks": [{
            "type": "command",
            "command": format!("cat \"${{CLAUDE_PLUGIN_ROOT}}/{COMPACT_FILE}\""),
            "timeout": 10,
        }]}));
    }
    json!({ "hooks": hooks })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn post(receiver: &HookReceiver, token: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(receiver.address).unwrap();
        write!(
            stream,
            "POST /hook HTTP/1.1\r\nhost: x\r\nX-Coqui-Token: {token}\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    #[test]
    fn a_post_with_the_secret_is_told_and_answered_with_an_empty_object() {
        let (sender, events) = mpsc::channel();
        let sender = Mutex::new(sender);
        let receiver = HookReceiver::start(&HookSettings::new(), move |event| {
            sender.lock().unwrap().send(event).unwrap();
        })
        .unwrap();
        let answer = post(
            &receiver,
            receiver.token(),
            r#"{"hook_event_name":"StopFailure","error":"rate_limit","last_assistant_message":"API Error: 429","effort":{"level":"medium"}}"#,
        );
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(answer.ends_with("{}"), "{answer}");
        let HookEvent::StopFailure(failure) = events.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("a StopFailure");
        };
        assert_eq!(failure.error, StopError::RateLimit);
        assert_eq!(failure.message.as_deref(), Some("API Error: 429"));
        assert_eq!(failure.effort.as_deref(), Some("medium"));
    }

    #[test]
    fn a_post_without_the_secret_or_not_json_is_refused_and_never_told() {
        let (sender, events) = mpsc::channel();
        let sender = Mutex::new(sender);
        let receiver = HookReceiver::start(&HookSettings::new(), move |event| {
            sender.lock().unwrap().send(event).unwrap();
        })
        .unwrap();
        let body = r#"{"hook_event_name":"StopFailure","error":"rate_limit"}"#;
        assert!(post(&receiver, "wrong", body).starts_with("HTTP/1.1 401"));
        assert!(post(&receiver, "", body).starts_with("HTTP/1.1 401"));
        assert!(post(&receiver, receiver.token(), "[1]").starts_with("HTTP/1.1 400"));
        assert!(post(&receiver, receiver.token(), "nope").starts_with("HTTP/1.1 400"));
        assert!(events.recv_timeout(Duration::from_millis(200)).is_err());
    }

    #[test]
    fn a_body_past_the_limit_is_refused() {
        let mut settings = HookSettings::new();
        settings.max_body = 64;
        let receiver = HookReceiver::start(&settings, |_| panic!("told")).unwrap();
        let big = format!(r#"{{"hook_event_name":"X","pad":"{}"}}"#, "a".repeat(8192));
        assert!(post(&receiver, receiver.token(), &big).starts_with("HTTP/1.1 413"));
    }

    /// Posts a small event; whether it was answered.
    fn answered(receiver: &HookReceiver) -> bool {
        let Ok(mut stream) = TcpStream::connect(receiver.address) else {
            return false;
        };
        let body = r#"{"hook_event_name":"Other"}"#;
        let request = format!(
            "POST /hook HTTP/1.1\r\nX-Coqui-Token: {}\r\ncontent-length: {}\r\n\r\n{body}",
            receiver.token(),
            body.len()
        );
        let mut answer = String::new();
        stream.write_all(request.as_bytes()).is_ok()
            && stream.read_to_string(&mut answer).is_ok()
            && answer.starts_with("HTTP/1.1 200 OK")
    }

    #[test]
    fn slow_senders_hold_their_places_no_longer_than_the_requests_deadline() {
        let mut settings = HookSettings::new();
        settings.max_connections = 4;
        settings.request_timeout = Duration::from_secs(2);
        let receiver = HookReceiver::start(&settings, |_| {}).unwrap();
        let over = Arc::new(AtomicBool::new(false));
        let began = Instant::now();
        let slow: Vec<_> = (0..settings.max_connections)
            .map(|at| {
                let mut stream = TcpStream::connect(receiver.address).unwrap();
                // Half of them are slow in their headers, half in their body.
                let start = if at % 2 == 0 {
                    "POST /hook HTTP/1.1\r\nx-slow: "
                } else {
                    "POST /hook HTTP/1.1\r\ncontent-length: 100000\r\n\r\n"
                };
                stream.write_all(start.as_bytes()).unwrap();
                let over = Arc::clone(&over);
                thread::spawn(move || {
                    while !over.load(Ordering::SeqCst) && stream.write_all(b"a").is_ok() {
                        thread::sleep(Duration::from_millis(50));
                    }
                })
            })
            .collect();
        assert!(!answered(&receiver), "every place is held");
        while !answered(&receiver) {
            assert!(
                began.elapsed() < Duration::from_secs(8),
                "the places are never free again"
            );
            thread::sleep(Duration::from_millis(50));
        }
        assert!(began.elapsed() >= settings.request_timeout);
        over.store(true, Ordering::SeqCst);
        for each in slow {
            each.join().unwrap();
        }
    }

    #[test]
    fn a_request_deadline_of_any_length_is_taken() {
        let mut settings = HookSettings::new();
        settings.request_timeout = Duration::MAX;
        let receiver = HookReceiver::start(&settings, |_| {}).unwrap();
        assert!(answered(&receiver));
        settings.request_timeout = Duration::ZERO;
        let receiver = HookReceiver::start(&settings, |_| panic!("told")).unwrap();
        assert!(!answered(&receiver));
    }

    #[test]
    fn the_error_names_map_to_the_limits_they_state() {
        let failure = |name: &str, details: Option<&str>| StopFailure {
            error: StopError::from_name(name),
            details: details.map(str::to_string),
            message: None,
            effort: None,
        };
        assert_eq!(
            failure("rate_limit", None).limit(),
            Some((LimitKind::RateLimit, true))
        );
        assert_eq!(
            failure("billing_error", None).limit(),
            Some((LimitKind::Credit, true))
        );
        for name in [
            "authentication_failed",
            "oauth_org_not_allowed",
            "account_on_hold",
            "cloud_credential_error",
        ] {
            assert_eq!(
                failure(name, None).limit(),
                Some((LimitKind::Unclassified, true)),
                "{name}"
            );
        }
        let mut said = failure("invalid_request", Some("400 prompt is too long"));
        said.message = Some("The log says: prompt is too long".into());
        for none in [
            said,
            failure("invalid_request", Some("400 bad field")),
            failure("server_error", None),
            failure("max_output_tokens", None),
            failure("model_not_found", None),
            failure("something_new", None),
        ] {
            assert_eq!(none.limit(), None, "{none:?}");
        }
        assert_eq!(
            StopError::from_name("something_new").name(),
            "something_new"
        );
    }

    fn end_of(events: &[Event]) -> &TurnEnd {
        events
            .iter()
            .find_map(|event| match event {
                Event::TurnEnd(end) => Some(end),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn a_failed_turn_with_a_stated_limit_ends_limited_and_records_the_error() {
        let failure = StopFailure {
            error: StopError::BillingError,
            details: Some("402".into()),
            message: Some("Credit balance is too low".into()),
            effort: None,
        };
        let mut events = vec![Event::TurnEnd(TurnEnd::Failed("old words".into()))];
        refine(&mut events, &failure);
        let TurnEnd::Limited(hit) = end_of(&events) else {
            panic!("limited: {events:?}");
        };
        assert_eq!(hit.kind, Some(LimitKind::Credit));
        assert_eq!(hit.continuable, Some(true));
        assert_eq!(hit.text.as_deref(), Some("Credit balance is too low"));
        let Event::TurnMeta(meta) = &events[0] else {
            panic!("the meta comes before the end");
        };
        assert_eq!(meta[META_STOP_ERROR]["error"], "billing_error");
        assert_eq!(meta[META_STOP_ERROR]["details"], "402");
    }

    #[test]
    fn a_plan_window_the_stream_named_keeps_its_kind_under_a_rate_limit_failure() {
        let mut hit = LimitHit::new(0)
            .kind(LimitKind::UsageQuota)
            .continuable(true);
        hit.bucket = Some("five_hour".into());
        let mut events = vec![Event::TurnEnd(TurnEnd::Limited(hit))];
        let failure = StopFailure {
            error: StopError::RateLimit,
            details: None,
            message: None,
            effort: None,
        };
        refine(&mut events, &failure);
        let TurnEnd::Limited(hit) = end_of(&events) else {
            panic!("limited");
        };
        assert_eq!(hit.kind, Some(LimitKind::UsageQuota));
        assert_eq!(hit.bucket.as_deref(), Some("five_hour"));
    }

    #[test]
    fn a_failure_that_states_no_limit_leaves_the_turn_failed_but_records_it() {
        let failure = StopFailure {
            error: StopError::ServerError,
            details: None,
            message: None,
            effort: None,
        };
        let mut events = vec![Event::TurnEnd(TurnEnd::Failed("500".into()))];
        refine(&mut events, &failure);
        assert!(matches!(end_of(&events), TurnEnd::Failed(_)));
        assert!(matches!(events[0], Event::TurnMeta(_)));
    }

    #[test]
    fn the_state_waits_for_a_failure_and_a_new_turn_forgets_the_old() {
        let state = Arc::new(HookState::default());
        assert!(state.failure(Duration::from_millis(20)).is_none());
        let later = Arc::clone(&state);
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            let _ = later.take(HookEvent::StopFailure(StopFailure {
                error: StopError::RateLimit,
                details: None,
                message: None,
                effort: None,
            }));
        });
        let failure = state.failure(Duration::from_secs(5)).expect("it arrives");
        assert_eq!(failure.error, StopError::RateLimit);
        sender.join().unwrap();
        let _ = state.take(HookEvent::StopFailure(failure));
        state.begin_turn();
        assert!(state.failure(Duration::ZERO).is_none());
    }

    #[test]
    fn subagents_and_compactions_accumulate_into_turn_meta() {
        let state = HookState::default();
        let _ = state.take(HookEvent::SubagentStop {
            agent_id: "a1".into(),
            agent_type: "general-purpose".into(),
            message: Some("hi".into()),
        });
        let Some(Event::TurnMeta(meta)) = state.take(HookEvent::SubagentStop {
            agent_id: "a2".into(),
            agent_type: "x".into(),
            message: None,
        }) else {
            panic!("meta");
        };
        assert_eq!(meta[META_SUBAGENTS].as_array().unwrap().len(), 2);
        let Some(Event::TurnMeta(meta)) = state.take(HookEvent::PostCompact {
            trigger: "auto".into(),
        }) else {
            panic!("meta");
        };
        assert_eq!(meta[META_COMPACTIONS][0]["trigger"], "auto");
        assert!(
            state
                .take(HookEvent::Notification {
                    kind: "idle".into()
                })
                .is_none()
        );
        let Some(Event::TurnMeta(meta)) = state.take(HookEvent::Notification {
            kind: "quota_auto_resume_fired".into(),
        }) else {
            panic!("meta");
        };
        assert_eq!(meta[META_QUOTA_AUTO_RESUME], "quota_auto_resume_fired");
    }

    #[test]
    fn the_plugin_carries_the_skill_the_roles_and_the_compaction_text_it_is_given() {
        let mut role = RoleAgent::new("planner", "Plans\nthe work", "Plan first.");
        role.model = Some("haiku".into());
        let content = PluginContent {
            delegate_skill: true,
            roles: vec![role, RoleAgent::new("../escape", "x", "y")],
            compact_instructions: Some("Keep the role and the task.".into()),
        };
        let dir = PluginDir::write("http://127.0.0.1:1/hook", &content).unwrap();
        let read = |path: &str| std::fs::read_to_string(dir.path().join(path)).unwrap();
        assert!(read("skills/delegate/SKILL.md").contains("name: delegate"));
        let agent = read("agents/planner.md");
        assert!(agent.starts_with(
            "---\nname: \"planner\"\ndescription: \"Plans the work\"\nmodel: \"haiku\"\n---\n"
        ));
        assert!(agent.ends_with("Plan first.\n"));
        assert!(
            !dir.path()
                .join("agents")
                .join("..")
                .join("escape.md")
                .exists()
                && std::fs::read_dir(dir.path().join("agents"))
                    .unwrap()
                    .count()
                    == 1,
            "a name that is not a name is left out"
        );
        assert_eq!(read(COMPACT_FILE), "Keep the role and the task.");
        let config = hooks_config("http://127.0.0.1:1/hook", &content);
        let groups = config["hooks"]["PreCompact"].as_array().unwrap();
        assert_eq!(groups.len(), 2, "the report and the instructions");
        assert_eq!(groups[1]["hooks"][0]["type"], "command");
        assert!(
            groups[1]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .contains("${CLAUDE_PLUGIN_ROOT}/compact-instructions.txt")
        );
        let bare = PluginDir::write("http://127.0.0.1:1/hook", &PluginContent::default()).unwrap();
        assert!(!bare.path().join("skills").exists() && !bare.path().join("agents").exists());
    }

    #[test]
    fn the_plugin_names_every_event_and_never_holds_the_secret() {
        let config = hooks_config("http://127.0.0.1:1/hook", &PluginContent::default());
        for event in EVENTS {
            let hook = &config["hooks"][*event][0]["hooks"][0];
            assert_eq!(hook["type"], "http", "{event}");
            assert_eq!(hook["url"], "http://127.0.0.1:1/hook");
            assert_eq!(hook["headers"]["X-Coqui-Token"], "$COQUI_ACP_HOOK_TOKEN");
            assert_eq!(hook["allowedEnvVars"][0], TOKEN_VARIABLE);
        }
        assert!(config["hooks"].get("SessionStart").is_none());
        let name = plugin_manifest()["name"].as_str().unwrap().to_string();
        assert!(!name.starts_with("claude-"));
        let dir = PluginDir::write("http://127.0.0.1:1/hook", &PluginContent::default()).unwrap();
        let path = dir.path().to_path_buf();
        assert!(path.join(".claude-plugin").join("plugin.json").is_file());
        assert!(path.join("hooks").join("hooks.json").is_file());
        drop(dir);
        assert!(!path.exists(), "removed with the session");
    }
}
