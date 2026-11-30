//! How an agent's own hook is described, so the host can take its own tools over without knowing the agent: which of its tools run a
//! shell, which touch files, which touch nothing of the computer it runs on; how its hook's payload is read and its answer spelled;
//! and how a hook is delivered to it. An adapter crate supplies a [`HookVendor`]; [`Interception`](crate::intercept::Interception)
//! uses it.

use serde_json::Value;

/// The placeholder in a [`HooksDelivery::meta`] that is replaced with the folder's absolute path.
pub const PLUGIN_PATH: &str = "{path}";

/// Which command-line family a shell belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShellFamily {
    /// POSIX Bourne-Again shell (`bash`).
    Bash,
    /// Z shell (`zsh`).
    Zsh,
    /// PowerShell (`powershell` or `pwsh`).
    Powershell,
    /// Windows Command Prompt (`cmd`).
    Cmd,
    /// Any other shell.
    Other,
}

impl ShellFamily {
    /// The family's lower-case name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bash => "bash",
            Self::Zsh => "zsh",
            Self::Powershell => "powershell",
            Self::Cmd => "cmd",
            Self::Other => "other",
        }
    }
}

/// What one of an agent's own tools does on the computer the agent runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolRole {
    /// Runs a shell command, which [`HookTool::command`] names in its input.
    Shell,
    /// Starts a shell command that goes on after the call and reports what it prints (a watcher), which [`HookTool::command`]
    /// names in its input: taken over as a shell is, but not named to the agent as the way to run a command it waits for
    /// (only the [`Self::Shell`] tools are).
    Background,
    /// Reads, writes, edits, searches or lists files.
    Files,
    /// Acts on nothing of the computer it runs on (a list of tasks, a question to the person, a search of the web): it runs as it
    /// is, wherever the session's tools are served from.
    Pass,
}

/// One of an agent's own tools that the host takes over when the session's tools are served from an environment.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HookTool {
    /// Its name, as the agent's payload gives it.
    pub name: String,
    /// What it does.
    pub role: ToolRole,
    /// For a shell: the key of its input that holds the command.
    pub command: Option<String>,
    /// For a shell: the shell the command is written for.
    pub shell: Option<ShellFamily>,
}

impl HookTool {
    /// A tool that runs commands written for `shell`, held at `command` in its input.
    #[must_use]
    pub fn shell(name: impl Into<String>, command: impl Into<String>, shell: ShellFamily) -> Self {
        Self {
            name: name.into(),
            role: ToolRole::Shell,
            command: Some(command.into()),
            shell: Some(shell),
        }
    }

    /// A tool that starts a command that goes on after the call, written for `shell`, held at `command` in its input.
    #[must_use]
    pub fn background(
        name: impl Into<String>,
        command: impl Into<String>,
        shell: ShellFamily,
    ) -> Self {
        Self {
            name: name.into(),
            role: ToolRole::Background,
            command: Some(command.into()),
            shell: Some(shell),
        }
    }

    /// A tool that works on files.
    #[must_use]
    pub fn files(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            role: ToolRole::Files,
            command: None,
            shell: None,
        }
    }

    /// A tool that acts on nothing of the computer it runs on.
    #[must_use]
    pub fn passes(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            role: ToolRole::Pass,
            command: None,
            shell: None,
        }
    }
}

/// One of the agent's own words for a permission mode, and the harness-neutral id of the mode it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModeWord {
    /// The word the agent's payload carries (`dontAsk`).
    pub word: String,
    /// The mode's id: `manual`, `accept_edits`, `auto`, `plan`, `bypass` or `dont_ask`; the host's policy reads it.
    pub mode: String,
}

impl ModeWord {
    /// `word` means `mode`.
    #[must_use]
    pub fn new(word: impl Into<String>, mode: impl Into<String>) -> Self {
        Self {
            word: word.into(),
            mode: mode.into(),
        }
    }
}

