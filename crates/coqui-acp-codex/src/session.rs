//! A running Codex app server: its process, its JSON-RPC stream, and one thread on it.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use core::time::Duration;
use std::io;
use std::path::Path;
use std::sync::mpsc;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;

use crate::mode::Shown;
use coqui_acp_api::usage::Bucket;
use coqui_acp_harness::event::{Command, Content, Event, Outcome, Severity, context_block};
use coqui_acp_harness::lines::{self, Tail};
use coqui_acp_harness::mode::Mode;
use coqui_acp_harness::stream::Waiting;
use coqui_acp_harness::{
    LineHook, Process, Spawn, Step, Stream, WarmPolicy, exit_text, line_writer, version,
};
use serde_json::{Map, Value, json};

use crate::environment::CodexEnvironment;
use crate::launch::{CodexLaunch, ThreadStart};
use crate::parse::{Parser, ParserLimits, Writer, id_text};
use crate::{Error, TESTED_VERSIONS};

/// The bounds and waits of a session. Every one is a setting with a default, and any value is taken.
#[derive(Clone)]
#[non_exhaustive]
pub struct CodexSettings {
    /// The longest line of the app server's output read; past it the session ends. Default 64 MiB.
    pub max_line: u64,
    /// How many of the last lines that were not protocol a failure quotes. Default 8.
    pub tail_lines: usize,
    /// The bytes of each of those lines. Default 512.
    pub tail_line_bytes: usize,
    /// How long the app server may take to answer `initialize`. Default 20 s.
    pub initialize_timeout: Duration,
    /// How long it may take to answer any other request: `thread/start`, `thread/resume`, `turn/start`,
    /// `model/list`. Default 30 s.
    pub request_timeout: Duration,
    /// How long the end of the output waits for the exit status. Default 1 s.
    pub exit_wait: Duration,
    /// The items kept for their deltas and results. Default 4096.
    pub max_tools: usize,
    /// The pages of `model/list` asked for. Default 10.
    pub max_model_pages: usize,
    /// The earlier turns a load replays, the latest kept. Default 1000.
    pub max_history_turns: usize,
    /// What the parser keeps and cuts.
    pub parser: ParserLimits,
    /// Whether to ask for the models when starting. Off, or when Codex does not answer, they are unknown. Default on.
    pub list_models: bool,
    /// Whether a thread opened again with a host-given environment is accepted although Codex has not yet said it is in
    /// that environment (`thread/resume` cannot name one). Default off: such a thread is refused when the session starts.
    /// On, each turn names the environment and the first one is held back (the crate's header says how); Codex's
    /// known-safe reads (`ls`, `cat`) may run where Codex is, for a few milliseconds of that first turn, before the
    /// environment is confirmed.
    pub resume_unconfirmed_environment: bool,
    /// How often Codex is asked whether it has exited while its output stays open. Default 100 ms.
    pub exit_poll: Duration,
    /// How long a close waits for it to have ended, as the caller may remove its directory next. Default 2 s.
    pub close_wait: Duration,
    /// The lines waiting to be written to it; past it a write fails, rather than wait for a process that has stopped
    /// reading. Default 1024.
    pub max_queued_writes: usize,
    /// The bytes of a session's title, from its first prompt. Default 80.
    pub title_bytes: usize,
    /// How long `codex --version` may take; 0 does not ask. Default 10 s.
    pub version_wait: Duration,
    /// How much of its answer is read. Default 4096.
    pub version_bytes: u64,
    /// The host's check of each line Codex writes, before anything reads it; `false` ends Codex.
    pub on_line: Option<LineHook>,
    /// When set, `config/read` is asked for before the thread opens and its answer given to this; a refusal ends
    /// Codex and the start fails.
    pub check_config: Option<AnswerCheck>,
    /// When set, the answer that opened the thread is given to this; a refusal ends Codex and the start fails.
    pub check_thread: Option<AnswerCheck>,
    /// How many app servers to keep started and initialised ahead of `session/new`, and for how long. Default none. One
    /// taken from those keeps the settings and the spawner of the agent that started it.
    pub warm: WarmPolicy,
}

/// A host's check of one of Codex's answers: its refusal says why.
pub type AnswerCheck = Arc<dyn Fn(&Value) -> Result<(), String> + Send + Sync>;

impl fmt::Debug for CodexSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodexSettings")
            .field("max_line", &self.max_line)
            .field("tail_lines", &self.tail_lines)
            .field("tail_line_bytes", &self.tail_line_bytes)
            .field("initialize_timeout", &self.initialize_timeout)
            .field("request_timeout", &self.request_timeout)
            .field("exit_wait", &self.exit_wait)
            .field("max_tools", &self.max_tools)
            .field("max_model_pages", &self.max_model_pages)
            .field("max_history_turns", &self.max_history_turns)
            .field("parser", &self.parser)
            .field("list_models", &self.list_models)
            .field(
                "resume_unconfirmed_environment",
                &self.resume_unconfirmed_environment,
            )
            .field("exit_poll", &self.exit_poll)
            .field("close_wait", &self.close_wait)
            .field("max_queued_writes", &self.max_queued_writes)
            .field("title_bytes", &self.title_bytes)
            .field("version_wait", &self.version_wait)
            .field("version_bytes", &self.version_bytes)
            .field("on_line", &self.on_line.is_some())
            .field("check_config", &self.check_config.is_some())
            .field("check_thread", &self.check_thread.is_some())
            .field("warm", &self.warm)
            .finish()
    }
}

impl CodexSettings {
    /// The defaults.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_line: 64 * 1024 * 1024,
            tail_lines: 8,
            tail_line_bytes: 512,
            initialize_timeout: Duration::from_secs(20),
            request_timeout: Duration::from_secs(30),
            exit_wait: Duration::from_secs(1),
            max_tools: 4096,
            max_model_pages: 10,
            max_history_turns: 1000,
            parser: ParserLimits::new(),
            list_models: true,
            resume_unconfirmed_environment: false,
            exit_poll: Duration::from_millis(100),
            close_wait: Duration::from_secs(2),
            max_queued_writes: 1024,
            title_bytes: 80,
            version_wait: Duration::from_secs(10),
            version_bytes: 4096,
            on_line: None,
            check_config: None,
            check_thread: None,
            warm: WarmPolicy::new(0, Duration::from_secs(300)),
        }
    }
}

