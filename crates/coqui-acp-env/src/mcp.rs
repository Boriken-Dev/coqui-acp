//! An environment offered to an agent as tools: one MCP server for each, `env_<name>`. A server has a tool for each capability its
//! environment declares, so an agent sees what is possible there and nothing else: `exec`, `terminal_*`, `fs_read`, `fs_write`,
//! `edit`, `apply_patch`, `fs_list`, and `call_<name>` for a capability of the environment's own.
//!
//! [`Access`] is what one bearer opens: the tools of one environment for one session. It speaks MCP's `tools/list` and `tools/call`
//! as values and carries no transport: the host serves it over loopback HTTP or a stdio shim and hands the entry the agent connects
//! to through a [`ToolHost`](crate::link::ToolHost). Every call is put to the host's [`CallPolicy`] first.
//!
//! Each tool takes the arguments of a struct of its own ([`ExecArgs`], [`FsReadArgs`], ...): the schema `tools/list` gives is the
//! struct's, and [`Access::call`] takes the struct, so a caller cannot send what the tool does not take. Only a capability of the
//! environment's own, whose arguments the environment alone knows, takes them as a map ([`CapabilityArgs`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agentic_host::SpawnSpec;
use agentic_host::environment::State;
use agentic_host::spawner::{ErrorOutput, TerminalSize};
use agentic_host::vocab;
use coqui_acp_api::guatiao::value::types::Map;
use coqui_acp_api::guatiao::{FromValue, Schema, ToValue, Value as Data};
use coqui_acp_api::jsonrpc::Carried;
use coqui_acp_api::mcp::{ToolCall, ToolInfo, ToolList, ToolResult};
use serde_json::json;

use crate::env::{Env, Part};
use crate::lock;
use crate::patch;
use crate::policy::{Action, AllowAll, Call, CallPolicy};
use crate::remote::Remote;
use crate::served::{Output, Served, collect};

/// The prefix of an environment's MCP server's name.
pub const SERVER_PREFIX: &str = "env_";

/// The name of the MCP server for the environment `name`: MCP names are words, so anything else becomes `_`.
#[must_use]
pub fn server_name(name: &str) -> String {
    let word: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{SERVER_PREFIX}{word}")
}

/// What one bearer opens: the tools of one environment, for one session of a connection.
pub struct Access {
    env: Arc<Env>,
    exec: Served,
    shells: Mutex<BTreeMap<String, Shell>>,
    next: AtomicU64,
    calls: AtomicUsize,
    policy: Arc<dyn CallPolicy>,
    /// The session the bearer was given to, once the agent has opened it.
    session: Mutex<Option<String>>,
}

impl core::fmt::Debug for Access {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Access")
            .field("env", &self.env.name())
            .finish_non_exhaustive()
    }
}

struct Shell {
    process: Remote,
    output: Arc<Mutex<Output>>,
}

impl Drop for Access {
    fn drop(&mut self) {
        for shell in lock(&self.shells).values() {
            let _ = shell.process.kill();
        }
        self.exec.end_all();
    }
}

/// What `exec` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct ExecArgs {
    /// The program to run.
    pub program: String,
    /// Its arguments.
    #[map(default)]
    pub args: Vec<String>,
    /// The folder to run it in.
    pub cwd: Option<String>,
}

/// What `terminal_open` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct TerminalOpenArgs {
    /// The shell to start; the environment's own when none.
    pub shell: Option<String>,
    /// The folder to start it in.
    pub cwd: Option<String>,
}

/// What `terminal_send` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct TerminalSendArgs {
    /// The id `terminal_open` answered.
    pub id: String,
    /// What to type; a command ends with a newline.
    pub text: String,
}

/// What `terminal_read` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct TerminalReadArgs {
    /// The id `terminal_open` answered.
    pub id: String,
    /// How long to wait for output before reading, in milliseconds (500; at most 60000).
    pub wait_ms: Option<u64>,
}

/// What `terminal_close` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct TerminalCloseArgs {
    /// The id `terminal_open` answered.
    pub id: String,
}

