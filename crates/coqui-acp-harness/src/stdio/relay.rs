//! One ACP connection to an agent that speaks ACP on its own standard input and output: the host's messages go to the
//! program a line each, the program's lines come back as messages, and the provider answers for itself only what it
//! must (a message that is not a request, the working roots). When the harness takes a model after opening a session,
//! the relay holds the opening answer while the agent selects it. When the harness says a used-up allowance only in
//! words, the turn that ends with that notice is answered as refused by the limit.
//!
//! The connection ends the way the kind says: the host's `close` cancels the turns still out, waits for their answers,
//! ends the program, takes a last look at the account's login file, lets go of the spawner and the keeper, and only then
//! calls the sink's `closed`.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::time::Duration;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use agent_client_protocol::schema::v1::{
    JsonRpcMessage, Request, RequestId, SessionConfigId, SessionConfigKind, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigSelectOptions, SessionConfigValueId,
    SetSessionConfigOptionRequest, SetSessionConfigOptionResponse,
};
use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    Channel, ChannelSink, PathRefusal, ProcessSpawner, READ_LINK_DOWN, READ_TIMED_OUT, SpawnSpec,
    SpawnedProcess, WorkingRoots,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::replay::{Mapping, Replays};
use super::said::{HoldAction, LastMessage};
use super::{FailureNotice, LimitNotice, SessionIds, TurnUsage};
use crate::account::Hold;
use crate::acp::shape::turn_usage;
use crate::provider::track;

/// How many messages wait for the sink before a sender is held back.
const QUEUE: usize = 4;
/// How many the program's answers may pile up before it is no longer read, so a sink that takes nothing cannot make the
/// provider hold the program's output without limit.
const BACKLOG: usize = 256;
/// How long the host's close waits for the turns it cancelled to answer.
const CANCEL_WAIT: Duration = Duration::from_secs(3);
/// How long the end waits for one of the connection's threads to return after the program is killed.
const THREAD_WAIT: Duration = Duration::from_secs(2);
/// What a connection is started with.
pub(crate) struct Params {
    pub spawner: Arc<Object<dyn ProcessSpawner>>,
    pub spec: SpawnSpec,
    pub sink: Object<dyn ChannelSink>,
    pub max_message_bytes: usize,
    pub max_requests: usize,
    pub initialize_timeout: Option<Duration>,
    pub request_timeout: Option<Duration>,
    pub roots: WorkingRoots,
    /// The account's hold, which the end of the connection lets go of.
    pub hold: Option<Hold>,
    /// The sessions imported by replay, which this connection may open.
    pub replays: Arc<Replays>,
    /// How the program spells the id of an imported session, when it keeps one under an id made from its UUID.
    pub session_ids: Option<SessionIds>,
    /// The model to select after each session is opened, if advertised by the program.
    pub model: Option<String>,
    /// Reads a turn's last message as an allowance used up, when the program says it only so.
    pub limit_notice: Option<LimitNotice>,
    /// Reads a turn's last message as a failed turn, when the program sends an executor error as a message.
    pub failure_notice: Option<FailureNotice>,
    /// Reads what a turn used, when the program says it elsewhere than in the result's `usage`.
    pub turn_usage: Option<TurnUsage>,
}

/// A prompt the program has not answered.
struct Turn {
    id: Value,
    /// The session as the program names it.
    session: String,
    last: LastMessage,
    /// Updates held back while the current message still matches `failure_notice.prefix`.
    held: Vec<Vec<u8>>,
}

/// An open as the agent sees it, after any session id or replay translation.
enum Opening {
    New,
    Existing(String),
}

impl Opening {
    fn from_request(request: &Value) -> Option<Self> {
        match request.get("method")?.as_str()? {
            "session/new" => Some(Self::New),
            "session/load" | "session/resume" => Some(Self::Existing(
                request.pointer("/params/sessionId")?.as_str()?.to_string(),
            )),
            _ => None,
        }
    }

