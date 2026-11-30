//! How Codex's own tools are turned to an environment: the **take-over**, a `PreToolUse` hook given to the app server by flag.
//!
//! Codex's `exec_command` reaches its hook as the tool `Bash` with the command at `tool_input.command`; `apply_patch` as
//! `apply_patch` with the patch at `tool_input.command`; the tools of an MCP server as `mcp__SERVER__TOOL`. A shell command is
//! rewritten to run the host's forwarder, and answered with `allow` and the new input: Codex needs the decision to take the input,
//! and an `allow` does not grant (under `untrusted` the person is still asked, and the rewritten command is what they are shown).
//! `apply_patch` is refused with the way to the same through the environment's MCP tools, and every tool not listed is refused.
//!
//! Codex runs a hook that fails to start, times out or exits with any status but 2 as if it had said nothing, so the command ends in
//! `exit 2` and a reason on standard error on any failure, and the forwarder answers well inside the hook's own timeout. A hook
//! needs its line in the home's `config.toml` to run at all ([`crate::trust`]); the adapter writes it and checks that Codex lists
//! the hook as trusted before it answers a session request, which is what tells the host the hook is in force
//! ([`ToolHook::started_by_answer`]).

use coqui_acp_env::hook::{
    DeliveredFile, HookKind, HookTool, HookVendor, HooksDelivery, HooksRequest, ModeWord,
    PLUGIN_PATH, ShellFamily, ToolHook,
};
use serde_json::{Value, json};

/// The variable that names the folder holding the session's channel file. The hook's command reads it, so the command is the same
/// for every session of one program and one hash serves them all.
pub const CHANNEL_VARIABLE: &str = "COQUI_ACP_HOOK_DIR";

/// The key of a session request's `_meta` that holds the hook and its variable.
pub const META_KEY: &str = "codex";

/// The Codex version whose hook answers this describes (measured on it).
pub const FIRST_VERSION: &str = "0.166.0";

/// The beginning of the name of every tool of an MCP server the session was given.
const MCP_PREFIX: &str = "mcp__";

/// What stands between an MCP server's name and its tool's in Codex's name for the tool.
const MCP_SEPARATOR: &str = "__";

/// The file of a session's folder that holds the channel.
const CHANNEL_FILE: &str = "channel.json";

/// Why the hook refused a call when its forwarder did not answer well.
const NOT_ANSWERED: &str = "the host did not answer the hook that runs this session's tools in its environment; nothing ran on this computer";

/// Codex's hooks, described for the take-over.
#[derive(Debug, Default, Clone, Copy)]
pub struct CodexHooks;

impl CodexHooks {
    /// Codex's `PreToolUse` payload, read and answered.
    #[must_use]
    pub fn hook() -> ToolHook {
        let rewrite = json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "allow",
            "updatedInput": {},
        }});
        let deny = json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "",
        }});
        let shell = if cfg!(windows) {
            ShellFamily::Powershell
        } else {
            ShellFamily::Bash
        };
        let mut hook = ToolHook::new(
            vec![
                HookTool::shell("Bash", "command", shell),
                HookTool::files("apply_patch"),
            ],
            ("/tool_name", "/tool_input"),
            (
                deny.to_string(),
                "/hookSpecificOutput/permissionDecisionReason",
            ),
            (rewrite.to_string(), "/hookSpecificOutput/updatedInput"),
        );
        hook.mcp_prefix = Some(MCP_PREFIX.to_owned());
        hook.mcp_separator = Some(MCP_SEPARATOR.to_owned());
        hook.pass_prefixes = vec![MCP_PREFIX.to_owned()];
        hook.mode_at = Some("/permission_mode".to_owned());
        hook.modes = [
            ("default", "manual"),
            ("acceptEdits", "accept_edits"),
            ("plan", "plan"),
            ("bypassPermissions", "bypass"),
            ("dontAsk", "dont_ask"),
        ]
        .into_iter()
        .map(|(word, mode)| ModeWord::new(word, mode))
        .collect();
        hook.min_version = Some(FIRST_VERSION.to_owned());
        hook.started_by_answer = true;
        hook
    }

    /// The hook as a session request's `_meta`: `codex.hooks.PreToolUse`, one group holding one command (for a POSIX shell, and
    /// for PowerShell on Windows), and `codex.env`, the one variable the command reads, set to the session's folder.
    ///
    /// The command is the request's `PreTool` command with the path of the channel file replaced by the variable, so it does not
    /// change from one session to the next. `None` when the request has no such command or it is not one this can rewrite.
    #[must_use]
    pub fn delivery(request: &HooksRequest) -> Option<HooksDelivery> {
        let command = request
            .commands
            .iter()
            .find(|each| each.kind == HookKind::PreTool)?
            .command
            .as_str();
        let (head, tail) = split_channel(command)?;
        let posix = format!("{head}\"${{{CHANNEL_VARIABLE}}}/{CHANNEL_FILE}\"{tail}");
        let windows = format!("{head}\"$env:{CHANNEL_VARIABLE}/{CHANNEL_FILE}\"{tail}");
        let handler = json!({
            "type": "command",
            "command": format!(
                "{posix} || {{ echo \"{NOT_ANSWERED}\" >&2; exit 2; }}"
            ),
            "commandWindows": format!(
                "try {{ & {windows}; $code = $LASTEXITCODE }} catch {{ $code = 1 }}; if ($code -ne 0) {{ [Console]::Error.WriteLine('{NOT_ANSWERED}'); exit 2 }}"
            ),
            "timeout": request.timeout_seconds.saturating_add(5),
        });
        let meta = json!({META_KEY: {
            "hooks": {"PreToolUse": [{"hooks": [handler]}]},
            "env": {CHANNEL_VARIABLE: PLUGIN_PATH},
        }});
        Some(HooksDelivery::new(Vec::<DeliveredFile>::new(), "", meta))
    }
}

