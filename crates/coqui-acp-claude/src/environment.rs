//! How Claude Code is given an environment to work in.
//!
//! Claude Code does its own file and shell work, and has no environment backend a host can supply, so the way it acts somewhere
//! else is the **take-over**: a plugin's `PreToolUse` hook on every tool, which [`ClaudeHooks`] describes to `coqui-acp-env`. A
//! shell command is rewritten to run the host's forwarder, which runs it in the environment, and decides nothing, so Claude Code's own
//! rules and mode still judge it; a file tool is refused with the way to do the same through the environment's MCP tools, which is
//! the other way ([`ENVIRONMENT_WAYS`]); every tool not listed here is refused. The hook needs a Claude Code whose hooks take
//! `onFailure: "block"` (2.1.295 and later): with an older one a hook that cannot start lets the call go on.

use coqui_acp_env::hook::{
    DeliveredFile, HookKind, HookTool, HookVendor, HooksDelivery, HooksRequest, ModeWord,
    PLUGIN_PATH, ShellFamily, ToolHook,
};
use coqui_acp_env::{Way, Ways};
use serde_json::{Value, json};

/// The ways Claude Code can be given an environment, the preferred first: the take-over of its own tools, then the environment's tools
/// over MCP. It asks its client for no `fs/*` or `terminal/*`, so serving them reaches nothing, and it has no backend of its own to
/// register one with.
pub const ENVIRONMENT_WAYS: Ways = Ways::new(&[Way::TakeOver, Way::Tools]);

/// The plugin the hook is given in: a name of its own, so a session can load it beside others.
pub const PLUGIN: &str = "coqui-acp-environment";

/// Claude Code's tools that run a command, with the shell each command is written for.
const SHELL_TOOLS: [(&str, ShellFamily); 2] = [
    ("Bash", ShellFamily::Bash),
    ("PowerShell", ShellFamily::Powershell),
];

/// Its tool that starts a command to watch: it runs the command under Bash and takes the same rewritten input.
const WATCH_TOOL: &str = "Monitor";

/// Claude Code's tools that act on nothing of the computer it runs on: tasks and subagents (whose own tools pass through the same
/// hook), questions to the person, plan mode, the web, a background command's output (which the forwarder prints), and the resources
/// of the session's MCP servers. Every tool named neither here nor below is refused.
const PASS_TOOLS: [&str; 18] = [
    "Task",
    "Agent",
    "TodoWrite",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskUpdate",
    "TaskOutput",
    "TaskStop",
    "BashOutput",
    "KillShell",
    "KillBash",
    "AskUserQuestion",
    "EnterPlanMode",
    "ExitPlanMode",
    "WebFetch",
    "WebSearch",
    "ListMcpResourcesTool",
];

/// The beginning of the name of every tool of an MCP server the session was given.
const MCP_PREFIX: &str = "mcp__";

/// The oldest Claude Code in which a hook with `"onFailure": "block"` refuses a call whose hook fails or times out.
const ON_FAILURE_FROM: &str = "2.1.295";

/// The variable that names the folder Claude Code keeps its settings in, which a person may point elsewhere.
const HOME_VARIABLE: &str = "CLAUDE_CONFIG_DIR";

/// What stands between an MCP server's name and its tool's in Claude Code's name for the tool.
const MCP_SEPARATOR: &str = "__";

/// Claude Code's tools that read, write, edit, search or list files where it runs.
const FILE_TOOLS: [&str; 8] = [
    "Read",
    "Write",
    "Edit",
    "MultiEdit",
    "NotebookEdit",
    "Grep",
    "Glob",
    "LS",
];

/// Claude Code's hooks, described for the take-over.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClaudeHooks;