    fn session(self, answer: &Value) -> Option<String> {
        if answer.get("error").is_some() || !answer.get("result")?.is_object() {
            return None;
        }
        match self {
            Self::New => answer
                .pointer("/result/sessionId")?
                .as_str()
                .map(str::to_owned),
            Self::Existing(session) => Some(session),
        }
    }
}

// The SDK's schema does not include the legacy models state or session/set_model.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedModels {
    available_models: Vec<ListedModel>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedModel {
    model_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetModelRequest<'a> {
    session_id: &'a str,
    model_id: &'a str,
}

#[derive(Clone)]
enum Selection {
    Model,
    Config(SessionConfigId),
}

impl Selection {
    /// `None` means no model selector is advertised; an error means the model is absent from its choices.
    fn advertised(result: &Value, model: &str) -> Result<Option<Self>, ()> {
        if let Some(models) = result.get("models").filter(|models| !models.is_null()) {
            let models = ListedModels::deserialize(models).map_err(|_| ())?;
            return models
                .available_models
                .iter()
                .any(|choice| choice.model_id == model)
                .then_some(Some(Self::Model))
                .ok_or(());
        }
        let option = result
            .get("configOptions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|option| SessionConfigOption::deserialize(option).ok())
            .find(|option| option.category == Some(SessionConfigOptionCategory::Model));
        let Some(option) = option else {
            return Ok(None);
        };
        let SessionConfigKind::Select(select) = option.kind else {
            return Err(());
        };
        let listed = match select.options {
            SessionConfigSelectOptions::Ungrouped(choices) => choices
                .iter()
                .any(|choice| choice.value.0.as_ref() == model),
            SessionConfigSelectOptions::Grouped(groups) => groups
                .iter()
                .flat_map(|group| &group.options)
                .any(|choice| choice.value.0.as_ref() == model),
            _ => false,
        };
        listed.then_some(Some(Self::Config(option.id))).ok_or(())
    }
}

/// The host's opening answer, held until the agent answers the relay's own request.
struct ChangingModel {
    answer: Value,
    selection: Selection,
}

impl ChangingModel {
    fn finish(mut self, response: &Value, model: &str) -> Value {
        if let Some(result) = response
            .get("result")
            .filter(|_| response.get("error").is_none())
        {
            match self.selection {
                Selection::Model => {
                    self.answer["result"]["models"]["currentModelId"] =
                        Value::String(model.to_string());
                    return self.answer;
                }
                Selection::Config(_) => {
                    // The setter answers the whole list, including any options that changed with the model.
                    if let Some(options) = result
                        .get("configOptions")
                        .filter(|options| options.is_array())
                        && SetSessionConfigOptionResponse::deserialize(result).is_ok()
                    {
                        self.answer["result"]["configOptions"] = options.clone();
                        return self.answer;
                    }
                }
            }
        }
        tracing::warn!(model, "the agent did not confirm the requested model");
        self.answer
    }
}

#[derive(Default)]
struct State {
    /// Messages for the sink, in order.
    outbound: VecDeque<Vec<u8>>,
    /// No more messages are taken: the host closed, or the connection failed.
    ended: bool,
    /// The sink refused a message.
    dead: bool,
    /// How the connection ended, once it did.
    status: Option<(u32, String)>,
    /// The program's output is over.
    child_done: bool,
    /// Prompts the program has not answered, by request id.
    pending: BTreeMap<String, Turn>,
    /// Requests the host sent whose answers the sink has not taken.
    in_flight: usize,
    /// Deadlines of forwarded requests whose answers have not reached the relay.
    deadlines: BTreeMap<String, (Instant, String)>,
    /// Requests sent by the host, tracked for model selection and to keep the relay's own request ids distinct.
    model_requests: BTreeMap<String, Option<Opening>>,
    model_changes: BTreeMap<String, ChangingModel>,
    model_unlisted: bool,
    reader_done: bool,
    errors_done: bool,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    /// The program's input: one writer at a time.
    input: Mutex<()>,
    process: Arc<Object<dyn SpawnedProcess>>,
    roots: WorkingRoots,
    max_message_bytes: usize,
    max_requests: usize,
    initialize_timeout: Option<Duration>,
    request_timeout: Option<Duration>,
    replays: Arc<Replays>,
    /// The sessions of this connection opened from an import, and their ids.
    mapping: Mutex<Mapping>,
    model: Option<String>,
    limit_notice: Option<LimitNotice>,
    failure_notice: Option<FailureNotice>,
    turn_usage: Option<TurnUsage>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn end(&self, status: u32, reason: &str) {
        let mut state = self.lock();
        state.ended = true;
        state
            .status
            .get_or_insert_with(|| (status, reason.to_string()));
        drop(state);
        self.changed.notify_all();
    }