/// What `fs_read` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct FsReadArgs {
    /// The file.
    pub path: String,
    /// The first line to read, from 1.
    pub line: Option<u64>,
    /// How many lines to read.
    pub limit: Option<u64>,
}

/// What `fs_write` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct FsWriteArgs {
    /// The file.
    pub path: String,
    /// What it will hold.
    pub content: String,
}

/// What `edit` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct EditArgs {
    /// The file.
    pub path: String,
    /// The text to replace.
    pub old_string: String,
    /// What takes its place.
    pub new_string: String,
    /// Replace every occurrence, not only a single one.
    #[map(default)]
    pub replace_all: bool,
}

/// What `apply_patch` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct ApplyPatchArgs {
    /// The patch, from `*** Begin Patch` to `*** End Patch`.
    pub patch: String,
}

/// What `fs_list` takes.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq, Eq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct FsListArgs {
    /// The folder.
    pub path: String,
}

/// What a `call_NAME` tool takes: the arguments of the environment's own capability, whose shape only the environment knows.
#[derive(ToValue, FromValue, Schema, Debug, Clone, Default, PartialEq)]
#[map(crate = ::coqui_acp_api::guatiao)]
pub struct CapabilityArgs {
    /// The capability's arguments.
    pub arguments: Option<Map>,
}

fn tool_for<A: Schema>(tools: &mut Vec<ToolInfo>, name: &str, description: &str) {
    match ToolInfo::taking::<A>(name, description) {
        Ok(tool) => tools.push(tool),
        Err(why) => {
            tracing::error!("the tool {name} has no input schema and is not offered: {why}")
        }
    }
}

impl Access {
    /// The tools of `env`, every call allowed.
    #[must_use]
    pub fn new(env: Arc<Env>) -> Self {
        Self::with_policy(env, Arc::new(AllowAll))
    }

    /// The tools of `env`, each call put to `policy` first.
    #[must_use]
    pub fn with_policy(env: Arc<Env>, policy: Arc<dyn CallPolicy>) -> Self {
        Self {
            exec: Served::new(Arc::clone(&env)),
            env,
            shells: Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(1),
            calls: AtomicUsize::new(0),
            policy,
            session: Mutex::new(None),
        }
    }

    /// How many calls are being answered now, for a transport that bounds them.
    #[must_use]
    pub const fn calls(&self) -> &AtomicUsize {
        &self.calls
    }

    /// The environment these tools act in.
    #[must_use]
    pub fn env(&self) -> &Arc<Env> {
        &self.env
    }

    /// Binds the bearer to the session it was given to.
    pub fn opened(&self, session: &str) {
        *lock(&self.session) = Some(session.to_owned());
    }

    /// Whether `action` may go ahead: what the host's policy says of it.
    fn allowed(&self, action: Action<'_>) -> Result<(), String> {
        let session = lock(&self.session).clone();
        let info = self.env.info();
        self.policy
            .judge(&Call::new(self.env.name(), &info, action).session(session.as_deref()))
    }

