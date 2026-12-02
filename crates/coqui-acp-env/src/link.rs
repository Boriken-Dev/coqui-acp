//! One client connection's use of environments, and the rewriting of its ACP messages that gives its sessions them: `initialize`
//! says what the host serves, a session request gets the environments' tool servers and the plugin that takes the agent's own tools
//! over, the first prompt of a session is told what environments it has, and the agent's own calls the host serves are answered to the
//! agent and go no further.
//!
//! A [`Link`] holds no policy: every call is put to the host's [`CallPolicy`], which also reads the traffic it asks to follow
//! ([`CallPolicy::client_said`], [`CallPolicy::agent_said`]) to learn a session's mode. How a tool server is reached (loopback HTTP, a
//! stdio shim) is the host's too ([`ToolHost`]).

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use coqui_acp_api::jsonrpc::{Notification, Response, RpcError, RpcId};
use serde_json::{Value, json};

use crate::env::{Env, briefing};
use crate::hook::HookVendor;
use crate::intercept::{Forwarder, Interception};
use crate::lock;
use crate::mcp::{Access, SERVER_PREFIX, server_name};
use crate::policy::{AllowAll, CallPolicy};
use crate::served::{INVALID_PARAMS, Served, serves};

/// Requests of the client the host remembers an answer for.
const MAX_PENDING: usize = 64;

/// The most notes a link keeps for its briefing.
const MAX_NOTES: usize = 64;

/// Whether a program of this `agentInfo.name` does its own file and shell work, and its name for people when it does.
type OwnWork = dyn Fn(&str) -> Option<String> + Send + Sync;

/// The dotted number of a version in `text` (`Claude Code 2.1.326`): its first word that is numbers and dots, a leading `v` allowed.
fn version_in(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|word| word.trim_start_matches('v'))
        .find(|word| {
            word.contains('.')
                && word
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        })
        .map(str::to_owned)
}

/// Whether the dotted version `found` is older than `need`.
fn older(found: &str, need: &str) -> bool {
    let numbers = |text: &str| -> Vec<u64> {
        text.split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    let (found, need) = (numbers(found), numbers(need));
    let at = |all: &[u64], index: usize| all.get(index).copied().unwrap_or(0);
    (0..found.len().max(need.len()))
        .map(|index| at(&found, index).cmp(&at(&need, index)))
        .find(|order| order.is_ne())
        .is_some_and(core::cmp::Ordering::is_lt)
}

/// How the connection's sessions use environments: what a client asks for in `initialize`'s `_meta`,
/// `{"run": NAME, "serve": NAME, "tools": [NAME, ...]}`, each part optional.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Placement {
    /// The environment the agent runs in; `None` runs it where the host's entry says.
    pub run: Option<String>,
    /// The environment the agent's file and terminal tools are served from.
    pub serve: Option<String>,
    /// The environments offered to the agent as tools, one MCP server each.
    pub tools: Vec<String>,
}

impl Placement {
    /// What `first`, the client's first message, asks under the `_meta` key `key`.
    ///
    /// # Errors
    ///
    /// In words for the client: the key is there and is not what it should be.
    pub fn in_message(first: &[u8], key: &str) -> Result<Self, String> {
        if !first
            .windows(key.len())
            .any(|window| window == key.as_bytes())
        {
            return Ok(Self::default());
        }
        let Ok(message) = serde_json::from_slice::<Value>(first) else {
            return Ok(Self::default());
        };
        let Some(asked) = message
            .pointer("/params/_meta")
            .and_then(|meta| meta.get(key))
        else {
            return Ok(Self::default());
        };
        let name = |part: &str| -> Result<Option<String>, String> {
            match asked.get(part) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(name)) if !name.is_empty() => Ok(Some(name.clone())),
                Some(_) => Err(format!("{key}: {part} is the name of an environment")),
            }
        };
        let tools = match asked.get("tools") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(names)) => names
                .iter()
                .map(|each| {
                    each.as_str()
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned)
                        .ok_or_else(|| format!("{key}: tools names environments"))
                })
                .collect::<Result<Vec<_>, _>>()?,
            Some(_) => return Err(format!("{key}: tools is a list of environment names")),
        };
        Ok(Self {
            run: name("run")?,
            serve: name("serve")?,
            tools,
        })
    }

    /// Whether the connection uses no environment but where it runs.
    #[must_use]
    pub fn is_plain(&self) -> bool {
        self.serve.is_none() && self.tools.is_empty()
    }
}