    fn write_line(&self, value: &impl Serialize) -> Result<(), ProviderError> {
        let mut line = serde_json::to_vec(value).map_err(|_| {
            ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                "the message could not be written",
            )
        })?;
        line.push(b'\n');
        let _one = self.input.lock().unwrap_or_else(PoisonError::into_inner);
        self.process.write(&line)
    }

    fn write_request(
        &self,
        id: String,
        method: &str,
        params: impl Serialize,
    ) -> Result<(), ProviderError> {
        self.write_line(&JsonRpcMessage::wrap(Request {
            id: RequestId::Str(id),
            method: method.into(),
            params: Some(params),
        }))
    }

    /// Sends a selection only for an advertised model. `None` means the opening answer waits for the selection reply.
    fn select_model(&self, answer: Value, session: &str, model: &str) -> Option<Value> {
        let selection = match Selection::advertised(&answer["result"], model) {
            Ok(Some(selection)) => selection,
            Ok(None) => return Some(answer),
            Err(()) => {
                let mut state = self.lock();
                let first = !state.model_unlisted;
                state.model_unlisted = true;
                drop(state);
                if first {
                    tracing::warn!(model, "the agent did not list the requested model");
                }
                return Some(answer);
            }
        };
        let mut state = self.lock();
        if state.ended {
            return Some(answer);
        }
        let (id, key) = loop {
            let id = uuid::Uuid::new_v4().to_string();
            let key = Value::String(id.clone()).to_string();
            if !state.model_requests.contains_key(&key) && !state.model_changes.contains_key(&key) {
                break (id, key);
            }
        };
        state.model_changes.insert(
            key.clone(),
            ChangingModel {
                answer,
                selection: selection.clone(),
            },
        );
        drop(state);
        let sent = match selection {
            Selection::Model => self.write_request(
                id,
                "session/set_model",
                SetModelRequest {
                    session_id: session,
                    model_id: model,
                },
            ),
            Selection::Config(config_id) => self.write_request(
                id,
                "session/set_config_option",
                SetSessionConfigOptionRequest::new(
                    session.to_string(),
                    config_id,
                    SessionConfigValueId::new(model.to_string()),
                ),
            ),
        };
        if sent.is_ok() {
            return None;
        }
        tracing::warn!(model, "the agent did not take the requested model");
        let change = self.lock().model_changes.remove(&key);
        self.changed.notify_all();
        change.map(|change| change.answer)
    }

    /// Feeds a `session/update` (already translated for the host in `out_line`) to the turn it belongs to and enqueues
    /// what is ready for the sink; returns `true` when at least one message was added to `state.outbound`.
    fn hear_update(
        &self,
        state: &mut State,
        session: &str,
        update: &Value,
        out_line: Vec<u8>,
    ) -> bool {
        if self.limit_notice.is_none() && self.failure_notice.is_none() {
            state.outbound.push_back(out_line);
            return true;
        }
        let matches = state
            .pending
            .values()
            .filter(|turn| turn.session == session)
            .count();
        if matches == 1
            && let Some(turn) = state
                .pending
                .values_mut()
                .find(|turn| turn.session == session)
        {
            let prefix = self.failure_notice.map(|notice| notice.prefix);
            return match turn.last.take(update, prefix) {
                HoldAction::Hold => {
                    turn.held.push(out_line);
                    false
                }
                HoldAction::FlushThenHold => {
                    let had = !turn.held.is_empty();
                    state.outbound.extend(turn.held.drain(..));
                    turn.held.push(out_line);
                    had
                }
                HoldAction::FlushAndSend => {
                    state.outbound.extend(turn.held.drain(..));
                    state.outbound.push_back(out_line);
                    true
                }
            };
        }
        for turn in state.pending.values_mut() {
            if turn.session == session {
                turn.last.take(update, None);
                state.outbound.extend(turn.held.drain(..));
            }
        }
        state.outbound.push_back(out_line);
        true
    }