impl Default for CodexSettings {
    fn default() -> Self {
        Self::new()
    }
}

/// What [`CodexSession::read_models`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelRead {
    /// The models Codex listed; `None` when it listed none at all.
    pub models: Option<Vec<Model>>,
    /// The entries its list held, the hidden ones left out: more than `models` when some had no id.
    pub rows: usize,
    /// Whether Codex said nobody is signed in and it needs a login (`account` null with `requiresOpenaiAuth`).
    pub signed_out: bool,
}

/// A model Codex offers, from `model/list`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Model {
    /// The id a turn names.
    pub id: String,
    /// Its name for people.
    pub name: String,
    /// What it is.
    pub description: Option<String>,
    /// The reasoning efforts it takes.
    pub efforts: Vec<String>,
    /// Its own effort when none is named.
    pub default_effort: Option<String>,
    /// Whether Codex uses it when none is named.
    pub is_default: bool,
}

/// The entries of a `model/list` result that Codex does not hide.
fn shown(result: &Value) -> impl Iterator<Item = &Value> {
    result
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|model| model.get("hidden") != Some(&Value::Bool(true)))
}

/// The models of a `model/list` result, those Codex hides left out; `None` when it lists none at all, as distinct from an
/// empty list.
#[must_use]
pub fn models_of(result: &Value) -> Option<Vec<Model>> {
    result.get("data")?.as_array()?;
    Some(
        shown(result)
            .filter_map(|model| {
                let id = model
                    .get("model")
                    .and_then(Value::as_str)
                    .or_else(|| model.get("id").and_then(Value::as_str))?;
                Some(Model {
                    id: id.to_string(),
                    name: model
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_string(),
                    description: model
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    efforts: model
                        .get("supportedReasoningEfforts")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|effort| {
                            effort
                                .get("reasoningEffort")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .collect(),
                    default_effort: model
                        .get("defaultReasoningEffort")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    is_default: model.get("isDefault").and_then(Value::as_bool) == Some(true),
                })
            })
            .collect(),
    )
}

/// Codex's version in its `initialize` answer's `userAgent` (`<client>/<version> (…)`).
#[must_use]
pub fn version_of(answer: &Value) -> Option<String> {
    let agent = answer.get("userAgent")?.as_str()?;
    let (_, rest) = agent.split_once('/')?;
    Some(rest.split_whitespace().next()?.to_string())
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a thread opened again knows of the environment its launch gave it: `thread/resume` takes none, so each turn names it.
enum TurnEnvironments {
    /// The launch gave none, or the thread was not opened again.
    None,
    /// `thread/resume`'s answer already named it first.
    Confirmed(CodexEnvironment),
    /// Named on each turn, and not yet read back from Codex.
    Unconfirmed(CodexEnvironment),
    /// Codex did not take it: the reason, given again to every prompt.
    Refused(String),
}

/// The permission requests of a thread's first turn, held while its environment is not yet confirmed: Codex asks before a
/// command or a file change is made, and nothing is put to the host (or answered) until the environment is known.
#[derive(Default)]
struct Hold {
    holding: bool,
    held: Vec<Event>,
}

/// A running Codex app server with one thread open at a time. Its events go to the sink given to
/// [`CodexSession::start`], from a thread of its own; every method may be called from any thread.
pub struct CodexSession {
    thread: Mutex<String>,
    /// `thread/start`'s parameters as the launch gave them, for [`CodexSession::new_thread`].
    new_thread_params: Value,
    writer: Writer,
    process: Arc<dyn Process>,
    parser: Arc<Mutex<Parser>>,
    waiting: Waiting,
    ended: Arc<OnceLock<String>>,
    requests: AtomicU64,
    settings: CodexSettings,
    closed: Arc<AtomicBool>,
    version: Option<String>,
    models: Option<Vec<Model>>,
    /// As [`ModelRead::rows`].
    model_rows: usize,
    choice: Mutex<(Option<String>, Option<String>)>,
    /// The mode in use and whether a client chose it: until one has, a turn names none of a mode's settings, and the
    /// thread's own configuration holds.
    mode: Mutex<(Option<Shown>, bool)>,
    /// The effort the thread answered with, and the developer instructions it was given: a collaboration mode takes the
    /// place of both, so each turn in a mode names them again.
    thread_effort: Option<String>,
    instructions: Option<String>,
    /// Whether the person has been told that a Plan turn's instructions are the session's own.
    plan_told: AtomicBool,
    /// The model the thread answered with, which a collaboration mode has to name.
    thread_model: Option<String>,
    /// The thread's `sandbox_workspace_write` table.
    workspace_write: Map<String, Value>,
    titled: AtomicBool,
    turn_environments: Mutex<TurnEnvironments>,
    hold: Arc<Mutex<Hold>>,
    /// The approval policy and reviewer the thread opened with, which a turn that named its own for the first turn restores.
    thread_policy: Option<(Value, Value)>,
    policy_restored: AtomicBool,
    /// The skills Codex listed, as (name, path): a prompt that opens with /name of one is sent as that skill.
    skills: Mutex<Vec<(String, String)>>,
    sink: Arc<dyn Fn(Event) -> bool + Send + Sync>,
    /// Whether `initialize` and the model list are done: a session taken from the warm ones starts after them.
    prepared: bool,
}

impl fmt::Debug for CodexSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodexSession")
            .field("thread", &self.thread())
            .finish_non_exhaustive()
    }
}

impl CodexSession {
    /// Starts `codex app-server` as `launch` says, through `spawn`; initializes it; lists its models; sets the skill
    /// roots of `launch`'s directories; and starts or resumes its thread, checking that a resumed thread is the one
    /// asked for. For [`ThreadStart::Load`] the thread's earlier turns go to `sink` as history first. A version Codex
    /// was not tested with is an [`Event::Notice`], never a refusal. Events reach `sink` until it answers `false`;
    /// the output's end is one [`Event::Exited`].
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a `--config` key that cannot be written; [`Error::Spawn`] when it could not start; [`Error::Timeout`] or [`Error::Harness`] when a request failed, and
    /// the app server has been ended.
    pub fn start(
        launch: &CodexLaunch,
        spawn: &dyn Spawn,
        settings: CodexSettings,
        sink: impl Fn(Event) -> bool + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let mut session = Self::connect(launch, spawn, settings, sink)?;
        if let Err(error) = session.open(launch) {
            session.close();
            return Err(error);
        }
        Ok(session)
    }