/// How an agent takes the MCP servers a session request carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolTransport {
    /// Over HTTP, with headers.
    Http,
    /// As a program it starts, in the shape of ACP `version`.
    Stdio {
        /// The ACP version the agent answered `initialize` in: from 2 the entry says `"type": "stdio"`.
        version: u64,
    },
}

/// What a host gives for one tool server it offers: the entry for the session request's `mcpServers`, and what ends the offer.
#[non_exhaustive]
pub struct ToolOffer {
    /// The server's entry, in the shape the agent takes ([`ToolTransport`]), named as given.
    pub entry: Value,
    /// Dropped when the session ends or never opened: the bearer the entry carries stops working.
    pub guard: Box<dyn Send + Sync>,
}

impl core::fmt::Debug for ToolOffer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ToolOffer")
            .field("entry", &self.entry)
            .finish_non_exhaustive()
    }
}

impl ToolOffer {
    /// The offer `entry`, ended when `guard` is dropped.
    #[must_use]
    pub fn new(entry: Value, guard: Box<dyn Send + Sync>) -> Self {
        Self { entry, guard }
    }
}

/// How the host reaches the tool servers of environments: it serves an [`Access`] where an agent can connect, behind a bearer of its
/// own, and says how to connect.
pub trait ToolHost: Send + Sync {
    /// Serves `access` as the MCP server `name` for the transport `transport`, and answers its entry.
    ///
    /// # Errors
    ///
    /// Why it cannot be served.
    fn offer(
        &self,
        name: &str,
        access: Arc<Access>,
        transport: ToolTransport,
    ) -> Result<ToolOffer, String>;
}

/// What the agent's adapter says of how it does its own work, so the host knows what to take over.
#[derive(Clone)]
#[non_exhaustive]
pub enum AgentTools {
    /// The agent has no file or shell tools of its own that act on the computer it runs on, or it takes its client's `fs/*` and
    /// `terminal/*` calls: serving them is enough.
    Standard,
    /// The agent does its own file and shell work. Its tools are taken over by its hook when they are served from an environment that
    /// is not the computer it runs on.
    Own {
        /// The agent's name, for the words a client reads.
        harness: String,
        /// How its hook is described, when it has one.
        vendor: Option<Arc<dyn HookVendor>>,
        /// The host's own command that runs the hook's forwarder.
        forwarder: Option<Forwarder>,
    },
}

impl core::fmt::Debug for AgentTools {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Standard => f.write_str("Standard"),
            Self::Own { harness, .. } => f
                .debug_struct("Own")
                .field("harness", harness)
                .finish_non_exhaustive(),
        }
    }
}

/// The parts a [`Link`] is made of.
#[non_exhaustive]
pub struct LinkBuilder {
    run: Option<Arc<Env>>,
    serve: Option<Arc<Env>>,
    tools: Vec<Arc<Env>>,
    policy: Arc<dyn CallPolicy>,
    tool_host: Option<Arc<dyn ToolHost>>,
    agent: AgentTools,
    own_work: Option<Arc<OwnWork>>,
    notes: Vec<String>,
}

impl core::fmt::Debug for LinkBuilder {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LinkBuilder").finish_non_exhaustive()
    }
}

impl LinkBuilder {
    /// The environment the agent runs in, when it is not this computer.
    #[must_use]
    pub fn run(mut self, env: Arc<Env>) -> Self {
        self.run = Some(env);
        self
    }

    /// The environment the agent's standard file and terminal tools are served from.
    #[must_use]
    pub fn serve(mut self, env: Arc<Env>) -> Self {
        self.serve = Some(env);
        self
    }

    /// An environment offered as tools, one MCP server; one named twice is offered once.
    #[must_use]
    pub fn tool(mut self, env: Arc<Env>) -> Self {
        if !self.tools.iter().any(|each| each.name() == env.name()) {
            self.tools.push(env);
        }
        self
    }

    /// The host's policy.
    #[must_use]
    pub fn policy(mut self, policy: Arc<dyn CallPolicy>) -> Self {
        self.policy = policy;
        self
    }

    /// How tool servers are reached.
    #[must_use]
    pub fn tool_host(mut self, host: Arc<dyn ToolHost>) -> Self {
        self.tool_host = Some(host);
        self
    }

    /// What the agent does on its own.
    #[must_use]
    pub fn agent(mut self, agent: AgentTools) -> Self {
        self.agent = agent;
        self
    }

    /// A line the briefing ends with, beside the words it has of its own: what the host knows of the session's surroundings that
    /// the environments do not say ([`Link::note`]).
    #[must_use]
    pub fn note(mut self, note: impl Into<String>) -> Self {
        let note = note.into();
        if !self.notes.contains(&note) && self.notes.len() < MAX_NOTES {
            self.notes.push(note);
        }
        self
    }