    /// Takes the turn `value` answers off those still out, states what it used where the program says it elsewhere, and
    /// rewrites the answer of one a limit refused or an executor error failed; returns whether `value` changed and any
    /// held chunks to flush before sending the answer.
    fn answered(&self, state: &mut State, value: &mut Value) -> (bool, Vec<Vec<u8>>) {
        let id = value
            .as_object()
            .filter(|object| !object.contains_key("method"))
            .and_then(|object| object.get("id"))
            .map(Value::to_string);
        let Some(id) = id else {
            return (false, Vec::new());
        };
        state.deadlines.remove(&id);
        let Some(turn) = state.pending.remove(&id) else {
            return (false, Vec::new());
        };
        let counted = self.turn_usage.is_some_and(|read| state_usage(value, read));
        let limited = self
            .limit_notice
            .is_some_and(|notice| turn.last.limited(value, notice));
        let failed = !limited
            && self
                .failure_notice
                .is_some_and(|notice| turn.last.failed(value, notice));
        let flushed = if failed { Vec::new() } else { turn.held };
        (counted || limited || failed, flushed)
    }

    /// Resolves any relay-owned answer and translates session ids before exposing a message to the host.
    fn output(&self, mut value: Value) -> Option<(Value, bool)> {
        let session = if let Some(model) = self.model.as_deref()
            && value.get("method").is_none()
            && let Some(id) = value.get("id").map(Value::to_string)
        {
            let mut state = self.lock();
            if let Some(change) = state.model_changes.remove(&id) {
                drop(state);
                self.changed.notify_all();
                return Some((change.finish(&value, model), true));
            }
            state
                .model_requests
                .remove(&id)
                .flatten()
                .and_then(|open| open.session(&value))
        } else {
            None
        };
        let changed = self
            .mapping
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .inbound(&self.replays, &mut value);
        // The agent's id was captured before translation; the held answer has the host's id.
        if let (Some(session), Some(model)) = (session, self.model.as_deref()) {
            value = self.select_model(value, &session, model)?;
        }
        Some((value, changed))
    }
}

/// Writes what a turn used as the `usage` of its result, which has none, from where the program says it.
fn state_usage(answer: &mut Value, read: TurnUsage) -> bool {
    let Some(result) = answer.get_mut("result") else {
        return false;
    };
    if result.get("usage").is_some_and(|usage| !usage.is_null()) {
        return false;
    }
    let Some(usage) = read(result) else {
        return false;
    };
    let Some(result) = result.as_object_mut() else {
        return false;
    };
    result.insert("usage".into(), turn_usage(&usage));
    true
}

fn error_reply(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The id a reply to `object` carries: its own when it is a number or text, else null.
fn reply_id(object: &serde_json::Map<String, Value>) -> Value {
    match object.get("id") {
        Some(id @ (Value::Number(_) | Value::String(_))) => id.clone(),
        _ => Value::Null,
    }
}

/// What to do with a message from the host.
enum Verdict {
    /// Pass it to the program. `request` is whether it asks for an answer; `prompt` the turn it starts, by the request's
    /// id as text, with the id and the session.
    Forward {
        value: Value,
        request: bool,
        prompt: Option<(String, Value, String)>,
    },
    /// Answer it here.
    Reply(Value),
    /// Say nothing of it.
    Drop,
}

fn directories_of(params: &Value) -> Result<Vec<String>, &'static str> {
    let Some(object) = params.as_object() else {
        return Err("params are not an object");
    };
    let Some(cwd) = object.get("cwd").and_then(Value::as_str) else {
        return Err("cwd is not text");
    };
    let mut directories = vec![cwd.to_string()];
    match object.get("additionalDirectories") {
        None | Some(Value::Null) => {}
        Some(Value::Array(list)) => {
            for item in list {
                let Some(text) = item.as_str() else {
                    return Err("an additional directory is not text");
                };
                directories.push(text.to_string());
            }
        }
        Some(_) => return Err("additionalDirectories is not a list"),
    }
    Ok(directories)
}

