//! An environment offered to an agent as tools: one MCP server for each, `env_<name>`. A server has a tool for each capability its
//! environment declares, so an agent sees what is possible there and nothing else: `exec`, `terminal_*`, `fs_read`, `fs_write`,
//! `edit`, `apply_patch`, `fs_list`, and `call_<name>` for a capability of the environment's own.
//!
//! [`Access`] is what one bearer opens: the tools of one environment for one session. It speaks MCP's `tools/list` and `tools/call`
//! as values and carries no transport: the host serves it over loopback HTTP or a stdio shim and hands the entry the agent connects
//! to through a [`ToolHost`](crate::link::ToolHost). Every call is put to the host's [`CallPolicy`] first.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agentic_host::SpawnSpec;
use agentic_host::environment::State;
use agentic_host::spawner::{ErrorOutput, TerminalSize};
use agentic_host::vocab;
use serde_json::{Value, json};

use crate::env::{Env, Part};
use crate::lock;
use crate::patch;
use crate::policy::{Action, AllowAll, Call, CallPolicy, text_list};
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

fn text_result(text: impl Into<String>, error: bool) -> Value {
    json!({"content": [{"type": "text", "text": text.into()}], "isError": error})
}

fn tool(name: &str, description: &str, properties: &Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": properties, "required": required},
    })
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
    pub fn list(&self) -> Value {
        let info = self.env.info();
        let mut tools: Vec<Value> = Vec::new();
        if info.state != State::Ready {
            return json!({"tools": tools});
        }
        let on = format!("in the environment {}", self.env.name());
        if Part::Exec.declared(&info) {
            tools.push(tool(
                "exec",
                &format!("Runs a program {on} and answers its output and exit status."),
                &json!({
                    "program": {"type": "string"},
                    "args": {"type": "array", "items": {"type": "string"}},
                    "cwd": {"type": "string"},
                }),
                &["program"],
            ));
        }
        if Part::Terminal.declared(&info) {
            tools.push(tool(
                "terminal_open",
                &format!("Opens an interactive terminal {on} and answers its id."),
                &json!({"shell": {"type": "string"}, "cwd": {"type": "string"}}),
                &[],
            ));
            tools.push(tool(
                "terminal_send",
                "Types text into a terminal (end a command with a newline).",
                &json!({"id": {"type": "string"}, "text": {"type": "string"}}),
                &["id", "text"],
            ));
            tools.push(tool(
                "terminal_read",
                "Reads what a terminal wrote since the last read.",
                &json!({"id": {"type": "string"}, "wait_ms": {"type": "integer"}}),
                &["id"],
            ));
            tools.push(tool(
                "terminal_close",
                "Ends a terminal.",
                &json!({"id": {"type": "string"}}),
                &["id"],
            ));
        }
        if Part::Read.declared(&info) {
            tools.push(tool(
                "fs_read",
                &format!("Reads a text file {on}."),
                &json!({"path": {"type": "string"}, "line": {"type": "integer"}, "limit": {"type": "integer"}}),
                &["path"],
            ));
        }
        if Part::Write.declared(&info) {
            tools.push(tool(
                "fs_write",
                &format!("Writes a text file {on}, replacing one there."),
                &json!({"path": {"type": "string"}, "content": {"type": "string"}}),
                &["path", "content"],
            ));
        }
        if Part::Read.declared(&info) && Part::Write.declared(&info) {
            tools.push(tool(
                "edit",
                &format!(
                    "Replaces old_string with new_string in a file {on}, once unless replace_all; the file's other bytes stay as they are."
                ),
                &json!({
                    "path": {"type": "string"},
                    "old_string": {"type": "string"},
                    "new_string": {"type": "string"},
                    "replace_all": {"type": "boolean"},
                }),
                &["path", "old_string", "new_string"],
            ));
            tools.push(tool(
                "apply_patch",
                &format!(
                    "Applies a patch {on}, written from *** Begin Patch to *** End Patch with *** Add File: and *** Update File: sections and @@ hunks of ' ', '-' and '+' lines."
                ),
                &json!({"patch": {"type": "string"}}),
                &["patch"],
            ));
        }
        if Part::List.declared(&info) {
            tools.push(tool(
                "fs_list",
                &format!("Lists a folder {on}."),
                &json!({"path": {"type": "string"}}),
                &["path"],
            ));
        }
        for each in &info.capabilities {
            tools.push(tool(
                &format!("call_{}", each.name.replace('.', "_")),
                each.help
                    .as_deref()
                    .unwrap_or("A capability of this environment's own."),
                &json!({"arguments": {"type": "object"}}),
                &[],
            ));
        }
        json!({"tools": tools})
    }

    /// `tools/call`: the result of the tool `name`. A refusal is a result with `isError`, which names the missing capability.
    #[must_use]
    pub fn call(&self, name: &str, arguments: &Value) -> Value {
        let done = match name {
            "exec" => self.run(arguments),
            "terminal_open" => self.open(arguments),
            "terminal_send" => self.send(arguments),
            "terminal_read" => self.read(arguments),
            "terminal_close" => self.close(arguments),
            "fs_read" => self.touching(arguments, false).and_then(|()| {
                self.exec
                    .answer("fs/read_text_file", arguments)
                    .map(|answer| answer["content"].as_str().unwrap_or_default().to_owned())
                    .map_err(|(_, why)| why)
            }),
            "fs_write" => self.touching(arguments, true).and_then(|()| {
                self.exec
                    .answer("fs/write_text_file", arguments)
                    .map(|_| "written".to_owned())
                    .map_err(|(_, why)| why)
            }),
            "edit" => self.edit(arguments),
            "apply_patch" => self.apply_patch(arguments),
            "fs_list" => self.list_folder(arguments),
            other => match other.strip_prefix("call_") {
                Some(word) => self.passthrough(word, arguments),
                None => Err(format!("this environment has no tool {other}")),
            },
        };
        match done {
            Ok(text) => text_result(text, false),
            Err(why) => text_result(why, true),
        }
    }

    /// Judges the `path` of `arguments` as a read, or as a write when `write`.
    fn touching(&self, arguments: &Value, write: bool) -> Result<(), String> {
        let path = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or("path is text")?;
        self.allowed(if write {
            Action::Write(path)
        } else {
            Action::Read(path)
        })
    }

    /// Replaces text in a file as bytes, so a file that is not UTF-8 keeps every byte the edit does not change.
    fn edit(&self, arguments: &Value) -> Result<String, String> {
        let text = |key: &str| {
            arguments
                .get(key)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{key} is text"))
        };
        let path = text("path")?;
        self.allowed(Action::Read(path))?;
        self.allowed(Action::Write(path))?;
        let (old, new) = (text("old_string")?, text("new_string")?);
        if old.is_empty() {
            return Err("old_string is empty".to_owned());
        }
        let all = arguments
            .get("replace_all")
            .and_then(Value::as_bool)
            .unwrap_or(false);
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
    fn apply_patch(&self, arguments: &Value) -> Result<String, String> {
        let text = arguments
            .get("patch")
            .and_then(Value::as_str)
            .ok_or("patch is text")?;
        let patch = patch::parse(text)?;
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

    fn list_folder(&self, arguments: &Value) -> Result<String, String> {
        let path = arguments
            .get("path")
            .and_then(Value::as_str)
            .ok_or("path is text")?;
        self.allowed(Action::List(path))?;
        let entries = self.env.list(path)?;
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

    fn passthrough(&self, word: &str, arguments: &Value) -> Result<String, String> {
        let info = self.env.info();
        let found = info
            .capabilities
            .iter()
            .find(|each| each.name.replace('.', "_") == word)
            .ok_or_else(|| format!("environment {} has no capability {word}", self.env.name()))?;
        self.allowed(Action::Capability(&found.name))?;
        let arguments = arguments
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        self.env.call(&found.name.clone(), &arguments.to_string())
    }

    fn run(&self, arguments: &Value) -> Result<String, String> {
        let mut request = arguments.clone();
        let program = arguments
            .get("program")
            .and_then(Value::as_str)
            .ok_or("program is text")?
            .to_owned();
        let args = text_list(arguments.get("args"))?;
        self.allowed(Action::run(
            &program,
            &args,
            arguments.get("cwd").and_then(Value::as_str),
        ))?;
        request["command"] = json!(program);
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

    fn open(&self, arguments: &Value) -> Result<String, String> {
        let cwd = arguments.get("cwd").and_then(Value::as_str);
        self.allowed(Action::Terminal { cwd })?;
        let info = self.env.needs(Part::Terminal)?;
        let shell = arguments
            .get("shell")
            .and_then(Value::as_str)
            .map(str::to_owned)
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
                .spawn(spec)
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

    fn shell(&self, arguments: &Value) -> Result<(Remote, Arc<Mutex<Output>>), String> {
        let id = arguments
            .get("id")
            .and_then(Value::as_str)
            .ok_or("id is the text terminal_open answered")?;
        lock(&self.shells)
            .get(id)
            .map(|shell| (shell.process.clone(), Arc::clone(&shell.output)))
            .ok_or_else(|| "no such terminal".to_owned())
    }

    fn send(&self, arguments: &Value) -> Result<String, String> {
        let (process, _) = self.shell(arguments)?;
        let text = arguments
            .get("text")
            .and_then(Value::as_str)
            .ok_or("text is text")?;
        self.allowed(Action::Shell { command: text })?;
        process
            .write(text.as_bytes())
            .map_err(|error| error.to_string())?;
        Ok("sent".to_owned())
    }

    fn read(&self, arguments: &Value) -> Result<String, String> {
        let (_, output) = self.shell(arguments)?;
        let wait = arguments
            .get("wait_ms")
            .and_then(Value::as_u64)
            .unwrap_or(500);
        std::thread::sleep(core::time::Duration::from_millis(wait.min(60_000)));
        let mut held = lock(&output);
        let taken = core::mem::take(&mut held.bytes);
        Ok(String::from_utf8_lossy(&taken).into_owned())
    }

    fn close(&self, arguments: &Value) -> Result<String, String> {
        let (process, _) = self.shell(arguments)?;
        let _ = process.kill();
        if let Some(id) = arguments.get("id").and_then(Value::as_str) {
            lock(&self.shells).remove(id);
        }
        Ok("closed".to_owned())
    }
}