    /// How to tell, from the name an agent gives itself in `initialize` (`agentInfo.name`), that it does its own file and shell work,
    /// for a connection whose [`AgentTools`] do not say (a program the host started without knowing which agent it is): `known`
    /// answers the agent's name for people when it does. A session request of such an agent is refused when its tools are served
    /// from an environment that is not the computer it runs on and no take-over was made for it, since its commands would run on
    /// this computer.
    #[must_use]
    pub fn own_work(
        mut self,
        known: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.own_work = Some(Arc::new(known));
        self
    }

    /// The link, or `None` when the connection uses nothing but where it runs and says nothing of it.
    ///
    /// An agent that does its own file and shell work has its tools taken over when they are served from an environment that is not
    /// this computer, and is given that environment's tools; one whose adapter says no way to take them over is refused, since its
    /// tools would act on this computer.
    ///
    /// # Errors
    ///
    /// In words for the client: the agent's tools cannot be made to act where they are served from, or tools are asked and the host
    /// serves none.
    pub fn build(self) -> Result<Option<Arc<Link>>, String> {
        let Self {
            run,
            serve,
            mut tools,
            policy,
            tool_host,
            agent,
            own_work,
            notes,
        } = self;
        if run.is_none() && serve.is_none() && tools.is_empty() {
            return Ok(None);
        }
        if !tools.is_empty() && tool_host.is_none() {
            return Err("this host serves no tools for environments".to_owned());
        }
        let served = serve.map(|env| Served::new(env).with_policy(Arc::clone(&policy)));
        // An agent that runs where its tools are served from already acts there, and so does one on this computer when they are
        // served from it.
        let runs_there = |served: &Served| {
            served.env().info().local
                || run
                    .as_ref()
                    .is_some_and(|run| run.name() == served.env().name())
        };
        let own_tools = matches!(agent, AgentTools::Own { .. });
        let takeover_needed = served.as_ref().is_some_and(|served| !runs_there(served));
        let interception = match (&served, &agent) {
            (
                Some(served),
                AgentTools::Own {
                    harness,
                    vendor,
                    forwarder,
                },
            ) if !runs_there(served) => {
                let env = Arc::clone(served.env());
                if let Some(run) = &run {
                    // The hook runs this host's program, which is not where the agent runs.
                    return Err(format!(
                        "{harness} runs in environment {} and does its own file and shell work there, so its tools cannot also be served from environment {}",
                        run.name(),
                        env.name()
                    ));
                }
                let (Some(vendor), Some(forwarder)) = (vendor, forwarder) else {
                    return Err(format!(
                        "{harness} does its own file and shell work and its tools cannot be made to act in environment {}: run it there (\"run\") or offer the environment as tools (\"tools\")",
                        env.name()
                    ));
                };
                let interception = Interception::open(
                    Arc::clone(&env),
                    Arc::clone(vendor),
                    forwarder.clone(),
                    Arc::clone(&policy),
                    &tools,
                )
                .map_err(|error| {
                    format!(
                        "the tools of environment {} cannot be given to this agent: {error}",
                        env.name()
                    )
                })?;
                // What the hook turns the agent's file tools to.
                if !tools.iter().any(|each| each.name() == env.name()) {
                    tools.push(env);
                }
                Some(interception)
            }
            _ => None,
        };
        Ok(Some(Arc::new(Link {
            run,
            served,
            tools,
            tool_host,
            own_tools,
            interception,
            own_work,
            takeover_needed,
            notes: Mutex::new(notes),
            policy,
            plugins_are_hosts: AtomicBool::new(false),
            state: Mutex::new(LinkState::default()),
            queue: Mutex::new(VecDeque::new()),
            held: Mutex::new(None),
            closed: AtomicBool::new(false),
        })))
    }
}

enum Pending {
    Initialize,
    Open {
        offers: Vec<(Arc<Access>, Box<dyn Send + Sync>)>,
    },
}

/// A request of the client's whose answer says something of a session.
enum Asked {
    /// `session/new`, `load` or `resume`: the session it names, none for a new one.
    Session { session: Option<String> },
}

#[derive(Default)]
struct LinkState {
    /// The agent takes MCP servers over HTTP.
    http: bool,
    /// The ACP version the agent answered `initialize` in when it takes stdio servers, else 0.
    stdio: u64,
    pending: HashMap<String, Pending>,
    asked: HashMap<String, Asked>,
    /// The offers of each session, once the agent has opened it.
    offers: HashMap<String, Vec<Box<dyn Send + Sync>>>,
    /// How many session requests of this connection were given the tool servers.
    opened: usize,
    /// The version the agent says it is in `initialize`'s `agentInfo.title`.
    agent_version: Option<String>,
    /// The name for people of an agent that does its own work and was started as a program no take-over was made for.
    unhooked: Option<String>,
    /// The sessions the agent has been told about its environments.
    briefed: BTreeSet<String>,
}