impl Shared {
    fn inspect(&self, bytes: &[u8]) -> Verdict {
        let Ok(mut value) = serde_json::from_slice::<Value>(bytes) else {
            return Verdict::Reply(error_reply(&Value::Null, -32700, "parse error"));
        };
        let opened = if value.is_object() {
            let mut mapping = self.mapping.lock().unwrap_or_else(PoisonError::into_inner);
            mapping.outbound(&self.replays, &mut value)
        } else {
            None
        };
        let verdict = self.judge(value);
        // An open the checks refused never reaches the agent: the import is not used up by it.
        if let Some(request) = opened
            && !matches!(verdict, Verdict::Forward { .. })
        {
            let mut mapping = self.mapping.lock().unwrap_or_else(PoisonError::into_inner);
            mapping.undo(&self.replays, &request);
        }
        verdict
    }

    /// What to do with a message of the host, after an import's open was rewritten.
    fn judge(&self, value: Value) -> Verdict {
        let Some(object) = value.as_object() else {
            return Verdict::Reply(error_reply(&Value::Null, -32600, "invalid request"));
        };
        let id = reply_id(object);
        let is_request = object.contains_key("id");
        let Some(method) = object.get("method") else {
            // A response to something the program asked.
            return Verdict::Forward {
                value,
                request: false,
                prompt: None,
            };
        };
        let Some(method) = method.as_str() else {
            return Verdict::Reply(error_reply(&id, -32600, "method is not text"));
        };
        let refuse = |why: &str| {
            if is_request {
                Verdict::Reply(error_reply(&id, -32602, why))
            } else {
                Verdict::Drop
            }
        };
        let params = object.get("params").unwrap_or(&Value::Null);
        let mut prompt = None;
        match method {
            "session/new" | "session/load" | "session/resume" | "session/fork" => {
                let directories = match directories_of(params) {
                    Ok(directories) => directories,
                    Err(why) => return refuse(why),
                };
                for directory in directories {
                    match self.roots.admits(&directory) {
                        Ok(()) => {}
                        Err(PathRefusal::Outside | PathRefusal::LinkLeadsOutside) => {
                            return refuse("a directory is outside the working roots");
                        }
                        Err(_) => return refuse("a directory is not a plain absolute path"),
                    }
                }
            }
            "session/prompt" => {
                let Some(session) = params.get("sessionId").and_then(Value::as_str) else {
                    return refuse("sessionId is not text");
                };
                if !params.get("prompt").is_some_and(Value::is_array) {
                    return refuse("prompt is not a list");
                }
                if is_request {
                    prompt = Some((id.to_string(), id.clone(), session.to_string()));
                }
            }
            _ => {}
        }
        Verdict::Forward {
            value,
            request: is_request,
            prompt,
        }
    }
}

/// The host's end of a connection.
struct Link {
    shared: Arc<Shared>,
}