    /// `tools/list`: a tool for each capability the environment declares now.
    #[must_use]
    pub fn list(&self) -> ToolList {
        let info = self.env.info();
        let mut tools: Vec<ToolInfo> = Vec::new();
        if info.state != State::Ready {
            return ToolList::new(tools);
        }
        let on = format!("in the environment {}", self.env.name());
        if Part::Exec.declared(&info) {
            tool_for::<ExecArgs>(
                &mut tools,
                "exec",
                &format!("Runs a program {on} and answers its output and exit status."),
            );
        }
        if Part::Terminal.declared(&info) {
            tool_for::<TerminalOpenArgs>(
                &mut tools,
                "terminal_open",
                &format!("Opens an interactive terminal {on} and answers its id."),
            );
            tool_for::<TerminalSendArgs>(
                &mut tools,
                "terminal_send",
                "Types text into a terminal (end a command with a newline).",
            );
            tool_for::<TerminalReadArgs>(
                &mut tools,
                "terminal_read",
                "Reads what a terminal wrote since the last read.",
            );
            tool_for::<TerminalCloseArgs>(&mut tools, "terminal_close", "Ends a terminal.");
        }
        if Part::Read.declared(&info) {
            tool_for::<FsReadArgs>(&mut tools, "fs_read", &format!("Reads a text file {on}."));
        }
        if Part::Write.declared(&info) {
            tool_for::<FsWriteArgs>(
                &mut tools,
                "fs_write",
                &format!("Writes a text file {on}, replacing one there."),
            );
        }
        if Part::Read.declared(&info) && Part::Write.declared(&info) {
            tool_for::<EditArgs>(
                &mut tools,
                "edit",
                &format!(
                    "Replaces old_string with new_string in a file {on}, once unless replace_all; the file's other bytes stay as they are."
                ),
            );
            tool_for::<ApplyPatchArgs>(
                &mut tools,
                "apply_patch",
                &format!(
                    "Applies a patch {on}, written from *** Begin Patch to *** End Patch with *** Add File: and *** Update File: sections and @@ hunks of ' ', '-' and '+' lines."
                ),
            );
        }
        if Part::List.declared(&info) {
            tool_for::<FsListArgs>(&mut tools, "fs_list", &format!("Lists a folder {on}."));
        }
        for each in &info.capabilities {
            tool_for::<CapabilityArgs>(
                &mut tools,
                &format!("call_{}", each.name.replace('.', "_")),
                each.help
                    .as_deref()
                    .unwrap_or("A capability of this environment's own."),
            );
        }
        ToolList::new(tools)
    }

    /// `tools/call` of the tool `tool` with `arguments`, the struct that tool takes ([`ExecArgs`] for `exec`, ...). A refusal is a result
    /// with `is_error`, which names the missing capability.
    #[must_use]
    pub fn call<A: ToValue>(&self, tool: &str, arguments: &A) -> ToolResult {
        match ToolCall::new(tool, arguments) {
            Ok(call) => self.answer(&call),
            Err(why) => ToolResult::refused(format!("the arguments of {tool}: {why}")),
        }
    }

    /// `tools/call` as a transport carries it: the call read off the wire. Arguments that are not what the tool takes are a refusal
    /// that names the member.
    #[must_use]
    pub fn answer(&self, call: &ToolCall) -> ToolResult {
        let done = match call.name.as_str() {
            "exec" => call.arguments().and_then(|args| self.run(&args)),
            "terminal_open" => call.arguments().and_then(|args| self.open(&args)),
            "terminal_send" => call.arguments().and_then(|args| self.send(&args)),
            "terminal_read" => call.arguments().and_then(|args| self.read(&args)),
            "terminal_close" => call.arguments().and_then(|args| self.close(&args)),
            "fs_read" => call.arguments().and_then(|args| self.read_file(&args)),
            "fs_write" => call.arguments().and_then(|args| self.write_file(&args)),
            "edit" => call.arguments().and_then(|args| self.edit(&args)),
            "apply_patch" => call.arguments().and_then(|args| self.apply_patch(&args)),
            "fs_list" => call.arguments().and_then(|args| self.list_folder(&args)),
            other => match other.strip_prefix("call_") {
                Some(word) => call
                    .arguments()
                    .and_then(|args| self.passthrough(word, &args)),
                None => Err(format!("this environment has no tool {other}")),
            },
        };
        match done {
            Ok(text) => ToolResult::text(text),
            Err(why) => ToolResult::refused(why),
        }
    }

    fn read_file(&self, args: &FsReadArgs) -> Result<String, String> {
        self.allowed(Action::Read(&args.path))?;
        self.exec
            .answer(
                "fs/read_text_file",
                &json!({"path": args.path, "line": args.line, "limit": args.limit}),
            )
            .map(|answer| answer["content"].as_str().unwrap_or_default().to_owned())
            .map_err(|(_, why)| why)
    }