    /// Reads the account's allowances with no thread and no turn: starts `codex app-server` as `launch` says,
    /// initializes it, asks `account/rateLimits/read`, and ends it. This is what a poll with no session open costs.
    ///
    /// # Errors
    ///
    /// As [`CodexSession::start`], and as [`CodexSession::read_usage`].
    pub fn read_account_usage(
        launch: &CodexLaunch,
        spawn: &dyn Spawn,
        settings: CodexSettings,
    ) -> Result<Vec<Bucket>, Error> {
        let mut session = Self::connect(launch, spawn, settings, |_| true)?;
        let read = session
            .handshake(launch)
            .and_then(|()| session.read_usage());
        session.close();
        read
    }

    /// Asks for the signed-in account with no thread and no turn, and for its login to be refreshed ahead of its end
    /// (`account/read` with `refreshToken`): starts `codex app-server` as `launch` says, initializes it, asks, and ends
    /// it. The answer is Codex's own (`account` is null when nobody is signed in).
    ///
    /// # Errors
    ///
    /// As [`CodexSession::start`] up to the handshake; [`Error::Harness`] when Codex refused, [`Error::Timeout`] when it
    /// did not answer.
    pub fn refresh_account(
        launch: &CodexLaunch,
        spawn: &dyn Spawn,
        settings: CodexSettings,
    ) -> Result<Value, Error> {
        let mut session = Self::connect(launch, spawn, settings, |_| true)?;
        let limit = session.settings.request_timeout;
        let read = session
            .handshake(launch)
            .and_then(|()| session.request("account/read", json!({"refreshToken": true}), limit));
        session.close();
        read
    }

    /// Lists the models with no thread and no turn: starts `codex app-server` as `launch` says, initializes it, asks
    /// `model/list` page by page and whether anyone is signed in, and ends it.
    ///
    /// # Errors
    ///
    /// As [`CodexSession::start`] up to the handshake. A failed `model/list` or `account/read` is no error: nothing is
    /// listed, or nobody is said to be signed out.
    pub fn read_models(
        launch: &CodexLaunch,
        spawn: &dyn Spawn,
        settings: CodexSettings,
    ) -> Result<ModelRead, Error> {
        let mut session = Self::connect(launch, spawn, settings, |_| true)?;
        let handshake = session.handshake(launch);
        let mut signed_out = false;
        if handshake.is_ok() {
            session.list_models();
            let limit = session.settings.request_timeout;
            signed_out = session
                .request("account/read", json!({"refreshToken": false}), limit)
                .is_ok_and(|answer| {
                    answer.get("account").is_none_or(Value::is_null)
                        && answer.get("requiresOpenaiAuth") == Some(&Value::Bool(true))
                });
        }
        let models = session.models.clone();
        let rows = session.model_rows;
        session.close();
        handshake.map(|()| ModelRead {
            models,
            rows,
            signed_out,
        })
    }

    /// Starts the process and its readers, with no request made yet.
    fn connect(
        launch: &CodexLaunch,
        spawn: &dyn Spawn,
        settings: CodexSettings,
        sink: impl Fn(Event) -> bool + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        if let Some((key, _)) = launch
            .config_overrides
            .iter()
            .find(|(key, _)| !crate::valid_config_key(key))
        {
            return Err(Error::Refused(format!(
                "{key:?} cannot be written as a --config key"
            )));
        }
        let sink: Arc<dyn Fn(Event) -> bool + Send + Sync> = Arc::new(sink);
        let spawned = spawn.spawn(&launch.launch()).map_err(Error::Spawn)?;
        let process: Arc<dyn Process> = Arc::from(spawned.process);
        // Past here the app server runs: a failure ends it, since no session exists yet to do so on drop.
        let ended_with = |error: io::Error| {
            let _ = process.kill();
            Error::Spawn(error)
        };
        let writer: Writer = line_writer(
            spawned.stdin,
            settings.max_queued_writes,
            "coqui-acp-codex-stdin",
        )
        .map_err(ended_with)?;
        let parser = Arc::new(Mutex::new(Parser::with_limits(
            Arc::clone(&writer),
            settings.max_tools,
            settings.parser,
        )));
        let tail = Arc::new(Mutex::new(Tail::new(
            settings.tail_lines,
            settings.tail_line_bytes,
        )));
        let closed = Arc::new(AtomicBool::new(false));
        if let Some(stderr) = spawned.stderr {
            let tail = Arc::clone(&tail);
            let max_line = settings.max_line;
            thread::Builder::new()
                .name("coqui-acp-codex-stderr".into())
                .spawn(move || lines::read_diagnostics(stderr, max_line, &tail))
                .map_err(ended_with)?;
        }
        let hold = Arc::new(Mutex::new(Hold::default()));
        let mut stream = Stream::new(
            "Codex app-server",
            Arc::clone(&process),
            tail,
            Arc::clone(&closed),
            Arc::clone(&sink),
        );
        stream.max_line = settings.max_line;
        stream.exit_poll = settings.exit_poll;
        stream.exit_wait = settings.exit_wait;
        stream.on_line.clone_from(&settings.on_line);
        let waiting = Arc::clone(&stream.waiting);
        let ended = Arc::clone(&stream.ended);
        {
            let parser = Arc::clone(&parser);
            let ending = Arc::clone(&parser);
            let hold = Arc::clone(&hold);
            stream
                .read(
                    spawned.stdout,
                    "coqui-acp-codex-stdout",
                    move |value| {
                        let mut parser = locked(&parser);
                        let mut events = parser.line(value);
                        let mut gate = locked(&hold);
                        if gate.holding {
                            let (asks, rest): (Vec<Event>, Vec<Event>) = events
                                .into_iter()
                                .partition(|event| matches!(event, Event::Permission(_)));
                            gate.held.extend(asks);
                            events = rest;
                        }
                        drop(gate);
                        Step::new(events, parser.answers())
                    },
                    move || locked(&ending).take_undelivered(),
                )
                .map_err(ended_with)?;
        }
        Ok(Self {
            thread: Mutex::new(String::new()),
            new_thread_params: Value::Null,
            writer,
            process,
            parser,
            waiting,
            ended,
            requests: AtomicU64::new(0),
            settings,
            closed,
            version: None,
            models: None,
            model_rows: 0,
            choice: Mutex::new((launch.model.clone(), launch.effort.clone())),
            mode: Mutex::new((None, false)),
            thread_model: None,
            thread_effort: None,
            instructions: launch.developer_instructions.clone(),
            plan_told: AtomicBool::new(false),
            workspace_write: workspace_write_of(launch),
            titled: AtomicBool::new(false),
            turn_environments: Mutex::new(TurnEnvironments::None),
            hold,
            thread_policy: None,
            policy_restored: AtomicBool::new(true),
            skills: Mutex::new(Vec::new()),
            sink,
            prepared: false,
        })
    }