impl Channel for Link {
    fn send(&self, bytes: &[u8]) -> Result<(), ProviderError> {
        let shared = &self.shared;
        if bytes.len() > shared.max_message_bytes {
            const WHY: &str = "the message is larger than this provider takes";
            shared.end(Status::GUATIAO_ERR_BAD_VALUE.into(), WHY);
            return Err(ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, WHY));
        }
        let verdict = shared.inspect(bytes);
        let request = matches!(verdict, Verdict::Forward { request: true, .. });
        let model_request = match &verdict {
            Verdict::Forward {
                value,
                request: true,
                ..
            } if shared.model.is_some() => value.get("id").map(Value::to_string),
            _ => None,
        };
        let mut state = shared.lock();
        loop {
            if state.ended {
                return Err(ProviderError::new(
                    Status::GUATIAO_ERR_GONE,
                    "the connection is closed",
                ));
            }
            // A sink that takes nothing holds the senders back, and so does one that has not taken as many answers as
            // the requests the program may have in hand.
            if state.outbound.len() < QUEUE
                && !(request && state.in_flight >= shared.max_requests)
                && !model_request
                    .as_ref()
                    .is_some_and(|id| state.model_changes.contains_key(id))
            {
                break;
            }
            state = shared
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        match verdict {
            Verdict::Reply(message) => {
                state.in_flight += 1;
                state.outbound.push_back(message.to_string().into_bytes());
                drop(state);
                shared.changed.notify_all();
            }
            Verdict::Drop => {}
            Verdict::Forward {
                value,
                request,
                prompt,
            } => {
                if request {
                    state.in_flight += 1;
                    if let Some(method) = value.get("method").and_then(Value::as_str) {
                        let timeout = match method {
                            "initialize" => shared.initialize_timeout,
                            "session/prompt" => None,
                            _ => shared.request_timeout,
                        };
                        if let Some(by) = timeout.and_then(|wait| Instant::now().checked_add(wait))
                            && let Some(id) = value.get("id")
                        {
                            state
                                .deadlines
                                .insert(id.to_string(), (by, method.to_owned()));
                        }
                    }
                }
                if let Some((key, id, session)) = prompt {
                    let turn = Turn {
                        id,
                        session,
                        last: LastMessage::default(),
                        held: Vec::new(),
                    };
                    state.pending.insert(key, turn);
                }
                if let Some(id) = &model_request {
                    state
                        .model_requests
                        .insert(id.clone(), Opening::from_request(&value));
                }
                drop(state);
                if shared.write_line(&value).is_err() {
                    if let Some(id) = &model_request {
                        shared.lock().model_requests.remove(id);
                    }
                    return Err(ProviderError::new(
                        Status::GUATIAO_ERR_GONE,
                        "the agent's program has ended",
                    ));
                }
            }
        }
        Ok(())
    }

    fn close(&self, status: u32, reason: &str) {
        self.shared.end(status, reason);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.end(Status::GUATIAO_OK.into(), "");
    }
}

fn spawn_thread(name: &str, work: impl FnOnce() + Send + 'static) -> Result<(), ProviderError> {
    let thread = std::thread::Builder::new()
        .name(name.into())
        .spawn(work)
        .map_err(|_| ProviderError::new(Status::GUATIAO_ERR_INTERNAL, "no thread to serve on"))?;
    track(thread);
    Ok(())
}