    fn write_file(&self, args: &FsWriteArgs) -> Result<String, String> {
        self.allowed(Action::Write(&args.path))?;
        self.exec
            .answer(
                "fs/write_text_file",
                &json!({"path": args.path, "content": args.content}),
            )
            .map(|_| "written".to_owned())
            .map_err(|(_, why)| why)
    }

    /// Replaces text in a file as bytes, so a file that is not UTF-8 keeps every byte the edit does not change.
    fn edit(&self, args: &EditArgs) -> Result<String, String> {
        let path = args.path.as_str();
        self.allowed(Action::Read(path))?;
        self.allowed(Action::Write(path))?;
        let (old, new, all) = (&args.old_string, &args.new_string, args.replace_all);
        if old.is_empty() {
            return Err("old_string is empty".to_owned());
        }
        let bytes = self.env.read(path)?;
        let count = patch::count(&bytes, old.as_bytes());
        match count {
            0 => return Err(format!("old_string is not in {path}")),
            n if n > 1 && !all => {
                return Err(format!(
                    "old_string is in {path} {n} times: give more of the text around it, or set replace_all"
                ));
            }
            _ => {}
        }
        let changed = patch::replace(
            &bytes,
            old.as_bytes(),
            new.as_bytes(),
            all,
            self.env.limits().message_bytes,
        )?;
        self.env.write(path, &changed)?;
        Ok(if count == 1 {
            format!("{path}: replaced once")
        } else {
            format!("{path}: replaced {count} times")
        })
    }