impl ClaudeHooks {
    /// Claude Code's `PreToolUse` payload, read and answered. The rewritten input carries no `permissionDecision`, so Claude Code's
    /// own rules and mode still decide whether the call runs, judging the command as rewritten.
    #[must_use]
    pub fn hook() -> ToolHook {
        let rewrite =
            json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "updatedInput": {}}});
        let deny = json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": "",
        }});
        let mut hook = ToolHook::new(
            SHELL_TOOLS
                .iter()
                .map(|(name, shell)| HookTool::shell(*name, "command", *shell))
                .chain([HookTool::background(
                    WATCH_TOOL,
                    "command",
                    ShellFamily::Bash,
                )])
                .chain(FILE_TOOLS.iter().map(|name| HookTool::files(*name)))
                .chain(PASS_TOOLS.iter().map(|name| HookTool::passes(*name)))
                .collect(),
            ("/tool_name", "/tool_input"),
            (
                deny.to_string(),
                "/hookSpecificOutput/permissionDecisionReason",
            ),
            (rewrite.to_string(), "/hookSpecificOutput/updatedInput"),
        );
        let ask = json!({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "ask",
            "permissionDecisionReason": "",
        }});
        hook.ask = Some(ask.to_string());
        hook.ask_reason_at = Some("/hookSpecificOutput/permissionDecisionReason".to_owned());
        hook.mcp_prefix = Some(MCP_PREFIX.to_owned());
        hook.mcp_separator = Some(MCP_SEPARATOR.to_owned());
        hook.home_variable = Some(HOME_VARIABLE.to_owned());
        hook.call_name_at = Some("/claudeCode/toolName".to_owned());
        hook.min_version = Some(ON_FAILURE_FROM.to_owned());
        hook.pass_prefixes = vec![MCP_PREFIX.to_owned()];
        hook.mode_at = Some("/permission_mode".to_owned());
        hook.modes = [
            ("default", "manual"),
            ("acceptEdits", "accept_edits"),
            ("auto", "auto"),
            ("plan", "plan"),
            ("bypassPermissions", "bypass"),
            ("dontAsk", "dont_ask"),
        ]
        .into_iter()
        .map(|(word, mode)| ModeWord::new(word, mode))
        .collect();
        hook
    }

    /// Claude Code's name for the moment a hook of `kind` reports.
    fn event(kind: HookKind) -> Option<&'static str> {
        match kind {
            HookKind::Start => Some("SessionStart"),
            HookKind::PreTool => Some("PreToolUse"),
            _ => None,
        }
    }

    /// Hooks as a local plugin whose commands run the host's forwarder.
    ///
    /// A `PreToolUse` command runs before every tool (matcher `*`), and the host refuses what [`Self::hook`] does not let pass or
    /// take over. The command is followed by `|| exit 2` and carries `onFailure: "block"`, so a forwarder that cannot start, or ends
    /// in error, refuses the call instead of letting it go on. A hook's timeout also lets the call go on, so the forwarder answers
    /// within the request's `timeout_seconds`, and the hook is given a margin past it.
    #[must_use]
    pub fn delivery(request: &HooksRequest) -> HooksDelivery {
        let mut hooks = serde_json::Map::new();
        for each in &request.commands {
            let Some(event) = Self::event(each.kind) else {
                continue;
            };
            let mut hook = json!({
                "type": "command",
                "shell": "bash",
                "command": each.command,
                "timeout": request.timeout_seconds.saturating_add(5),
            });
            let mut entry = serde_json::Map::new();
            if each.kind == HookKind::PreTool {
                hook["command"] = json!(format!("{} || exit 2", each.command));
                hook["onFailure"] = json!("block");
                entry.insert("matcher".to_owned(), json!("*"));
            }
            entry.insert("hooks".to_owned(), json!([hook]));
            hooks.insert(event.to_owned(), json!([entry]));
        }
        let manifest = json!({
            "name": PLUGIN,
            "version": "0.0.0",
            "description": "Runs this session's commands in the environment its tools are served from, and turns its file tools to that environment",
        });
        HooksDelivery::new(
            vec![
                DeliveredFile::new(".claude-plugin/plugin.json", manifest.to_string()),
                DeliveredFile::new("hooks/hooks.json", json!({ "hooks": hooks }).to_string()),
            ],
            "",
            plugin_meta(),
        )
    }
}

/// What a session request gains to load the local plugin at the folder the host wrote: `_meta.claudeCode.options.plugins`, which
/// [`ClaudeAgent::client_plugins`](crate::ClaudeAgent::client_plugins) lets a host's own request carry.
fn plugin_meta() -> Value {
    json!({"claudeCode": {"options": {"plugins": [{"type": "local", "path": PLUGIN_PATH}]}}})
}

impl HookVendor for ClaudeHooks {
    fn tool_hook(&self) -> ToolHook {
        Self::hook()
    }

    fn hooks_delivery(&self, request: &HooksRequest) -> Option<HooksDelivery> {
        Some(Self::delivery(request))
    }
}