/// One client connection's use of environments.
pub struct Link {
    run: Option<Arc<Env>>,
    served: Option<Served>,
    tools: Vec<Arc<Env>>,
    tool_host: Option<Arc<dyn ToolHost>>,
    /// The agent does its own file and shell work, whatever its client serves.
    own_tools: bool,
    /// The take-over of that work, when its tools are served from an environment.
    interception: Option<Interception>,
    /// How an agent that did not say what it is is found to do its own work.
    own_work: Option<Arc<OwnWork>>,
    /// The tools are served from an environment that is not where the agent runs.
    takeover_needed: bool,
    /// What the host adds to the briefing.
    notes: Mutex<Vec<String>>,
    policy: Arc<dyn CallPolicy>,
    /// The connection has no profile, so every plugin a session request carries is the host's: one the client put there is taken
    /// out, since a plugin's hooks run without asking.
    plugins_are_hosts: AtomicBool,
    state: Mutex<LinkState>,
    /// What the host answers the agent: its calls served from an environment.
    queue: Mutex<VecDeque<Vec<u8>>>,
    /// A prompt that waits for its session's hook to report.
    held: Mutex<Option<Held>>,
    closed: AtomicBool,
}

/// What becomes of a message from the client.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Said {
    /// It goes on to the agent, as it now is.
    On(Vec<u8>),
    /// The host answered it: this goes back to the client, and nothing to the agent.
    Answered(Vec<u8>),
    /// It waits for its session's hook to report that it is in force ([`Link::release`]).
    Held,
}