    /// Starts the app server and does what no thread or directory decides: `initialize` and the model list. The session
    /// for a thread is made from it with [`CodexSession::adopt`]. For [`crate::warm`]'s processes, whose events wait in
    /// `sink` until a session takes the process.
    pub(crate) fn warm_up(
        launch: &CodexLaunch,
        spawn: &dyn Spawn,
        settings: CodexSettings,
        sink: impl Fn(Event) -> bool + Send + Sync + 'static,
    ) -> Result<Self, Error> {
        let mut session = Self::connect(launch, spawn, settings, sink)?;
        if let Err(error) = session.prepare(launch) {
            session.close();
            return Err(error);
        }
        Ok(session)
    }

    /// Makes a session of an app server that [`CodexSession::warm_up`] started, as [`CodexSession::start`] would have: what
    /// `launch` says of the thread, its model, effort, instructions and directories, then the thread itself.
    ///
    /// # Errors
    ///
    /// As [`CodexSession::start`] after the app server was started; it has been ended.
    pub(crate) fn adopt(mut self, launch: &CodexLaunch) -> Result<Self, Error> {
        self.choice = Mutex::new((launch.model.clone(), launch.effort.clone()));
        self.instructions.clone_from(&launch.developer_instructions);
        self.workspace_write = workspace_write_of(launch);
        if let Err(error) = self.open(launch) {
            self.close();
            return Err(error);
        }
        Ok(self)
    }

    /// Whether the app server is still running and the session not closed: a warm one that is not is never handed out.
    pub(crate) fn alive(&self) -> bool {
        !self.closed.load(Ordering::SeqCst)
            && self.ended.get().is_none()
            && self.process.try_wait().is_ok_and(|exit| exit.is_none())
    }

    /// `initialize`, and the models when the settings ask for them.
    fn prepare(&mut self, launch: &CodexLaunch) -> Result<(), Error> {
        self.handshake(launch)?;
        if self.settings.list_models {
            self.list_models();
        }
        self.prepared = true;
        Ok(())
    }

    /// Initializes the app server and tells it so.
    fn handshake(&mut self, launch: &CodexLaunch) -> Result<(), Error> {
        let initialized = self.request(
            "initialize",
            json!({"clientInfo": {"name": launch.client_info.name, "title": launch.client_info.title,
                                  "version": launch.client_info.version},
                   "capabilities": if launch.environment.is_some() { json!({"experimentalApi": true}) } else { json!({}) }}),
            self.settings.initialize_timeout,
        )?;
        self.version = version_of(&initialized);
        self.notify("initialized", json!({}))?;
        if let Some(environment) = &launch.environment {
            self.request(
                "environment/add",
                environment.add_params(),
                self.settings.request_timeout,
            )?;
        }
        let found = self.version.clone().unwrap_or_default();
        if let Some(warning) = version::untested("Codex", &found, TESTED_VERSIONS) {
            (self.sink)(Event::Notice {
                severity: Severity::Warning,
                title: warning,
            });
        }
        Ok(())
    }

