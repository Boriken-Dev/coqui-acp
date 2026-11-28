//! What the tests share: the stand-in environment, a stand-in agent's hook description shaped like a real one's, a policy that records
//! what it is asked, and a channel that two ends of a test talk over.

#![allow(dead_code, reason = "each test file uses some of these")]
#![allow(
    clippy::std_instead_of_core,
    clippy::std_instead_of_alloc,
    reason = "tests name what they use from std"
)]

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use coqui_acp_env::hook::{
    DeliveredFile, HookTool, HookVendor, HooksDelivery, HooksRequest, ModeWord, PLUGIN_PATH,
    ShellFamily, ToolHook,
};
use coqui_acp_env::policy::{Action, Call, CallPolicy};
use coqui_acp_env::testing::MemoryEnvironment;
use coqui_acp_env::{Env, Limits};
use coqui_transport::{Channel, Failure};
use serde_json::{Value, json};

/// A stand-in environment called `name`, and a handle on what reached it.
pub fn environment(
    name: &str,
    build: impl FnOnce(MemoryEnvironment) -> MemoryEnvironment,
) -> (Arc<Env>, Arc<MemoryEnvironment>) {
    let memory = Arc::new(build(MemoryEnvironment::new()));
    let env = Arc::new(Env::new(name, memory.clone()).with_limits(Limits::default()));
    (env, memory)
}

/// A hook description shaped like a real agent's: a payload with the tool's name and input at two pointers, the agent's own words for
/// its modes, and an answer that carries a reason or a rewritten input.
pub struct StandInVendor;

impl HookVendor for StandInVendor {
    fn tool_hook(&self) -> ToolHook {
        let rewrite =
            json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "updatedInput": {}}});
        let deny = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": ""}});
        let mut hook = ToolHook::new(
            vec![
                HookTool::shell("Bash", "command", ShellFamily::Bash),
                HookTool::shell("PowerShell", "command", ShellFamily::Powershell),
                HookTool::background("Monitor", "command", ShellFamily::Bash),
                HookTool::files("Read"),
                HookTool::files("Write"),
                HookTool::files("Edit"),
                HookTool::passes("TodoWrite"),
            ],
            ("/tool_name", "/tool_input"),
            (
                deny.to_string(),
                "/hookSpecificOutput/permissionDecisionReason",
            ),
            (rewrite.to_string(), "/hookSpecificOutput/updatedInput"),
        );
        let ask = json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "ask", "permissionDecisionReason": ""}});
        hook.ask = Some(ask.to_string());
        hook.ask_reason_at = Some("/hookSpecificOutput/permissionDecisionReason".to_owned());
        // A variable every test process has: the forwarder runs in this process, whose environment is the "agent's".
        hook.home_variable = Some("CARGO_MANIFEST_DIR".to_owned());
        hook.call_name_at = Some("/standIn/toolName".to_owned());
        hook.min_version = Some("2.1.295".to_owned());
        hook.mcp_prefix = Some("mcp__".to_owned());
        hook.mcp_separator = Some("__".to_owned());
        hook.pass_prefixes = vec!["mcp__".to_owned()];
        hook.mode_at = Some("/permission_mode".to_owned());
        hook.modes = [
            ("default", "manual"),
            ("plan", "plan"),
            ("bypassPermissions", "bypass"),
        ]
        .into_iter()
        .map(|(word, mode)| ModeWord::new(word, mode))
        .collect();
        hook
    }

    fn hooks_delivery(&self, request: &HooksRequest) -> Option<HooksDelivery> {
        let commands: Vec<Value> = request
            .commands
            .iter()
            .map(|each| json!(each.command))
            .collect();
        Some(HooksDelivery::new(
            vec![DeliveredFile::new(
                "hooks/hooks.json",
                json!({"commands": commands}).to_string(),
            )],
            "",
            json!({"standIn": {"plugins": [{"type": "local", "path": PLUGIN_PATH}]}}),
        ))
    }
}

/// A policy that records every call it is asked, refuses the ones `refuse` names, and records the traffic it follows.
#[derive(Default)]
pub struct Recorder {
    pub seen: Mutex<Vec<String>>,
    pub modes: Mutex<Vec<String>>,
    pub opened: Mutex<Vec<String>>,
    pub closed: Mutex<Vec<String>>,
    pub heard: Mutex<Vec<String>>,
    pub refuse: Mutex<Vec<String>>,
}