/// A prompt waiting for its session's hook.
struct Held {
    message: Vec<u8>,
    session: String,
    id: Option<Value>,
    until: Instant,
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// Whether `meta` holds everything `gained` adds: each list's entries, at the same place.
fn holds(meta: &Value, gained: &Value) -> bool {
    match (meta, gained) {
        (Value::Object(meta), Value::Object(gained)) => gained
            .iter()
            .all(|(key, value)| meta.get(key).is_some_and(|held| holds(held, value))),
        (Value::Array(meta), Value::Array(gained)) => gained.iter().all(|each| meta.contains(each)),
        (held, gained) => held == gained,
    }
}

/// Takes out of `meta` every list that `gained` holds at the same place: what the client put where the host's plugins go.
fn without_lists_of(meta: &mut Value, gained: &Value) {
    let (Value::Object(meta), Value::Object(gained)) = (meta, gained) else {
        return;
    };
    for (key, value) in gained {
        match value {
            Value::Array(_) => {
                meta.remove(key);
            }
            Value::Object(_) => {
                if let Some(held) = meta.get_mut(key) {
                    without_lists_of(held, value);
                }
            }
            _ => {}
        }
    }
}

/// Merges `gained` into `meta`: objects key by key, lists by appending what is not there, and a value of the client's kept where a
/// scalar would go.
fn merge_json(meta: &mut Value, gained: &Value) {
    match (meta, gained) {
        (Value::Object(meta), Value::Object(gained)) => {
            for (key, value) in gained {
                match meta.get_mut(key) {
                    Some(held) => merge_json(held, value),
                    None => {
                        meta.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (Value::Array(meta), Value::Array(gained)) => {
            for each in gained {
                if !meta.contains(each) {
                    meta.push(each.clone());
                }
            }
        }
        _ => {}
    }
}

/// The id of a message as the envelope names it; none for one that is neither a number nor a text.
fn rpc_id(id: &Value) -> Option<RpcId> {
    serde_json::from_value(id.clone()).ok()
}

/// `answer` as the bytes of one message; an answer that cannot be written (a number past JSON's) is no answer.
fn written(answer: &Response<Value, Value>) -> Option<Vec<u8>> {
    serde_json::to_vec(answer).ok()
}

fn error_answer(id: Option<&Value>, why: &str) -> Vec<u8> {
    let error = RpcError::new(INVALID_PARAMS, why);
    let answer = match id.and_then(rpc_id) {
        Some(id) => Response::failed(id, error),
        None => Response::unaddressed(error),
    };
    written(&answer).unwrap_or_default()
}

impl core::fmt::Debug for Link {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Link")
            .field("run", &self.run.as_ref().map(|env| env.name().to_owned()))
            .field(
                "served",
                &self
                    .served
                    .as_ref()
                    .map(|served| served.env().name().to_owned()),
            )
            .field(
                "tools",
                &self
                    .tools
                    .iter()
                    .map(|env| env.name().to_owned())
                    .collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

impl Link {
    /// A link being made, with every call allowed until a policy is given.
    #[must_use]
    pub fn builder() -> LinkBuilder {
        LinkBuilder {
            run: None,
            serve: None,
            tools: Vec::new(),
            policy: Arc::new(AllowAll),
            tool_host: None,
            agent: AgentTools::Standard,
            own_work: None,
            notes: Vec::new(),
        }
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Ends every bearer and terminal of the connection.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        {
            let mut state = lock(&self.state);
            state.offers.clear();
            state.pending.clear();
        }
        if let Some(served) = &self.served {
            served.end_all();
        }
    }

    /// Whether the agent's sessions are given a plugin of the host's, which its harness must be started to take.
    #[must_use]
    pub fn gives_plugins(&self) -> bool {
        self.interception.is_some()
    }

    /// The connection has no profile: a plugin in a session request is the host's only.
    pub fn plugins_are_hosts(&self) {
        self.plugins_are_hosts.store(true, Ordering::SeqCst);
    }

    /// The take-over of the agent's tools, when there is one.
    #[must_use]
    pub fn interception(&self) -> Option<&Interception> {
        self.interception.as_ref()
    }

    /// The oldest answer the host has for the agent, for the stream the agent reads.
    #[must_use]
    pub fn next_answer(&self) -> Option<Vec<u8>> {
        lock(&self.queue).pop_front()
    }

    fn remember(&self, id: String, pending: Pending) {
        let mut state = lock(&self.state);
        if state.pending.len() < MAX_PENDING {
            state.pending.insert(id, pending);
        }
    }

    /// The environments the agent has and how each is attached, for what it is told.
    fn attached(&self) -> Vec<(Arc<Env>, Vec<String>)> {
        let mut all: Vec<(Arc<Env>, Vec<String>)> = Vec::new();
        let mut add = |env: &Arc<Env>, way: String| match all
            .iter_mut()
            .find(|(each, _)| each.name() == env.name())
        {
            Some((_, ways)) => ways.push(way),
            None => all.push((Arc::clone(env), vec![way])),
        };
        if let Some(env) = &self.run {
            add(
                env,
                "the agent's program runs here, so its own tools (shell, files) act here"
                    .to_owned(),
            );
        }
        if let Some(served) = &self.served {
            let way = if self.interception.is_some() {
                format!(
                    "the agent's own tools are turned here: each command it runs runs here, starting in this environment's own working folder (so name paths in full or begin with a cd), and its file tools are refused with the way to do the same with the MCP server {}",
                    server_name(served.env().name())
                )
            } else if self.own_tools {
                "the agent's standard file and terminal tools are served from here, and its own work acts on this computer, where this environment is".to_owned()
            } else {
                "the agent's standard file and terminal tools are served from here: files it reads and writes and commands it runs through its client act here".to_owned()
            };
            add(served.env(), way);
        }
        for env in &self.tools {
            add(
                env,
                format!(
                    "offered as tools: the MCP server {} has a tool for each capability below",
                    server_name(env.name())
                ),
            );
        }
        all
    }

    /// Adds a line to what the agent is told of its environments, after the environments' own words: the MCP servers a session
    /// starts by a command, which start on this computer and act here, or what the host knows of how its files are reached. A line
    /// already there is not added again, and past `64` lines none is. It is in the briefing of the sessions whose first prompt
    /// comes after it.
    pub fn note(&self, note: impl Into<String>) {
        let note = note.into();
        let mut notes = lock(&self.notes);
        if !notes.contains(&note) && notes.len() < MAX_NOTES {
            notes.push(note);
        }
    }

    /// What the agent is told of its environments, and then the host's notes, a line each.
    #[must_use]
    pub fn briefing(&self) -> String {
        let mut text = briefing(&self.attached());
        for note in lock(&self.notes).iter() {
            text.push_str(note.trim_end());
            text.push('\n');
        }
        text
    }

    /// A message from the client, after the host's own checks: `initialize` says what the host serves, a session request gets the
    /// environments' servers and the plugin that takes the agent's own tools over, and the first prompt of a session is told what
    /// environments it has.
    pub fn client_said(self: &Arc<Self>, message: Vec<u8>) -> Said {
        // JSON may escape any character, so a message with a backslash is read whatever its bytes say.
        if !(contains(&message, b"session/")
            || contains(&message, b"initialize")
            || message.contains(&b'\\'))
        {
            return Said::On(message);
        }
        let Ok(mut value) = serde_json::from_slice::<Value>(&message) else {
            return Said::On(message);
        };
        self.policy.client_said(&value);
        let Some(method) = value
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return Said::On(message);
        };
        let id = value.get("id").map(Value::to_string);
        let session = value
            .pointer("/params/sessionId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let changed = match (method.as_str(), id) {
            ("initialize", Some(id)) => {
                self.remember(id, Pending::Initialize);
                self.advertise(&mut value)
            }
            ("session/new" | "session/load" | "session/resume", Some(id)) => {
                let taken = match self.take_over(&mut value, &id) {
                    Ok(taken) => taken,
                    Err(why) => return Said::Answered(error_answer(value.get("id"), &why)),
                };
                lock(&self.state)
                    .asked
                    .insert(id.clone(), Asked::Session { session });
                let opened = self.open(&mut value, id);
                taken || opened
            }
            ("session/close", _) => {
                if let Some(session) = session {
                    self.end(&session);
                }
                false
            }
            ("session/prompt", _) => {
                let briefed = self.brief(&mut value);
                if let (Some(interception), Some(session)) = (&self.interception, session)
                    && !interception.started(&session)
                {
                    let message = if briefed {
                        serde_json::to_vec(&value).unwrap_or(message)
                    } else {
                        message
                    };
                    *lock(&self.held) = Some(Held {
                        message,
                        session,
                        id: value.get("id").cloned(),
                        until: Instant::now() + Duration::from_secs(interception.seconds()),
                    });
                    return Said::Held;
                }
                briefed
            }
            _ => false,
        };
        if changed {
            Said::On(serde_json::to_vec(&value).unwrap_or(message))
        } else {
            Said::On(message)
        }
    }

    /// Whether a prompt waits for its session's hook.
    #[must_use]
    pub fn holding(&self) -> bool {
        lock(&self.held).is_some()
    }

    /// The prompt that waited, once its session's hook has reported (it goes on), or once the wait is over (it is refused, since the
    /// session's commands would run on this computer); `None` while it still waits, or when none does.
    #[must_use]
    pub fn release(&self) -> Option<Said> {
        let mut held = lock(&self.held);
        let waiting = held.as_ref()?;
        let started = self
            .interception
            .as_ref()
            .is_some_and(|interception| interception.started(&waiting.session));
        if started {
            return held.take().map(|held| Said::On(held.message));
        }
        if Instant::now() < waiting.until {
            return None;
        }
        let held = held.take()?;
        let why = format!(
            "the hook that runs this session's tools in environment {} did not report that it is in force, so the prompt is not sent: the agent's commands would run on this computer (the agent's hooks may be turned off by a setting or a managed policy)",
            self.served
                .as_ref()
                .map_or("", |served| served.env().name())
        );
        Some(Said::Answered(error_answer(held.id.as_ref(), &why)))
    }

    /// Gives a session request the plugin that takes the agent's own tools over, when they are; whether the request changed.
    ///
    /// # Errors
    ///
    /// Why the plugin cannot be given: the session would run the agent's tools on this computer, so the request is refused.
    fn take_over(&self, value: &mut Value, id: &str) -> Result<bool, String> {
        let on = || {
            self.served
                .as_ref()
                .map_or(String::new(), |served| served.env().name().to_owned())
        };
        if let Some(title) = lock(&self.state).unhooked.clone() {
            return Err(format!(
                "{title} does its own file and shell work, and this connection started it as a program whose tools the host cannot turn to environment {}, so its commands would run on this computer: start it as the agent itself, or run it in the environment",
                on()
            ));
        }
        let Some(interception) = &self.interception else {
            return Ok(false);
        };
        if self.is_closed() {
            return Err("the connection is closing".to_owned());
        }
        let found = lock(&self.state).agent_version.clone();
        if let (Some(found), Some(need)) = (found, interception.min_version())
            && older(&found, need)
        {
            return Err(format!(
                "the agent says it is version {found}, and the hook that runs this session's tools in environment {} is honoured from version {need} on: an older one lets a call whose hook fails or times out run on this computer, so the session is not started. Update the agent's program",
                on()
            ));
        }
        let cwd = value
            .pointer("/params/cwd")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let gained = interception.plugin_for(id, &cwd)?;
        let Some(params) = value.get_mut("params").and_then(Value::as_object_mut) else {
            interception.answered(id, None);
            return Err("a session request with no parameters".to_owned());
        };
        let meta = params.entry("_meta").or_insert_with(|| json!({}));
        if !meta.is_object() {
            *meta = json!({});
        }
        if self.plugins_are_hosts.load(Ordering::SeqCst) {
            without_lists_of(meta, &gained);
        }
        merge_json(meta, &gained);
        // A merge keeps a value of the client's where the host's object or list would go, and the agent would then load no
        // plugin: the request is refused rather than opened without the hook.
        if !holds(meta, &gained) {
            interception.answered(id, None);
            return Err(
                "the request's _meta holds a value where the agent reads the host's plugin, so the hook that runs this session's tools in its environment cannot be given".to_owned(),
            );
        }
        Ok(true)
    }

    /// The session ended: its plugin, the commands it prepared and its bearers end.
    fn end(&self, session: &str) {
        if let Some(interception) = &self.interception {
            interception.closed(session);
        }
        self.policy.session_closed(session);
        let mut state = lock(&self.state);
        state.offers.remove(session);
        state.briefed.remove(session);
    }

    /// Says in `clientCapabilities` what the environment served offers, and nothing the client's own claims add: the host answers.
    fn advertise(&self, value: &mut Value) -> bool {
        let Some(served) = &self.served else {
            return false;
        };
        let Some(params) = value.get_mut("params").and_then(Value::as_object_mut) else {
            return false;
        };
        let capabilities = params
            .entry("clientCapabilities")
            .or_insert_with(|| json!({}));
        let Some(capabilities) = capabilities.as_object_mut() else {
            return false;
        };
        let offered = served.client_capabilities();
        capabilities.insert("fs".to_owned(), offered["fs"].clone());
        capabilities.insert("terminal".to_owned(), offered["terminal"].clone());
        true
    }

    /// Adds a server and its bearer for each environment offered as tools.
    fn open(self: &Arc<Self>, value: &mut Value, id: String) -> bool {
        let Some(host) = &self.tool_host else {
            return false;
        };
        if self.tools.is_empty() || self.is_closed() {
            return false;
        }
        let (http, stdio) = {
            let state = lock(&self.state);
            (state.http, state.stdio)
        };
        if !(http || stdio > 0) {
            return false;
        }
        let opened = lock(&self.state).opened;
        if let Some(env) = self
            .tools
            .iter()
            .find(|env| opened >= env.limits().max_tool_sessions)
        {
            tracing::warn!(
                "environment {} is not given to another session of this connection: max_tool_sessions is {}",
                env.name(),
                env.limits().max_tool_sessions
            );
            return false;
        }
        lock(&self.state).opened += 1;
        let transport = if http {
            ToolTransport::Http
        } else {
            ToolTransport::Stdio { version: stdio }
        };
        let mut entries: Vec<Value> = Vec::new();
        let mut offers: Vec<(Arc<Access>, Box<dyn Send + Sync>)> = Vec::new();
        for env in &self.tools {
            let access = Arc::new(Access::with_policy(
                Arc::clone(env),
                Arc::clone(&self.policy),
            ));
            match host.offer(&server_name(env.name()), Arc::clone(&access), transport) {
                Ok(offer) => {
                    entries.push(offer.entry);
                    offers.push((access, offer.guard));
                }
                // Offers made so far are dropped with `offers`, which ends them.
                Err(_) => return false,
            }
        }
        let Some(servers) = value
            .get_mut("params")
            .and_then(Value::as_object_mut)
            .map(|params| params.entry("mcpServers").or_insert_with(|| json!([])))
            .and_then(Value::as_array_mut)
        else {
            return false;
        };
        servers.retain(|server| {
            server
                .get("name")
                .and_then(Value::as_str)
                .is_none_or(|name| !name.starts_with(SERVER_PREFIX))
        });
        servers.extend(entries);
        self.remember(id, Pending::Open { offers });
        true
    }

    /// Puts what the agent is to know about its environments in front of the first prompt of each session.
    fn brief(&self, value: &mut Value) -> bool {
        let Some(session) = value
            .pointer("/params/sessionId")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return false;
        };
        if !lock(&self.state).briefed.insert(session) {
            return false;
        }
        let text = self.briefing();
        let Some(prompt) = value
            .pointer_mut("/params/prompt")
            .and_then(Value::as_array_mut)
        else {
            return false;
        };
        prompt.insert(0, json!({"type": "text", "text": text}));
        true
    }

    /// A message from the agent, before it goes to the client. Answers a call the host serves and says so by returning `true`: the
    /// message then goes no further.
    pub fn agent_said(self: &Arc<Self>, message: &[u8]) -> bool {
        let marked =
            contains(message, b"current_mode_update") || contains(message, b"config_option_update");
        let calls = self.interception.is_some() && contains(message, b"tool_call");
        if !contains(message, b"id") && !marked && !calls {
            return false;
        }
        let Ok(value) = serde_json::from_slice::<Value>(message) else {
            return false;
        };
        self.policy.agent_said(&value);
        if calls && value.get("method").and_then(Value::as_str) == Some("session/update") {
            self.watch(&value);
        }
        let Some(id) = value.get("id").cloned() else {
            return false;
        };
        if let Some(method) = value.get("method").and_then(Value::as_str) {
            if self.served.is_none() || !serves(method) {
                return false;
            }
            let (method, params) = (
                method.to_owned(),
                value.get("params").cloned().unwrap_or(Value::Null),
            );
            let link = Arc::clone(self);
            // A call may take long (a terminal's wait), and the agent may make others meanwhile: each has its own thread.
            let spawned = std::thread::Builder::new()
                .name("coqui-acp-env-call".to_owned())
                .spawn(move || {
                    let Some(served) = &link.served else { return };
                    let answer = match (served.answer(&method, &params), rpc_id(&id)) {
                        (Ok(result), Some(id)) => Response::ok(id, result),
                        (Err((code, why)), Some(id)) => {
                            Response::failed(id, RpcError::new(code, why))
                        }
                        (Ok(_), None) => return,
                        (Err((code, why)), None) => Response::unaddressed(RpcError::new(code, why)),
                    };
                    if let Some(bytes) = written(&answer) {
                        lock(&link.queue).push_back(bytes);
                    }
                });
            return spawned.is_ok();
        }
        self.answered(&id.to_string(), &value);
        false
    }

    /// What the agent says of its tool calls: one that is done must be one the hook went through, and when it is not the turn is
    /// cancelled, so that nothing more runs on this computer in it. The `session/cancel` reaches the agent through
    /// [`Self::next_answer`].
    fn watch(&self, value: &Value) {
        let (Some(interception), Some(session)) = (
            &self.interception,
            value.pointer("/params/sessionId").and_then(Value::as_str),
        ) else {
            return;
        };
        let Err(why) = interception.saw(session, &value["params"]["update"]) else {
            return;
        };
        tracing::warn!("the turn of session {session} is cancelled: {why}");
        let cancel = Notification::new("session/cancel", json!({"sessionId": session}));
        if let Ok(bytes) = serde_json::to_vec(&cancel) {
            lock(&self.queue).push_back(bytes);
        }
    }

    /// The agent's answer to a request of the client's the host remembered.
    fn answered(&self, id: &str, value: &Value) {
        let (pending, asked) = {
            let mut state = lock(&self.state);
            (state.pending.remove(id), state.asked.remove(id))
        };
        let ok = value.get("result").filter(|_| value.get("error").is_none());
        let opened = match (&asked, ok) {
            (Some(Asked::Session { session }), Some(result)) => result
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| session.clone()),
            _ => None,
        };
        if let Some(interception) = &self.interception
            && matches!(asked, Some(Asked::Session { .. }))
        {
            interception.answered(id, opened.as_deref());
        }
        if let Some(session) = &opened {
            self.policy.session_opened(session);
        }
        match (pending, ok) {
            (Some(Pending::Initialize), Some(result)) => {
                let takes = |capability: Option<&Value>| {
                    capability.is_some_and(|said| said == &json!(true) || said.is_object())
                };
                let version = result
                    .get("protocolVersion")
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                let mut state = lock(&self.state);
                let info = result.get("agentInfo");
                state.agent_version = info
                    .and_then(|info| info.get("title"))
                    .and_then(Value::as_str)
                    .and_then(version_in);
                // An agent that does its own work, started as a program the host did not know to take over.
                state.unhooked = (self.takeover_needed && self.interception.is_none())
                    .then(|| {
                        let known = self.own_work.as_ref()?;
                        known(info?.get("name")?.as_str()?)
                    })
                    .flatten();
                state.http = takes(
                    result
                        .pointer("/agentCapabilities/mcpCapabilities/http")
                        .or_else(|| result.pointer("/capabilities/session/mcp/http")),
                );
                let stdio = version < 2 || takes(result.pointer("/capabilities/session/mcp/stdio"));
                state.stdio = if stdio { version } else { 0 };
            }
            (Some(Pending::Open { offers }), Some(_)) => {
                if let Some(session) = &opened {
                    let mut guards = Vec::new();
                    for (access, guard) in offers {
                        access.opened(session);
                        guards.push(guard);
                    }
                    lock(&self.state)
                        .offers
                        .entry(session.clone())
                        .or_default()
                        .extend(guards);
                }
                // A session the agent did not open has no use for its bearers: `offers` dropped ended them.
            }
            _ => {}
        }
    }
}