    /// The hooks of `launch.hooks` listed by the app server, as `(key, current hash, trusted and enabled)` each.
    fn listed_hooks(&self, launch: &CodexLaunch) -> Result<Vec<(String, String, bool)>, Error> {
        let answer = self.request(
            "hooks/list",
            json!({"cwds": [launch.cwd.to_string_lossy()]}),
            self.settings.request_timeout,
        )?;
        let events: Vec<String> = launch
            .hooks
            .iter()
            .map(|(event, _)| {
                let mut chars = event.chars();
                chars
                    .next()
                    .map(|first| first.to_lowercase().chain(chars).collect())
                    .unwrap_or_default()
            })
            .collect();
        let mut found = Vec::new();
        for entry in answer
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            for hook in entry
                .get("hooks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let named = |name: &str| hook.get(name).and_then(Value::as_str);
                if named("source") != Some("sessionFlags")
                    || !named("eventName").is_some_and(|name| events.iter().any(|e| e == name))
                {
                    continue;
                }
                let (Some(key), Some(hash)) = (named("key"), named("currentHash")) else {
                    continue;
                };
                let trusted = named("trustStatus") == Some("trusted")
                    && hook.get("enabled").and_then(Value::as_bool) != Some(false);
                found.push((key.to_owned(), hash.to_owned(), trusted));
            }
        }
        Ok(found)
    }

    /// Makes Codex run the hooks the launch gave it by flag: each that the app server lists as not trusted gets its line in the
    /// user-level `config.toml` of the home Codex runs with ([`crate::trust`]), and the app server is asked again.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] when the launch's hooks are not all listed, the file cannot be edited, or the app server still does
    /// not trust them: the session would run without the hook it was given.
    fn trust_hooks(&self, launch: &CodexLaunch) -> Result<(), Error> {
        if launch.hooks.is_empty() {
            return Ok(());
        }
        let refused = |why: String| {
            Error::Refused(format!(
                "the hook this session was given is not in force: {why}"
            ))
        };
        if let Some((key, _)) = launch
            .config_overrides
            .iter()
            .find(|(key, _)| key == "hooks" || key.starts_with("hooks."))
        {
            return Err(refused(format!(
                "`{key}` is also set by the host's own configuration"
            )));
        }
        let wanted = launch.hooks.len();
        let listed = self.listed_hooks(launch)?;
        if listed.len() != wanted {
            return Err(refused(format!(
                "Codex lists {} hooks given by flag, not {wanted}",
                listed.len()
            )));
        }
        let untrusted: Vec<&(String, String, bool)> =
            listed.iter().filter(|(_, _, trusted)| !trusted).collect();
        if untrusted.is_empty() {
            return Ok(());
        }
        let home = crate::trust::codex_home(&launch.env, launch.clear_env)
            .ok_or_else(|| refused("Codex's home is not known".to_owned()))?;
        for (key, hash, _) in untrusted {
            crate::trust::set_trusted_hash(&home.join("config.toml"), key, hash)
                .map_err(refused)?;
        }
        if self
            .listed_hooks(launch)?
            .iter()
            .all(|(_, _, trusted)| *trusted)
        {
            Ok(())
        } else {
            Err(refused(
                "Codex still lists it as not trusted after its line was written".to_owned(),
            ))
        }
    }

    fn open(&mut self, launch: &CodexLaunch) -> Result<(), Error> {
        if !self.prepared {
            self.prepare(launch)?;
        }
        self.trust_hooks(launch)?;
        if let Some(check) = self.settings.check_config.clone() {
            let config = self.request(
                "config/read",
                json!({"cwd": launch.cwd.to_string_lossy()}),
                self.settings.request_timeout,
            )?;
            check(&config).map_err(Error::Refused)?;
        }
        let roots = launch.skill_roots();
        if !roots.is_empty() {
            self.request(
                "skills/extraRoots/set",
                json!({"extraRoots": roots}),
                self.settings.request_timeout,
            )?;
        }
        let (method, wanted) = match &launch.thread {
            ThreadStart::New => ("thread/start", None),
            ThreadStart::Resume(id) | ThreadStart::Load(id) => ("thread/resume", Some(id.clone())),
        };
        let opened = self.request(
            method,
            launch.thread_params(),
            self.settings.request_timeout,
        )?;
        let thread = opened
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Harness("Codex named no thread".into()))?;
        let wanted_thread = wanted.is_some();
        if let Some(wanted) = wanted {
            if wanted != thread {
                return Err(Error::Harness(format!(
                    "Codex resumed thread {thread}, not the one requested"
                )));
            }
            if !launch.working_roots.is_empty()
                && !opened
                    .pointer("/thread/cwd")
                    .and_then(Value::as_str)
                    .is_some_and(|cwd| {
                        coqui_acp_harness::acp::directory_admitted(
                            Path::new(cwd),
                            &launch.working_roots,
                            false,
                        )
                        .is_ok()
                    })
            {
                return Err(Error::Refused(
                    "that thread's directory is outside the directories this agent may work in"
                        .into(),
                ));
            }
        }
        let mut turn_environments = TurnEnvironments::None;
        if let (Some(environment), true) = (&launch.environment, wanted_thread) {
            // `thread/resume` takes no environments: when its answer does not name this one, each turn does, and the first
            // turn's thread is read back before the thread is trusted.
            turn_environments = match environment.check_resumed(&opened) {
                Ok(()) => TurnEnvironments::Confirmed(environment.clone()),
                Err(reason) => {
                    if !self.settings.resume_unconfirmed_environment {
                        return Err(Error::Refused(format!(
                            "{reason}; or turn on the setting `resume_unconfirmed_environment`, which lets this thread run \
                             in that environment while its first turn is held back, at the price that Codex's known-safe \
                             reads (`ls`, `cat`) may run where Codex is for a few milliseconds of that turn"
                        )));
                    }
                    environment
                        .check_version(self.version.as_deref())
                        .map_err(Error::Refused)?;
                    TurnEnvironments::Unconfirmed(environment.clone())
                }
            };
        }
        if matches!(turn_environments, TurnEnvironments::Unconfirmed(_)) {
            self.thread_policy = opened
                .get("approvalPolicy")
                .zip(opened.get("approvalsReviewer"))
                .map(|(policy, reviewer)| (policy.clone(), reviewer.clone()));
        }
        self.turn_environments = Mutex::new(turn_environments);
        if let Some(check) = self.settings.check_thread.clone() {
            check(&opened).map_err(Error::Refused)?;
        }
        *locked(&self.thread) = thread.to_string();
        self.new_thread_params = CodexLaunch {
            thread: ThreadStart::New,
            ..launch.clone()
        }
        .thread_params();
        self.thread_model = opened
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_string);
        self.thread_effort = opened
            .get("reasoningEffort")
            .and_then(Value::as_str)
            .map(str::to_string);
        locked(&self.mode).0 = crate::mode::of_thread(&opened);
        locked(&self.parser).set_thread(thread);
        self.list_skills(&launch.cwd);
        if matches!(launch.thread, ThreadStart::Load(_)) {
            let turns = opened
                .pointer("/thread/turns")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let skip = turns.len().saturating_sub(self.settings.max_history_turns);
            let writer: Writer =
                Arc::new(|_| Err(io::Error::other("a replayed turn asks nothing")));
            let mut history =
                Parser::with_limits(writer, self.settings.max_tools, self.settings.parser);
            if skip > 0 {
                (self.sink)(Event::Notice {
                    severity: Severity::Warning,
                    title: format!(
                        "Only the last {} turns of this thread were replayed",
                        self.settings.max_history_turns
                    ),
                });
            }
            for turn in turns.iter().skip(skip) {
                for event in history.history(turn) {
                    (self.sink)(event);
                }
            }
        }
        Ok(())
    }

    /// Reads the account's allowances with `account/rateLimits/read`, which needs no turn, and answers them as buckets.
    /// The answer becomes the account's last full report, which later sparse updates are merged into.
    ///
    /// # Errors
    ///
    /// [`Error::Harness`] when Codex refused (it is not signed in with an account that has allowances), or
    /// [`Error::Timeout`] when it did not answer.
    pub fn read_usage(&self) -> Result<Vec<Bucket>, Error> {
        let number = self.next_request();
        locked(&self.parser).expect_rate_limits_read(&json!(number));
        self.request_numbered(
            number,
            "account/rateLimits/read",
            json!({}),
            self.settings.request_timeout,
        )?;
        // The answer was applied where it was read, so an update read after it is kept.
        Ok(locked(&self.parser).rate_limits())
    }

    /// Asks for the skills of cwd (skills/list) and reports them as commands. Their being unknown stops nothing:
    /// the session simply lists none.
    fn list_skills(&self, cwd: &Path) {
        let Ok(answer) = self.request(
            "skills/list",
            json!({"cwds": [cwd.to_string_lossy()]}),
            self.settings.request_timeout,
        ) else {
            return;
        };
        let skills = skills_of(&answer);
        if skills.is_empty() {
            return;
        }
        let commands = skills
            .iter()
            .map(|(name, description, _)| Command::new(name.as_str(), description.as_str(), None))
            .collect();
        *locked(&self.skills) = skills
            .into_iter()
            .map(|(name, _, path)| (name, path))
            .collect();
        (self.sink)(Event::Commands(commands));
    }

    /// input with a leading /name of a listed skill sent as that skill: Codex takes a skill as an input item, and
    /// reads /name as plain text.
    fn with_skill(&self, mut input: Vec<Value>) -> Vec<Value> {
        let named = input
            .first()
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str)
            .and_then(|text| text.strip_prefix('/'))
            .map(|rest| {
                let (name, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                (name.to_string(), tail.trim().to_string())
            });
        let Some((name, tail)) = named else {
            return input;
        };
        let path = locked(&self.skills)
            .iter()
            .find(|(skill, _)| *skill == name)
            .map(|(_, path)| path.clone());
        let Some(path) = path else {
            return input;
        };
        let said = if tail.is_empty() {
            format!("${name}")
        } else {
            format!("${name} {tail}")
        };
        input[0] = json!({"type": "text", "text": said, "text_elements": []});
        input.insert(1, json!({"type": "skill", "name": name, "path": path}));
        input
    }

    /// Asks for the models. Their being unknown stops nothing: a notice says so.
    fn list_models(&mut self) {
        let mut models = Vec::new();
        let mut rows = 0;
        let mut cursor: Option<String> = None;
        for _ in 0..self.settings.max_model_pages {
            let mut params = json!({});
            if let Some(cursor) = &cursor {
                params["cursor"] = json!(cursor);
            }
            let page = match self.request("model/list", params, self.settings.request_timeout) {
                Ok(page) => page,
                Err(error) => {
                    (self.sink)(Event::Notice {
                        severity: Severity::Warning,
                        title: format!("Codex's models are not known: {error}"),
                    });
                    return;
                }
            };
            let Some(listed) = models_of(&page) else {
                return;
            };
            rows += shown(&page).count();
            models.extend(listed);
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|next| !next.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        self.models = Some(models);
        self.model_rows = rows;
    }

    fn write(&self, message: &Value) -> Result<(), Error> {
        (self.writer)(message)
            .map_err(|error| Error::Harness(format!("Codex could not be written to: {error}")))
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), Error> {
        self.write(&json!({"method": method, "params": params}))
    }

    /// Sends one request of the app server's protocol and waits up to `limit` for its answer.
    ///
    /// # Errors
    ///
    /// [`Error::Harness`] when Codex refused or could not be written to, [`Error::Timeout`] when it did not answer.
    pub fn request(&self, method: &str, params: Value, limit: Duration) -> Result<Value, Error> {
        self.request_numbered(self.next_request(), method, params, limit)
    }

    fn next_request(&self) -> u64 {
        self.requests.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn request_numbered(
        &self,
        number: u64,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, Error> {
        let id = id_text(&json!(number));
        let (answer, answered) = mpsc::channel();
        locked(&self.waiting).insert(id.clone(), answer);
        if let Some(reason) = self.ended.get() {
            locked(&self.waiting).remove(&id);
            return Err(Error::Harness(reason.clone()));
        }
        if let Err(error) = self.write(&json!({"id": number, "method": method, "params": params})) {
            locked(&self.waiting).remove(&id);
            return Err(error);
        }
        let result = answered.recv_timeout(limit);
        locked(&self.waiting).remove(&id);
        match result {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(refusal)) => Err(Error::Harness(format!("Codex refused {method}: {refusal}"))),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(Error::Timeout {
                what: "a request",
                limit,
            }),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err(Error::Harness("Codex ended before it answered".into()))
            }
        }
    }

    /// The id of the thread the session is on: the one it opened with, or the last [`CodexSession::new_thread`] made.
    #[must_use]
    pub fn thread(&self) -> String {
        locked(&self.thread).clone()
    }

    /// Opens another thread on the same app server (`thread/start` with the launch's parameters, a new thread whatever the
    /// launch resumed) and moves the session to it: [`prompt`](Self::prompt), [`interrupt`](Self::interrupt) and
    /// [`steer`](Self::steer) name the new thread, and what the app server says of the old one is no longer this session's.
    /// The model and effort chosen with [`set_model`](Self::set_model) and [`set_effort`](Self::set_effort) and a mode chosen
    /// with [`set_mode`](Self::set_mode) stay; the old thread is left as it is, not closed. Returns the new thread's id.
    ///
    /// # Errors
    ///
    /// [`Error::Harness`] or [`Error::Timeout`] when Codex named no thread or did not answer, [`Error::Refused`] when
    /// `check_thread` refuses the answer; the session stays on its thread.
    pub fn new_thread(&self) -> Result<String, Error> {
        let opened = self.request(
            "thread/start",
            self.new_thread_params.clone(),
            self.settings.request_timeout,
        )?;
        let thread = opened
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Harness("Codex named no thread".into()))?
            .to_string();
        if let Some(check) = self.settings.check_thread.clone() {
            check(&opened).map_err(Error::Refused)?;
        }
        *locked(&self.thread) = thread.clone();
        {
            let mut mode = locked(&self.mode);
            if !mode.1 {
                mode.0 = crate::mode::of_thread(&opened);
            }
        }
        locked(&self.parser).set_thread(&thread);
        self.titled.store(false, Ordering::SeqCst);
        // `thread/start` named the launch's environments, which the new thread keeps.
        *locked(&self.turn_environments) = TurnEnvironments::None;
        Ok(thread)
    }

    /// Codex's version, from its answer to `initialize`.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// The models Codex offers; `None` when they are not known.
    #[must_use]
    pub fn models(&self) -> Option<&[Model]> {
        self.models.as_deref()
    }

    /// The model and effort the next turn names, when chosen.
    #[must_use]
    pub fn choice(&self) -> (Option<String>, Option<String>) {
        locked(&self.choice).clone()
    }

    /// The mode the thread is in, `None` while its approval policy and sandbox are a combination no mode names.
    #[must_use]
    pub fn mode(&self) -> Option<Shown> {
        locked(&self.mode).0.clone()
    }

    /// Puts the turns that follow in `mode`: each names its approval policy, sandbox, reviewer and collaboration mode.
    pub fn set_mode(&self, mode: Mode) {
        *locked(&self.mode) = (Some(Shown::Known(mode)), true);
    }

    /// Sets the model the turns that follow name; `None` leaves Codex's own.
    pub fn set_model(&self, model: Option<&str>) {
        locked(&self.choice).0 = model.map(str::to_string);
    }

    /// Sets the reasoning effort the turns that follow name; `None` leaves the model's own.
    pub fn set_effort(&self, effort: Option<&str>) {
        locked(&self.choice).1 = effort.map(str::to_string);
    }

    /// Starts a turn with a message of the person's: text, images, links and resources, with the model and effort
    /// chosen. Returns once Codex has taken it.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a resource Codex cannot read; [`Error::Harness`] or [`Error::Timeout`] when Codex did
    /// not take the turn.
    pub fn prompt(&self, content: &[Content]) -> Result<(), Error> {
        let input = self.with_skill(user_input(content)?);
        let (model, effort) = self.choice();
        let mut params = json!({"threadId": self.thread(), "input": input});
        let unconfirmed = match &*locked(&self.turn_environments) {
            TurnEnvironments::Refused(reason) => return Err(Error::Refused(reason.clone())),
            TurnEnvironments::Confirmed(environment) => {
                params["environments"] = environment.thread_environments();
                None
            }
            TurnEnvironments::Unconfirmed(environment) => {
                params["environments"] = environment.thread_environments();
                Some(environment.clone())
            }
            TurnEnvironments::None => None,
        };
        if let Some(model) = model {
            params["model"] = json!(model);
        }
        if let Some(effort) = &effort {
            params["effort"] = json!(effort);
        }
        // The model named for the turn, else the thread's, else the one Codex lists as its own.
        let named = params["model"]
            .as_str()
            .map(str::to_string)
            .or_else(|| self.thread_model.clone())
            .or_else(|| {
                self.models
                    .as_deref()
                    .and_then(|models| models.iter().find(|model| model.is_default))
                    .map(|model| model.id.clone())
            });
        let (mode, chosen) = locked(&self.mode).clone();
        if let (Some(Shown::Known(mode)), true) = (mode, chosen) {
            if mode == Mode::Plan
                && self.instructions.is_some()
                && !self.plan_told.swap(true, Ordering::SeqCst)
            {
                (self.sink)(Event::Notice {
                    severity: Severity::Info,
                    title: "This session's developer instructions replace Codex's built-in Plan instructions in Plan turns"
                        .into(),
                });
            }
            if named.is_none() {
                (self.sink)(Event::Notice {
                    severity: Severity::Warning,
                    title: "Codex named no model, so this turn is in the mode's approval and sandbox only".into(),
                });
            }
            for (key, value) in crate::mode::turn_params(
                mode,
                named.as_deref(),
                effort.as_deref().or(self.thread_effort.as_deref()),
                self.instructions.as_deref(),
                &self.workspace_write,
            ) {
                params[key] = value;
            }
        }
        if unconfirmed.is_some() {
            // Codex asks before any command or file change that is not one of its known-safe reads, and the asks wait
            // until the environment is read back. The policy is the turn's and the later turns' own: the next turn
            // names the thread's again.
            params["approvalPolicy"] = json!("untrusted");
            params["approvalsReviewer"] = json!("user");
            locked(&self.hold).holding = true;
            self.policy_restored.store(false, Ordering::SeqCst);
        } else if !self.policy_restored.swap(true, Ordering::SeqCst)
            && !chosen
            && let Some((policy, reviewer)) = &self.thread_policy
        {
            params["approvalPolicy"] = policy.clone();
            params["approvalsReviewer"] = reviewer.clone();
        }
        {
            let mut parser = locked(&self.parser);
            parser.prompting();
            parser.set_model(named.as_deref());
        }
        let number = self.next_request();
        let started = self
            .request_numbered(number, "turn/start", params, self.settings.request_timeout)
            .inspect_err(|error| {
                // No answer does not mean no turn: this one has failed, and must not run on unwatched.
                if matches!(error, Error::Timeout { .. }) {
                    locked(&self.parser).abandon(&id_text(&json!(number)));
                }
                self.release(false);
            })?;
        if let Some(turn) = started.pointer("/turn/id").and_then(Value::as_str) {
            let mut parser = locked(&self.parser);
            if parser.turn().is_none() {
                parser.started(turn);
            }
        }
        if let Some(environment) = unconfirmed {
            self.confirm_environment(&environment)?;
        }
        if !self.titled.swap(true, Ordering::SeqCst)
            && let Some(title) = content.iter().find_map(|block| match block {
                Content::Text(text) => text.lines().find(|line| !line.trim().is_empty()),
                _ => None,
            })
        {
            (self.sink)(Event::Title(
                coqui_acp_harness::lines::cut(title.trim(), self.settings.title_bytes).to_string(),
            ));
        }
        Ok(())
    }

    /// Reads the thread back after its first turn was told its environment: a Codex that took it lists the environment first.
    /// One that did not has the turn interrupted at once, and the session refuses every prompt after it.
    /// Ends the hold on the first turn's permission requests: each goes to the host as Codex asked, or is refused.
    fn release(&self, allow: bool) {
        let held = {
            let mut gate = locked(&self.hold);
            gate.holding = false;
            core::mem::take(&mut gate.held)
        };
        for event in held {
            if allow {
                (self.sink)(event);
            } else if let Event::Permission(request) = event {
                let _ = request.responder.answer(Outcome::Refused);
            }
        }
    }

    fn confirm_environment(&self, environment: &CodexEnvironment) -> Result<(), Error> {
        let read = self.request(
            "thread/read",
            json!({"threadId": self.thread(), "includeTurns": false}),
            self.settings.request_timeout,
        );
        let verdict = match read {
            Ok(read) => environment.check_turn(&read),
            Err(error) => Err(format!(
                "this thread's environment `{}` could not be confirmed ({error}); start a new thread",
                environment.id
            )),
        };
        match verdict {
            Ok(()) => {
                *locked(&self.turn_environments) = TurnEnvironments::Confirmed(environment.clone());
                self.release(true);
                Ok(())
            }
            Err(reason) => {
                *locked(&self.turn_environments) = TurnEnvironments::Refused(reason.clone());
                self.release(false);
                let _ = self.interrupt();
                Err(Error::Refused(reason))
            }
        }
    }

    /// Interrupts the running turn (`turn/interrupt`), which then ends as cancelled; nothing when none runs. Its answer
    /// is not awaited.
    ///
    /// # Errors
    ///
    /// [`Error::Harness`] when it could not be written.
    pub fn interrupt(&self) -> Result<(), Error> {
        let turn = {
            let mut parser = locked(&self.parser);
            let Some(turn) = parser.turn().map(str::to_string) else {
                return Ok(());
            };
            parser.interrupting();
            turn
        };
        let number = self.requests.fetch_add(1, Ordering::SeqCst) + 1;
        self.write(&json!({"id": number, "method": "turn/interrupt", "params": {"threadId": self.thread(), "turnId": turn}}))
    }

    /// Adds to the named running turn (`turn/steer`), for example after declining a tool call.
    /// Codex cuts the answer it is writing at that moment. Returns the message id when written.
    /// The app server's reply is read on the output thread and reported as [`Event::Steered`].
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] for a resource Codex cannot read; [`Error::Harness`] when it could not be written.
    pub fn steer(&self, turn: &str, content: &[Content]) -> Result<String, Error> {
        let id = uuid::Uuid::new_v4().to_string();
        self.write_steer(Some(turn), &id, content.to_vec())?;
        Ok(id)
    }

    pub(crate) fn steer_running(&self, id: &str, content: Vec<Content>) -> Result<(), Error> {
        self.write_steer(None, id, content)
    }

    fn write_steer(
        &self,
        turn: Option<&str>,
        id: &str,
        content: Vec<Content>,
    ) -> Result<(), Error> {
        let input = self.with_skill(user_input(&content)?);
        let thread = self.thread();
        let mut parser = locked(&self.parser);
        if self.closed.load(Ordering::SeqCst) || self.ended.get().is_some() {
            return Err(Error::Harness("Codex is closed".into()));
        }
        let turn = turn
            .or_else(|| parser.turn())
            .ok_or_else(|| Error::Refused("no turn is running".into()))?;
        let number = self.next_request();
        self.write(&json!({"id": number, "method": "turn/steer", "params": {
            "threadId": thread, "expectedTurnId": turn, "clientUserMessageId": id, "input": input}}))?;
        parser.track_steer(number.to_string(), id, content);
        Ok(())
    }

    /// Ends the app server and everything it started, and waits up to `close_wait` for it to have gone.
    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let _ = self.process.kill();
            let _ = exit_text(self.process.as_ref(), self.settings.close_wait);
            let events = locked(&self.parser).take_undelivered();
            for event in events {
                (self.sink)(event);
            }
        }
    }
}