/// How the host reads the payload of a tool hook and answers it in the agent's own terms. Pointers are JSON pointers; the answers are
/// JSON documents into which the host puts a reason or a rewritten input.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolHook {
    /// The agent's tools by what they do. The hook runs before every tool: one listed here as a shell is taken over, one that
    /// passes runs as it is, and every other (a file tool, a tool not listed, one the agent adds later) is refused.
    pub tools: Vec<HookTool>,
    /// The beginnings of tool names that pass as [`ToolRole::Pass`] tools do (the tools of the MCP servers a session is given).
    pub pass_prefixes: Vec<String>,
    /// Where the payload names the tool.
    pub name_at: String,
    /// Where the payload holds the tool's input, an object.
    pub input_at: String,
    /// Where the payload says the agent's permission mode, when it does.
    pub mode_at: Option<String>,
    /// The agent's words for its modes.
    pub modes: Vec<ModeWord>,
    /// The answer that refuses the call, as JSON text.
    pub deny: String,
    /// Where the reason goes in [`Self::deny`].
    pub deny_reason_at: String,
    /// The answer that changes the call's input and decides nothing, so the agent's own rules and mode still decide whether it
    /// runs, as JSON text.
    pub rewrite: String,
    /// Where the new input goes in [`Self::rewrite`].
    pub rewrite_input_at: String,
    /// The answer that makes the agent ask the person about the call whatever its mode and rules say, as JSON text; none when the
    /// agent has no such answer, and the host then refuses where its policy would have asked ([`Decision::Ask`](crate::policy::Decision)).
    /// When the call is a command the hook rewrites, the rewritten input goes into this answer too, at
    /// [`Self::rewrite_input_at`], so the command the person approves is the one that runs in the environment.
    pub ask: Option<String>,
    /// Where the reason goes in [`Self::ask`].
    pub ask_reason_at: Option<String>,
    /// How the agent names a tool of an MCP server it is given: the name starts with this, then the server's name, then
    /// [`Self::mcp_separator`], then the tool's. The calls of the environments' own servers (`env_NAME`) are put to the policy
    /// as they are made, before the agent's own rules and mode decide them, in every mode.
    pub mcp_prefix: Option<String>,
    /// What stands between an MCP server's name and its tool's in the agent's name for the tool.
    pub mcp_separator: Option<String>,
    /// The variable that names the folder the agent keeps its own files and settings in (`CLAUDE_CONFIG_DIR`), which a person may
    /// point elsewhere. The forwarder reads it where the agent runs the hook and gives the host its value, which reaches the
    /// policy as [`Call::agent_home`](crate::policy::Call::agent_home).
    pub home_variable: Option<String>,
    /// Where the agent puts a tool's own name in the `_meta` of the `tool_call` update it announces the call with, as a JSON pointer
    /// below `_meta` (`/claudeCode/toolName`); none for an agent that does not, whose calls the completion watch cannot tell
    /// ([`Interception::saw`](crate::intercept::Interception::saw)).
    pub call_name_at: Option<String>,
    /// The oldest version of the agent in which the hook's answers are honoured as described (a hook that fails or times out
    /// refuses the call), as a dotted number; an older agent is not taken over, and its session request is refused. The version is
    /// read from the agent's `initialize` answer: the first word of `agentInfo.title` that is a dotted number; an agent that
    /// states none is taken over.
    pub min_version: Option<String>,
    /// Whether the agent's own answer to a session request proves the hook is in force, so no start hook is run: an adapter
    /// that checks the hook before it answers sets it, and the session's prompts go on as soon as the request is answered.
    pub started_by_answer: bool,
}

impl ToolHook {
    /// A hook before `tools`, whose payload names the tool and holds its input at the two pointers of `payload`, answered with
    /// `deny` and `rewrite` (each its JSON text and where the reason, or the input, goes); no mode is read.
    #[must_use]
    pub fn new(
        tools: Vec<HookTool>,
        payload: (&str, &str),
        deny: (String, &str),
        rewrite: (String, &str),
    ) -> Self {
        Self {
            tools,
            pass_prefixes: Vec::new(),
            name_at: payload.0.to_owned(),
            input_at: payload.1.to_owned(),
            mode_at: None,
            modes: Vec::new(),
            deny: deny.0,
            deny_reason_at: deny.1.to_owned(),
            rewrite: rewrite.0,
            rewrite_input_at: rewrite.1.to_owned(),
            ask: None,
            ask_reason_at: None,
            mcp_prefix: None,
            mcp_separator: None,
            home_variable: None,
            call_name_at: None,
            min_version: None,
            started_by_answer: false,
        }
    }
}

/// The moments of a session a hook reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HookKind {
    /// The agent's session started with the hook in force.
    Start,
    /// One of the agent's own tools is about to run: the command reads the agent's payload on standard input and prints the answer
    /// the agent reads on standard output. A command that fails, or exits with any status but 0, refuses the call.
    PreTool,
}

/// One command an agent's hook runs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HookCommand {
    /// What it reports.
    pub kind: HookKind,
    /// The command line, quoted for a POSIX shell.
    pub command: String,
}

impl HookCommand {
    /// The command `command` for the moment `kind`.
    #[must_use]
    pub fn new(kind: HookKind, command: impl Into<String>) -> Self {
        Self {
            kind,
            command: command.into(),
        }
    }
}

/// The hooks the host asks an agent to run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HooksRequest {
    /// One command for each moment to be reported.
    pub commands: Vec<HookCommand>,
    /// The longest, in seconds, the host may take to answer one.
    pub timeout_seconds: u64,
}

impl HooksRequest {
    /// A request for `commands`, each given `timeout_seconds` to answer.
    #[must_use]
    pub const fn new(commands: Vec<HookCommand>, timeout_seconds: u64) -> Self {
        Self {
            commands,
            timeout_seconds,
        }
    }
}

/// A file the host writes below the folder it made for a session.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DeliveredFile {
    /// Its path below the folder, with `/` between names.
    pub path: String,
    /// Its text.
    pub text: String,
}

impl DeliveredFile {
    /// The file `path` holding `text`.
    #[must_use]
    pub fn new(path: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            text: text.into(),
        }
    }
}

/// How an agent is given hooks that report to the host: the files of a plugin, and how a session request loads it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HooksDelivery {
    /// The files written, below the folder the host made for the session.
    pub files: Vec<DeliveredFile>,
    /// The folder below that one the agent loads, `""` for the folder itself.
    pub folder: String,
    /// What the session request's `_meta` gains, an object merged into the request's (objects key by key, lists by appending). A
    /// string that is exactly [`PLUGIN_PATH`] becomes the folder's absolute path.
    pub meta: Value,
}

impl HooksDelivery {
    /// Hooks written as `files` and loaded through `meta`.
    #[must_use]
    pub fn new(files: Vec<DeliveredFile>, folder: impl Into<String>, meta: Value) -> Self {
        Self {
            files,
            folder: folder.into(),
            meta,
        }
    }
}

/// What an adapter says of its agent's hook, so the host can take the agent's own tools over.
pub trait HookVendor: Send + Sync {
    /// How the agent's tool hook is read and answered.
    fn tool_hook(&self) -> ToolHook;

    /// How `request`'s commands are given to the agent, or `None` when the agent takes no hooks.
    fn hooks_delivery(&self, request: &HooksRequest) -> Option<HooksDelivery>;
}