/// Reads the program's standard output into messages.
fn read_output(shared: &Shared) {
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 16 * 1024];
    'reading: loop {
        let overdue = {
            let state = shared.lock();
            let now = Instant::now();
            state.deadlines.values().find_map(|(by, method)| {
                (!state.ended && now >= *by)
                    .then(|| alloc::format!("the agent did not answer {method} in time"))
            })
        };
        if let Some(reason) = overdue {
            shared.end(Status::GUATIAO_ERR_INTERNAL.into(), &reason);
            break;
        }
        let n = match shared.process.read(&mut chunk, 200) {
            Ok(READ_TIMED_OUT | READ_LINK_DOWN) => continue,
            Ok(n) if n > 0 => usize::try_from(n).unwrap_or(0),
            Ok(_) | Err(_) => break,
        };
        buffer.extend_from_slice(&chunk[..n]);
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let line = line.trim_ascii();
            if line.is_empty() {
                continue;
            }
            // Whatever the program prints that is not one JSON value is not a message.
            let Ok(value) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            let session = (value.get("method").and_then(Value::as_str) == Some("session/update"))
                .then(|| {
                    value
                        .pointer("/params/sessionId")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .flatten();
            let Some((mut value, changed)) = shared.output(value) else {
                continue;
            };
            let mut state = shared.lock();
            while state.outbound.len() >= BACKLOG && !state.dead && !state.ended {
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if state.dead {
                break 'reading;
            }
            if let Some(session) = session
                && let Some(update) = value.pointer("/params/update")
            {
                let out_line = if changed {
                    value.to_string().into_bytes()
                } else {
                    line.to_vec()
                };
                if !shared.hear_update(&mut state, &session, update, out_line) {
                    drop(state);
                    continue;
                }
            } else {
                let (rewritten, flushed) = shared.answered(&mut state, &mut value);
                let out_line = if changed || rewritten {
                    value.to_string().into_bytes()
                } else {
                    line.to_vec()
                };
                state.outbound.extend(flushed);
                state.outbound.push_back(out_line);
            }
            drop(state);
            shared.changed.notify_all();
        }
        if buffer.len() > shared.max_message_bytes.saturating_add(1) {
            shared.end(
                Status::GUATIAO_ERR_INTERNAL.into(),
                "the agent sent a message over the limit",
            );
            break;
        }
    }
    let mut state = shared.lock();
    state.child_done = true;
    state.reader_done = true;
    drop(state);
    shared.changed.notify_all();
}

/// Reads the program's standard error away, so that it never fills its pipe.
fn drain_errors(shared: &Shared) {
    let mut chunk = [0u8; 4096];
    loop {
        match shared.process.read_error(&mut chunk, 200) {
            Ok(READ_TIMED_OUT | READ_LINK_DOWN) => {}
            Ok(n) if n > 0 => {}
            Ok(_) | Err(_) => break,
        }
    }
    shared.lock().errors_done = true;
    shared.changed.notify_all();
}

/// What ending the connection takes, which the delivering thread owns.
struct Ending {
    spawner: Arc<Object<dyn ProcessSpawner>>,
    hold: Option<Hold>,
}

enum Step {
    Send(Vec<u8>),
    Cancel(Vec<String>),
    Synthesize(Vec<Value>),
    Done,
}