    /// Applies a patch through the environment's own reads and writes; every file it names is judged before any is written.
    fn apply_patch(&self, args: &ApplyPatchArgs) -> Result<String, String> {
        let patch = patch::parse(&args.patch)?;
        for path in patch.paths() {
            self.allowed(Action::Write(path))?;
        }
        let written = patch.apply(
            |path| {
                self.allowed(Action::Read(path))?;
                self.env.read(path).map(Some)
            },
            |path, bytes| self.env.write(path, &bytes),
        )?;
        Ok(written
            .iter()
            .map(|path| format!("written {path}"))
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn list_folder(&self, args: &FsListArgs) -> Result<String, String> {
        self.allowed(Action::List(&args.path))?;
        let entries = self.env.list(&args.path)?;
        Ok(entries
            .iter()
            .map(|entry| {
                match &entry.stat {
                    Some(stat) if stat.kind == vocab::file_kind::DIR => format!("{}/", entry.name),
                    Some(stat) => format!("{} {}", entry.name, stat.size),
                    // A source that lists no stats names what is there and no more.
                    None => entry.name.clone(),
                }
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn passthrough(&self, word: &str, args: &CapabilityArgs) -> Result<String, String> {
        let info = self.env.info();
        let found = info
            .capabilities
            .iter()
            .find(|each| each.name.replace('.', "_") == word)
            .ok_or_else(|| format!("environment {} has no capability {word}", self.env.name()))?;
        self.allowed(Action::Capability(&found.name))?;
        let arguments = Carried::new(Data::from(args.arguments.clone().unwrap_or_default()));
        let arguments = serde_json::to_string(&arguments).map_err(|why| why.to_string())?;
        self.env.call(&found.name.clone(), &arguments)
    }

    fn run(&self, args: &ExecArgs) -> Result<String, String> {
        self.allowed(Action::run(&args.program, &args.args, args.cwd.as_deref()))?;
        let request = json!({"command": args.program, "args": args.args, "cwd": args.cwd});
        let created = self
            .exec
            .answer("terminal/create", &request)
            .map_err(|(_, why)| why)?;
        let id = created["terminalId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let by = json!({"terminalId": id});
        let finished = {
            let exec = &self.exec;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let _ = tx.send(exec.answer("terminal/wait_for_exit", &by));
                });
                let limit = self.env.limits().exec_seconds;
                let waited = if limit == 0 {
                    rx.recv().map_err(|_| ())
                } else {
                    rx.recv_timeout(core::time::Duration::from_secs(limit))
                        .map_err(|_| ())
                };
                match waited {
                    Ok(done) => done,
                    Err(()) => {
                        let _ = exec.answer("terminal/kill", &by);
                        let _ = rx.recv();
                        Err((
                            -32000,
                            format!(
                                "the program ran longer than {limit} seconds, the exec_seconds of environment {}, and was ended",
                                self.env.name()
                            ),
                        ))
                    }
                }
            })
        };
        let output = self.exec.answer("terminal/output", &by);
        let _ = self.exec.answer("terminal/release", &by);
        let exit = finished.map_err(|(_, why)| why)?;
        let output = output.map_err(|(_, why)| why)?;
        Ok(format!(
            "exit: {}\n{}",
            exit["exitCode"]
                .as_i64()
                .map(|code| code.to_string())
                .or_else(|| exit["signal"]
                    .as_i64()
                    .map(|signal| format!("signal {signal}")))
                .unwrap_or_else(|| "unknown".to_owned()),
            output["output"].as_str().unwrap_or_default()
        ))
    }

    fn open(&self, args: &TerminalOpenArgs) -> Result<String, String> {
        let cwd = args.cwd.as_deref();
        self.allowed(Action::Terminal { cwd })?;
        let info = self.env.needs(Part::Terminal)?;
        let shell = args
            .shell
            .clone()
            .or_else(|| info.shells.first().cloned())
            .unwrap_or_else(|| {
                if info.os == "windows" {
                    "cmd.exe"
                } else {
                    "/bin/sh"
                }
                .to_owned()
            });
        let mut spec = SpawnSpec::new(shell).terminal(TerminalSize::new(40, 120));
        if let Some(cwd) = cwd {
            spec = spec.cwd(cwd);
        }
        spec = spec.error_output(ErrorOutput::Merged);
        let spawner = self.env.terminal_spawner()?;
        let process = Remote::new(
            spawner
                .spawn(self.env.given(spec))
                .map_err(|error| format!("environment {}: {error}", self.env.name()))?,
        );
        let output = Arc::new(Mutex::new(Output::default()));
        let keep = self.env.limits().scrollback_bytes;
        let (reader, kept) = (process.output(), Arc::clone(&output));
        let done = Arc::new(AtomicBool::new(false));
        std::thread::Builder::new()
            .name("coqui-acp-env-shell".to_owned())
            .spawn(move || collect(reader, &kept, keep, &done))
            .map_err(|error| error.to_string())?;
        let id = format!("shell-{}", self.next.fetch_add(1, Ordering::SeqCst));
        lock(&self.shells).insert(id.clone(), Shell { process, output });
        Ok(id)
    }

    fn shell(&self, id: &str) -> Result<(Remote, Arc<Mutex<Output>>), String> {
        lock(&self.shells)
            .get(id)
            .map(|shell| (shell.process.clone(), Arc::clone(&shell.output)))
            .ok_or_else(|| "no such terminal".to_owned())
    }

    fn send(&self, args: &TerminalSendArgs) -> Result<String, String> {
        let (process, _) = self.shell(&args.id)?;
        self.allowed(Action::Shell {
            command: &args.text,
        })?;
        process
            .write(args.text.as_bytes())
            .map_err(|error| error.to_string())?;
        Ok("sent".to_owned())
    }

    fn read(&self, args: &TerminalReadArgs) -> Result<String, String> {
        let (_, output) = self.shell(&args.id)?;
        let wait = args.wait_ms.unwrap_or(500);
        std::thread::sleep(core::time::Duration::from_millis(wait.min(60_000)));
        let mut held = lock(&output);
        let taken = core::mem::take(&mut held.bytes);
        Ok(String::from_utf8_lossy(&taken).into_owned())
    }

    fn close(&self, args: &TerminalCloseArgs) -> Result<String, String> {
        let (process, _) = self.shell(&args.id)?;
        let _ = process.kill();
        lock(&self.shells).remove(&args.id);
        Ok("closed".to_owned())
    }
}