impl Drop for CodexSession {
    fn drop(&mut self) {
        self.close();
    }
}

/// The skills of a `skills/list` answer, as (name, description, path), those Codex has not turned off.
/// The thread's `sandbox_workspace_write` table, as `launch` gives it.
fn workspace_write_of(launch: &CodexLaunch) -> Map<String, Value> {
    launch
        .config()
        .get("sandbox_workspace_write")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn skills_of(answer: &Value) -> Vec<(String, String, String)> {
    let mut found: Vec<(String, String, String)> = Vec::new();
    let groups = answer.get("data").and_then(Value::as_array);
    for group in groups.into_iter().flatten() {
        for skill in group
            .get("skills")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let Some(name) = skill.get("name").and_then(Value::as_str) else {
                continue;
            };
            if skill.get("enabled").and_then(Value::as_bool) == Some(false)
                || found.iter().any(|(known, _, _)| known == name)
            {
                continue;
            }
            let described = |value: &Value| {
                ["description", "shortDescription"]
                    .iter()
                    .find_map(|key| value.get(key).and_then(Value::as_str))
                    .map(str::to_string)
            };
            let description = described(skill)
                .or_else(|| skill.get("interface").and_then(described))
                .unwrap_or_default();
            let path = skill
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            found.push((name.to_string(), description, path.to_string()));
        }
    }
    found
}
/// A prompt as Codex's turn input: text, an image as a data URL, a link as a mention, and a text resource in a
/// `<context>` block. A resource's bytes are taken only for an image.
///
/// # Errors
///
/// [`Error::Refused`] for a resource of bytes that is not an image.
pub fn user_input(content: &[Content]) -> Result<Vec<Value>, Error> {
    let text = |text: String| json!({"type": "text", "text": text, "text_elements": []});
    let mut input = Vec::new();
    for block in content {
        input.push(match block {
            Content::Text(said) => text(said.clone()),
            Content::Image { mime_type, data } => {
                json!({"type": "image", "url": format!("data:{mime_type};base64,{data}")})
            }
            Content::ResourceLink { uri, name } => {
                let name = if name.is_empty() { uri } else { name };
                text(format!("[@{name}]({uri})"))
            }
            Content::Resource {
                uri,
                text: Some(said),
                ..
            } => text(context_block(uri, said)),
            Content::Resource {
                mime_type: Some(mime_type),
                blob: Some(data),
                ..
            } if mime_type.starts_with("image/") => {
                json!({"type": "image", "url": format!("data:{mime_type};base64,{data}")})
            }
            Content::Resource { .. } => {
                return Err(Error::Refused(
                    "Codex reads a resource's bytes only for an image".into(),
                ));
            }
            _ => return Err(Error::Refused("Codex does not take that content".into())),
        });
    }
    Ok(input)
}