/// `COMMAND` split around the channel's path: what comes up to and including `--channel `, and what follows the quoted path. `None`
/// when the path is not the session folder's `channel.json` in the form the forwarder writes.
fn split_channel(command: &str) -> Option<(&str, &str)> {
    const FLAG: &str = "--channel \"";
    let from = command.find(FLAG)? + FLAG.len();
    let length = command[from..].find('"')?;
    let path = &command[from..from + length];
    let folder = path.strip_suffix(CHANNEL_FILE)?.strip_suffix('/')?;
    if folder.is_empty() || command[from + length + 1..].contains("--channel") {
        return None;
    }
    Some((&command[..from - 1], &command[from + length + 1..]))
}

impl HookVendor for CodexHooks {
    fn tool_hook(&self) -> ToolHook {
        Self::hook()
    }

    fn hooks_delivery(&self, request: &HooksRequest) -> Option<HooksDelivery> {
        Self::delivery(request)
    }
}

/// The hook and variable a session request's `_meta` gives, checked: exactly one `PreToolUse` group with one command handler (so
/// the one trust line the adapter writes is for it), and no variable but [`CHANNEL_VARIABLE`], a plain path.
///
/// # Errors
///
/// Why the request's `codex` object is not one this takes.
pub fn read_meta(meta: &serde_json::Map<String, Value>) -> Result<Option<(Value, String)>, String> {
    let Some(given) = meta.get(META_KEY) else {
        return Ok(None);
    };
    let hooks = given.get("hooks");
    let env = given.get("env");
    if hooks.is_none() && env.is_none() {
        return Ok(None);
    }
    let table = hooks
        .and_then(Value::as_object)
        .filter(|table| table.len() == 1)
        .ok_or("codex.hooks is not one event")?;
    let groups = table
        .get("PreToolUse")
        .and_then(Value::as_array)
        .ok_or("only a PreToolUse hook is taken")?;
    let [group] = groups.as_slice() else {
        return Err("codex.hooks.PreToolUse is not one group".to_owned());
    };
    let handlers = group
        .get("hooks")
        .and_then(Value::as_array)
        .filter(|handlers| handlers.len() == 1)
        .ok_or("the group does not hold one hook")?;
    if handlers[0].get("type").and_then(Value::as_str) != Some("command") {
        return Err("the hook is not a command".to_owned());
    }
    let env = env
        .and_then(Value::as_object)
        .filter(|env| env.len() == 1)
        .and_then(|env| env.get(CHANNEL_VARIABLE))
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty() && !path.contains(['\n', '\r', '\0']))
        .ok_or_else(|| format!("codex.env is not just {CHANNEL_VARIABLE}"))?;
    Ok(Some((Value::Array(groups.clone()), env.to_owned())))
}