impl Recorder {
    pub fn refusing(words: &[&str]) -> Arc<Self> {
        let recorder = Self::default();
        *recorder.refuse.lock().expect("lock") =
            words.iter().map(|word| (*word).to_owned()).collect();
        Arc::new(recorder)
    }

    pub fn seen(&self) -> Vec<String> {
        self.seen.lock().expect("lock").clone()
    }
}

pub fn describe(action: &Action<'_>) -> String {
    match action {
        Action::Read(path) => format!("read {path}"),
        Action::Write(path) => format!("write {path}"),
        Action::List(path) => format!("list {path}"),
        Action::Run {
            program,
            args,
            cwd,
            script,
        } => {
            let mut line = format!("run {program}");
            for arg in *args {
                line.push(' ');
                line.push_str(arg);
            }
            if let Some(script) = script {
                line.push_str(&format!(" [script {script}]"));
            }
            format!("{line} in {}", cwd.unwrap_or("-"))
        }
        Action::Shell { command } => format!("shell {command}"),
        Action::Terminal { cwd } => format!("terminal in {}", cwd.unwrap_or("-")),
        Action::Capability(name) => format!("capability {name}"),
        _ => "other".to_owned(),
    }
}

impl CallPolicy for Recorder {
    fn judge(&self, call: &Call<'_>) -> Result<(), String> {
        let line = describe(&call.action);
        self.seen.lock().expect("lock").push(format!(
            "{line} [{}{}]",
            call.session.unwrap_or("-"),
            call.agent_mode
                .map(|mode| format!(" {mode}"))
                .unwrap_or_default()
        ));
        if self
            .refuse
            .lock()
            .expect("lock")
            .iter()
            .any(|word| line.contains(word.as_str()))
        {
            return Err(format!("the policy refuses {line}"));
        }
        Ok(())
    }

    fn session_opened(&self, session: &str) {
        self.opened.lock().expect("lock").push(session.to_owned());
    }

    fn session_closed(&self, session: &str) {
        self.closed.lock().expect("lock").push(session.to_owned());
    }

    fn client_said(&self, message: &Value) {
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            self.heard
                .lock()
                .expect("lock")
                .push(format!("client {method}"));
        }
    }

    fn agent_said(&self, message: &Value) {
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            self.heard
                .lock()
                .expect("lock")
                .push(format!("agent {method}"));
        }
    }
}

/// One end of an in-memory channel of messages.
pub struct End {
    tx: Mutex<Option<Sender<Vec<u8>>>>,
    rx: Mutex<Receiver<Vec<u8>>>,
}

/// The two ends of an in-memory channel: what one sends the other receives.
pub fn pair() -> (End, End) {
    let (a_tx, a_rx) = channel();
    let (b_tx, b_rx) = channel();
    (
        End {
            tx: Mutex::new(Some(a_tx)),
            rx: Mutex::new(b_rx),
        },
        End {
            tx: Mutex::new(Some(b_tx)),
            rx: Mutex::new(a_rx),
        },
    )
}

impl End {
    /// The next message as JSON, within a few seconds.
    pub fn next(&self) -> Value {
        let bytes = self
            .receive(Some(Duration::from_secs(10)))
            .expect("a message in time")
            .expect("not closed");
        serde_json::from_slice(&bytes).expect("JSON")
    }

    pub fn say(&self, value: &Value) {
        self.send(value.to_string().as_bytes()).expect("sent");
    }

    /// Whether nothing more arrives within `wait`.
    pub fn quiet(&self, wait: Duration) -> bool {
        matches!(self.receive(Some(wait)), Err(Failure::Timeout))
    }
}

impl Channel for End {
    fn send(&self, message: &[u8]) -> Result<(), Failure> {
        let tx = self.tx.lock().expect("lock");
        tx.as_ref()
            .ok_or(Failure::Cancelled)?
            .send(message.to_vec())
            .map_err(|_| Failure::Cancelled)
    }

    fn receive(&self, timeout: Option<Duration>) -> Result<Option<Vec<u8>>, Failure> {
        let rx = self.rx.lock().expect("lock");
        match timeout {
            Some(timeout) => match rx.recv_timeout(timeout) {
                Ok(message) => Ok(Some(message)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(Failure::Timeout),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Ok(None),
            },
            None => Ok(rx.recv().ok()),
        }
    }

    fn close(&self) {
        self.tx.lock().expect("lock").take();
    }
}