/// The only caller of the sink: hands over every message, cancels the turns still out when the host closed, ends the
/// program, takes the last look at the login and calls `closed`.
fn deliver(mut sink: Object<dyn ChannelSink>, shared: &Shared, ending: Ending) {
    let mut cancel_by: Option<Instant> = None;
    loop {
        let step = {
            let mut state = shared.lock();
            loop {
                if let Some(message) = state.outbound.pop_front() {
                    break Step::Send(message);
                }
                if state.dead || state.child_done {
                    break Step::Done;
                }
                if state.ended {
                    if state.pending.is_empty() {
                        break Step::Done;
                    }
                    match cancel_by {
                        None => {
                            break Step::Cancel(
                                state.pending.values().map(|t| t.session.clone()).collect(),
                            );
                        }
                        Some(by) => {
                            let now = Instant::now();
                            if now >= by {
                                let ids = state.pending.values().map(|turn| turn.id.clone());
                                let synthesized = ids
                                    .map(|id| json!({"jsonrpc": "2.0", "id": id, "result": {"stopReason": "cancelled"}}))
                                    .collect();
                                state.pending.clear();
                                break Step::Synthesize(synthesized);
                            }
                            state = shared
                                .changed
                                .wait_timeout(state, by - now)
                                .unwrap_or_else(PoisonError::into_inner)
                                .0;
                            continue;
                        }
                    }
                }
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        shared.changed.notify_all();
        match step {
            Step::Send(message) => {
                let answer = serde_json::from_slice::<Value>(&message)
                    .is_ok_and(|v| v.get("id").is_some() && v.get("method").is_none());
                let received = sink.receive(&message);
                if answer {
                    let mut state = shared.lock();
                    state.in_flight = state.in_flight.saturating_sub(1);
                }
                if let Err(refused) = received {
                    let mut state = shared.lock();
                    state.dead = true;
                    state.ended = true;
                    state.outbound.clear();
                    state.status = Some((u32::from(refused.status), refused.message().to_owned()));
                    drop(state);
                    shared.changed.notify_all();
                }
            }
            Step::Cancel(sessions) => {
                cancel_by = Some(Instant::now() + CANCEL_WAIT);
                for session in sessions {
                    let _ = shared.write_line(&json!({
                        "jsonrpc": "2.0",
                        "method": "session/cancel",
                        "params": {"sessionId": session},
                    }));
                }
            }
            Step::Synthesize(messages) => {
                let mut state = shared.lock();
                for message in messages {
                    state.outbound.push_back(message.to_string().into_bytes());
                }
            }
            Step::Done => break,
        }
    }
    let exit = {
        let _ = shared.process.kill();
        shared.process.wait(1000).ok()
    };
    wait_for(shared, |state| state.reader_done && state.errors_done);
    // Imports this connection took and did not use wait again.
    shared
        .mapping
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .restore_all(&shared.replays);
    let Ending { spawner, hold } = ending;
    if let Some(hold) = hold {
        hold.finish();
    }
    let (status, reason) = {
        let mut state = shared.lock();
        let known = state.status.take();
        known.unwrap_or_else(|| match exit {
            Some(exit) if !exit.running => (
                Status::GUATIAO_ERR_INTERNAL.into(),
                exit.code.map_or_else(
                    || "the agent's program was ended".to_string(),
                    |code| alloc::format!("the agent's program ended with code {code}"),
                ),
            ),
            _ => (Status::GUATIAO_OK.into(), String::new()),
        })
    };
    drop(spawner);
    sink.closed(status, &reason);
}

/// Waits up to [`THREAD_WAIT`] for `done` to hold of the state.
fn wait_for(shared: &Shared, done: impl Fn(&State) -> bool) {
    let by = Instant::now() + THREAD_WAIT;
    let mut state = shared.lock();
    while !done(&state) {
        let now = Instant::now();
        if now >= by {
            return;
        }
        state = shared
            .changed
            .wait_timeout(state, by - now)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

/// Starts the program and the threads that serve it, and answers the channel the host talks over.
///
/// # Errors
///
/// The spawner refused the program, or no thread could be started. The sink is destroyed, and the hold let go.
pub(crate) fn open(params: Params) -> Result<Object<dyn Channel>, ProviderError> {
    let Params {
        spawner,
        spec,
        sink,
        max_message_bytes,
        max_requests,
        initialize_timeout,
        request_timeout,
        roots,
        hold,
        replays,
        session_ids,
        model,
        limit_notice,
        failure_notice,
        turn_usage,
    } = params;
    let process = match spawner.spawn(spec) {
        Ok(process) => Arc::new(process),
        Err(error) => {
            if let Some(hold) = hold {
                hold.finish();
            }
            return Err(error);
        }
    };
    let shared = Arc::new(Shared {
        state: Mutex::new(State::default()),
        changed: Condvar::new(),
        input: Mutex::new(()),
        process,
        roots,
        max_message_bytes,
        max_requests,
        initialize_timeout,
        request_timeout,
        replays,
        mapping: Mutex::new(session_ids.map_or_else(Mapping::default, Mapping::keeping)),
        model,
        limit_notice,
        failure_notice,
        turn_usage,
    });
    let ending = Ending { spawner, hold };
    let started = (|| {
        let reading = Arc::clone(&shared);
        spawn_thread("coqui-acp-stdio-read", move || read_output(&reading))?;
        let errors = Arc::clone(&shared);
        spawn_thread("coqui-acp-stdio-errors", move || drain_errors(&errors))?;
        let delivering = Arc::clone(&shared);
        spawn_thread("coqui-acp-stdio-deliver", move || {
            deliver(sink, &delivering, ending);
        })
    })();
    if let Err(error) = started {
        let _ = shared.process.kill();
        shared.end(Status::GUATIAO_ERR_INTERNAL.into(), "no thread to serve on");
        return Err(error);
    }
    Ok(Link { shared }.into_object())
}
