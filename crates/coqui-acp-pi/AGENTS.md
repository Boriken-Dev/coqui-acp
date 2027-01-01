# `coqui-acp-pi` — API header

Header-file-style reference for the `coqui-acp-pi` crate: every public item with its signature, contract and gotchas, so the crate can be used without reading its source. It ships inside the package and is self-contained. Development documentation lives with the source at <https://github.com/Boriken-Dev/coqui-acp>.

Cargo feature `history` (off by default): export and import of Pi's session files in the standard history format, which adds `coqui-acp-history`. MSRV Rust 1.89. A default build depends on `coqui-acp-api`, `coqui-acp-harness` (with its `kind` feature), `serde_json`, `uuid` and `clap` (the `cli` arguments). Version `0.0.0-alpha.0`, not published; the API may change in any release before 1.0. Tested with Pi 1.5.2 (`TESTED_VERSIONS`).

Imports: everything is at the crate root; `parse`, `mode`, `accounts`, `paths` and, with the feature, `history` are public. `coqui_acp_pi::harness` is `coqui-acp-harness`, for its events, processes and ACP server; `Launch`, `PlainSpawn`, `Spawn` and `Spawned` are re-exported from it.

`access::TARGET: Target` is Pi's table for an `Access`, under the AOS harness id "pi": `Access::translate(&TARGET)` says each setting's words and what it cannot express (`coqui_acp_harness::Target`).

No `unsafe` code (`#![forbid(unsafe_code)]`). No process-wide state.

Pi's side is `pi --mode rpc`: JSON lines on standard input and output, commands answered by a `response` and a run reported by events, ending at `agent_settled`. Pi writes nothing before the first command, has no permission system, no command that lists sessions, takes no MCP servers from a client and serves one working directory per process (the process's own).

## Launch (`PiLaunch`)

```rust
#[non_exhaustive]                                       // Clone, PartialEq; Debug shows env names only
pub struct PiLaunch {
    pub executable: OsString,                  // "pi"; on Windows a bare "pi" is looked for in PATH as pi.exe, then pi.cmd (npm's shim); see program()
    pub node: Option<PathBuf>,                 // with script: an absolute Node executable that runs Pi's CLI script, instead of executable
    pub script: Option<PathBuf>,               // Pi's CLI script (dist/bundle/cli.js), absolute; see "Node and script" below
    pub cwd: PathBuf,                          // the process's working directory
    pub session: SessionStart,                 // New | Resume(id) | Load(id)
    pub model: Option<String>,                 // "provider/id" (--model)
    pub effort: Option<String>,                // a thinking level (--thinking)
    pub system_prompt: Option<String>,         // appended to Pi's: written to a file, and --append-system-prompt names the file
    pub additional_directories: Vec<PathBuf>,  // where a write's old content may be read from, besides cwd
    pub working_roots: Vec<PathBuf>,           // replaces cwd and more directories as those; empty takes them
    pub mode: Option<Mode>,                    // the start mode and the ceiling of what a client may choose; Manual when None
    pub access: Option<Access>,                // None; with `mode` unset, `start_mode()` is Plan for a read-only sandbox, else Manual, Accept edits or Bypass by approvals. Pi has no sandbox or network setting: those two are not applied
    pub allow_bypass: bool,                    // false: the Bypass mode is not offered
    pub modes: Option<Vec<Mode>>,              // those named widen the start mode and stricter ones (Bypass still needs allow_bypass; Auto is never offered)
    pub ask_for_reads: bool,                   // Manual and Plan ask before read, grep, find and ls too
    pub isolated: bool,                        // Pi loads only the gate: --no-extensions --no-mcp
    pub protected: Option<Vec<String>>,        // gitignore-style protected paths; None: the recommended list (protect::RECOMMENDED); Some: replaces it whole
    pub allow_credential_roots: bool,          // false: a session whose working directory holds the places credentials are kept in (a home directory with its .ssh) is Error::Refused
    pub gate_dir: Option<PathBuf>,             // where the gate's private directory is made; the system's temporary directory
    pub extra_args: Vec<OsString>,             // the caller's own, last, unchecked
    pub env: BTreeMap<OsString, OsString>,
    pub remove_env: Vec<OsString>,
    pub clear_env: bool,
}
pub fn PiLaunch::new(cwd: impl Into<PathBuf>) -> PiLaunch
pub fn start_mode(&self) -> Mode                // mode, else Manual
pub fn command(&self) -> Result<(OsString, Vec<OsString>), Error>   // the program and its leading arguments; Windows: see below
pub fn base(&self) -> Result<Launch, Error>     // that command with the environment, before Pi's own arguments
pub fn roots(&self) -> Vec<PathBuf>;  pub fn agent_dirs(&self) -> Vec<PathBuf>   // where calls are free; Pi's agent directory (PI_CODING_AGENT_DIR of the launch, else the process's, else ~/.pi/agent)
pub fn sessions_dir(&self) -> Option<PathBuf>   // where Pi keeps this launch's sessions: PI_CODING_AGENT_SESSION_DIR, else `sessionDir` of the agent directory's settings.json (each holding the files directly), else paths::session_directory(agent directory, cwd)
pub fn launch(&self, extension: Option<&Path>, prompt: Option<&Path>) -> Result<Launch, Error>   // pi --mode rpc --no-approve [--no-extensions --no-mcp when isolated] [-e ext] [--session id] [--model m] [--thinking l] [--append-system-prompt file] extra
pub fn launch_guarded(&self, extension: Option<&Path>, prompt: Option<&Path>, guard: Option<&Path>) -> Result<Launch, Error>   // launch, and with guard: NODE_OPTIONS=--require <guard> and COQUI_ACP_PI_KEEP_OUT (a JSON array of the session's directories)
pub fn credential_root(&self) -> Option<PathBuf>   // the first working directory that holds a place credentials are kept in, unless allow_credential_roots
#[non_exhaustive] pub enum SessionStart { New, Resume(String), Load(String) }
pub fn valid_session_id(id: &str) -> bool       // letters, digits and dashes, 1 to 128
```

None of the person's text is an argument: the system prompt is a file, a prompt goes through `prompt`. `--no-approve` is always passed, so the project's own `.pi` extensions, settings and MCP servers never load (measured: Pi 1.5.2 in RPC mode loads none without `--approve` either). **Trust in the person's own extensions.** Pi loads the extensions and MCP servers in the person's own `~/.pi` (code they installed, trusted as they are), and `isolated` is off by default. An extension of theirs can change what runs after the gate approves: `event.input` is mutable, and an extension that rewrites a call's input changes what Pi executes whichever of the two loads first (measured on Pi 1.5.2); the gate sees the input only at the moment it asks, so it cannot see a later change. `isolated` (`--isolated`, the provider setting) is the setting for a host that does not trust them: Pi then loads only the gate, with no extension of the person's and no MCP server. A launch whose `mode` is Bypass needs `allow_bypass`, else `Error::Refused`.

**Windows.** Nothing is started through `cmd.exe` and nothing is found by a search that includes the project. `command()` looks for a bare `pi` in `PATH`, absolute entries only, none inside the session's directories or on the network, as `pi.exe` then `pi.cmd`. npm's `pi.cmd` is not run (it runs a bare `node`, which `cmd.exe` looks for in the working directory first: a project's `node.bat` would run before any gate): its `cli.js` is read from it and started with an absolute `node.exe`, the one beside the shim or the first on `PATH` outside the session's directories; none is `Error::Refused`. `NoDefaultCurrentDirectoryInExePath=1` is set in Pi's environment, whatever the person's, and so is `PATHEXT=.COM;.EXE;.BAT;.CMD`: Pi's own spawner (`cross-spawn`, `which`) searches the working directory first and honours a `.JS` extension, so a project's `npm.js` ran at startup when the person's Pi settings name an npm package (measured on Pi 1.5.2, Windows). With the narrowed `PATHEXT` a planted `npm.js`, `npm.cmd` and `npm.bat` did not run, and Pi's own npm operation still did (it reached the registry). A `PATH` entry with `..` is resolved by how it is written before it is judged. A model or thinking level that starts with `-` or holds a control character is `Error::Refused`.

**The guard (`guard.cjs`).** Pi starts programs by bare name: npm and git for the packages its settings name, a shell with `where bash.exe`, `git` for its footer. On Windows the search for a bare name begins in the working directory (`which`, which `cross-spawn` uses, searches it first; `where.exe` always does), and `cross-spawn` runs a file with a script's first line (`#!/usr/bin/env node`) under any executable extension (`npm.cmd`, `git.bat`, even `npm.EXE`) as `node <that file>`: narrowing `PATHEXT` is not enough. A session's gate directory therefore holds a Node preload, passed as `NODE_OPTIONS=--require <guard.cjs>` (ahead of the person's own options) with `COQUI_ACP_PI_KEEP_OUT` naming the session's directories. It removes from the `PATH` of Pi every entry that is relative, on the network or inside those directories; on Windows it looks a bare program name up itself, on that `PATH`, in `spawn`, `spawnSync`, `execFile` and `execFileSync`, and a name not found there fails to start (ENOENT) instead of being found in the project; it starts `where` in the gate's own directory; and it refuses to start, as ENOENT with one line on stderr, a program that is a file of the project (inside a session directory or directly in the working directory, whatever its name or extension: cross-spawn's second lookup ignores `PATHEXT`, so a plain `pnpm` is found), a file with a `#!` line directly in the working directory that is handed to an interpreter (what cross-spawn makes of a file it found there), and a `cmd /c` whose command line names a path in the session's directories or the working directory (carets and quotes are removed and slashes turned before the comparison, so `call`, `^`-escapes and unquoted forms are covered), which is what a search that began there answers. A program the host asked to start by an absolute path inside the project is refused as well. The listing of the models (`PiSession::read_models`, so `PiProvider::models`) starts Pi too: it gets the guard in a directory of its own, runs in an empty directory inside it (the host's directory is kept out of every search), and loads no gate. The person's own `NODE_OPTIONS` stay after the guard, but `--require`, `-r`, `--import` and the loader flags keep only a module written as an absolute path: a bare name is looked up from the project's `node_modules`. The result is a project that plants `npm.cmd` makes Pi's package install fail rather than run it. A command a shell runs (`bash` tool, a `!` key lookup) is not covered: the shell searches by its own rules, and the shell itself is found by the guarded `where` on a `PATH` without the project (a `bash.exe` of the project is never the shell). Limits, none of which anything in cross-spawn, Pi, npm or git produces: the `cmd /c` check is a text match, so a command line that builds the path at run time (`/v:on` delayed expansion, `%CD%`, 8.3 short names, switches joined to the command) is not seen; a directory on `PATH` outside the project that is a junction or link into it is the person's own setup and is searched as written. The `#!` check applies to every file inside the session's directories, not only the working directory; the session's directories are written in full against the host's own directory before they are kept out, so a relative `cwd` (`.`) is the host's directory. The guard acts only in a Pi that runs on Node (the npm package); a native Pi executable is not covered by it.

## Gate (`Gate`, `GATE_SOURCE`)

```rust
pub const GATE_SOURCE: &str                      // the extension, TypeScript, which Pi loads itself
pub const GUARD_SOURCE: &str                     // the Node preload (guard.cjs) written beside it
pub fn Gate::write(parent: Option<&Path>, system_prompt: Option<&str>) -> io::Result<Gate>   // a new directory coqui-acp-pi-<uuid> under parent, made exclusively and closed to every other user (mode 0700; on Windows an owner-only ACL by icacls); a nonce in the extension
pub fn Gate::guard_only(parent: Option<&Path>) -> io::Result<Gate>   // the same directory with the guard alone, for a Pi that runs no tool
pub fn extension(&self) -> &Path;  pub fn guard(&self) -> &Path;  pub fn prompt(&self) -> Option<&Path>;  pub fn dir(&self) -> &Path
pub fn command(&self) -> String                  // coqui-acp-pi-gate-<nonce>, the command the extension registers
// Drop removes the directory (a Windows refusal while Pi is still ending is retried for two seconds); the session drops it after Pi has ended.
```

Pi asks nobody before it runs a tool. The gate is an extension on `tool_call` that puts every call (extension and MCP tools too: measured) to the program that started Pi as a `select` dialog, titled `coqui-acp-pi-gate {"id":<toolCallId>,"tool":<name>,"input":<the input at that moment>}`, with the options `allow`, `deny`, `plan` and `protected`. The input is what is decided on and shown (long strings cut to 4096 characters and values over 16 KiB left out, each named in `_cut`; a cut path is asked about). The answer decides: `allow` runs the call; `plan` refuses it with the reason `Plan mode: nothing may be changed or run. Say what you would do instead.`; `protected` refuses it because the path holds credentials; `deny`, a cancelled dialog, any other answer, or a dialog that fails refuses it with `Blocked by user`. Pi shows the model that reason as the tool's result and goes on. The gate also registers a command, `coqui-acp-pi-gate-<nonce>`, with a nonce of the launch in its file: the session is refused (`Error::Harness`, "Pi did not load the permission gate") unless `get_commands` lists it, and the command is left out of the commands told to the client. Measured: a `-e` that fails to load makes Pi exit at startup; a handler that throws blocks the call; one returning `{block: false}` does not override the gate. **The failure report.** The same extension tells the program why a model request failed, which Pi's own events show only as one string in `errorMessage`. It hooks Pi's `after_provider_response` (the status and headers of each HTTP response; Pi 1.6.1 and later fire it for 4xx and 5xx of OpenAI, Azure, Anthropic and Google too), `provider_stream_event` (an error inside a stream already started) and `message_end`, and for each assistant message that ended in `error` sends `setStatus` under the key `coqui-acp-pi-report` with JSON text: `{"v":1,"model","error":{"status","type","code","message"},"limit":{"kind","bucket","resets_at","retry_after_ms","continuable"}}`; `limit` is present only for a limit. `kind` is `usage_quota`, `rate_limit`, `context_window` or `credit`, from the provider's error type or code, its status and its words; `resets_at` (Unix seconds) from a header that names a moment (`anthropic-ratelimit-unified-reset` of a rejected subscription window, `anthropic-ratelimit-*-reset`, `x-ratelimit-reset-*` lengths added to the clock) or the body's `resets_at`; `retry_after_ms` from `retry-after` or `retry-after-ms`, or "try again in N min"; `bucket` from the window the headers say is empty (`requests`, `tokens`, the subscription's `five_hour`). The parser reads it into the turn's `LimitHit`. What no headers tell stays absent: Pi 1.5.2 does not fire the hook for those errors, so a limit there has its kind and no reset. An overloaded provider (529) and any other error is no limit. Pi's own `message_end` already carries each message's model and token usage, so the report does not repeat them.

The gate is written to a private directory for one launch and removed with the session; nothing is written to the person's Pi configuration. The file is on the machine of the translator, so a spawner that runs Pi elsewhere is refused by the provider (`describe().local`).

## Session (`PiSession`)

```rust
pub fn PiSession::start(launch: &PiLaunch, spawn: &dyn Spawn, settings: PiSettings,
    sink: impl Fn(Event) -> bool + Send + Sync + 'static) -> Result<PiSession, Error>
pub fn PiSession::read_models(launch: &PiLaunch, spawn: &dyn Spawn, settings: PiSettings) -> Result<Vec<Model>, Error>   // starts pi --mode rpc --no-session with no gate, lists, ends it: no session, no turn
pub fn session(&self) -> &str
pub fn models(&self) -> Vec<Model>
pub fn choice(&self) -> (Option<String>, Option<String>, Vec<String>)   // model "provider/id", thinking level, the levels the model takes
pub fn mode(&self) -> Mode;  pub fn set_mode(&self, mode: Mode)
pub fn set_model(&self, id: &str) -> Result<(), Error>                     // one of models(); the level may change with it
pub fn set_effort(&self, level: &str) -> Result<(), Error>                 // one of the levels; Pi would clamp any other silently
pub fn prompt(&self, content: &[Content]) -> Result<(), Error>
pub fn interrupt(&self) -> Result<(), Error>
pub fn request(&self, command: &str, fields: Value, limit: Duration) -> Result<Value, Error>   // any RPC command, its response's data
pub fn close(&self)                                                        // also on drop
#[non_exhaustive] pub struct Model { pub id: String /* provider/id */, pub provider: String, pub model: String, pub name: String,
    pub reasoning: bool, pub images: bool, pub context_window: Option<u64> }
pub fn models_of(data: &Value) -> Vec<Model>        // get_available_models' data; Pi's placeholder provider "unknown" left out
pub fn user_input(content: &[Content]) -> Result<(String, Vec<Value>), Error>
```

`start` spawns `pi --mode rpc` in the launch's `cwd` with the gate, sends `get_state` (its answer waits for Pi to start), checks that the session Pi opened is the one asked for (Pi matches a partial id), lists `get_available_models` and `get_available_thinking_levels`, sends `get_commands` as `Event::Commands`, and for `Load` replays `get_messages` (the latest `max_history_messages`) as history, the person's messages included. A version not in `TESTED_VERSIONS` is an `Event::Notice`. A session file exists only after the first message, so a session no message was sent in cannot be resumed. Events reach `sink` from a thread of the session's own until it answers `false`; the output's end is one `Event::Exited`, saying how Pi ended and the last lines it wrote that were not protocol, standard error's included; none after `close`.

`prompt` sends `prompt` with the text (blocks joined by a blank line; a link as `[@name](uri)`; a text resource in `<context ref="uri">…</context>`) and the images (`{type: "image", data, mimeType}`; an image resource as an image; any other resource is `Error::Refused`), and returns once Pi has taken it (`disposition` `started`). A prompt Pi refuses (no credential: `No API key found for the selected model`) is `Error::Harness` in Pi's words. A prompt of `/name` runs a command of an extension, a template or a skill; Pi answers `handled` and the turn ends at once with `end_turn`. The first prompt's first line, cut to 80 bytes, is the `Event::Title`. A model that takes no image is given the prompt with its images replaced by Pi's own placeholder.

`interrupt` answers every dialog the person was shown `cancelled` first (Pi's `abort` alone hangs behind an open dialog), then sends `abort_retry` when Pi is waiting to retry and `abort`; the run ends as `cancelled`. With no run it does nothing. A question answered `Cancelled` by the client with no `session/cancel` before it ends the run the same way, as the contract has every harness do.

`SessionSettings` (`ToValue`, `FromValue`, `Schema`, `Default`; `.settings() -> PiSettings`) is every one of these as a setting of a provider, written flat and optional (absent keeps the default below): the `SessionLimits` keys of `coqui_acp_harness` (`max_line_bytes`, `tail_lines`, `tail_line_bytes`, `initialize_timeout_ms`, `request_timeout_ms`, `exit_wait_ms`, `exit_poll_ms`, `close_wait_ms`, `max_tools`, `max_queued_writes`, `title_bytes`, `version_wait_ms`, `version_bytes`), `prompt_timeout_ms`, `max_history_messages`, `list_models`, `max_tool_title_bytes`, `max_told_bytes` and `max_old_bytes`.

`PiSettings` (`new()`, `Default`; set its fields): `max_line` (64 MiB), `tail_lines` (8), `tail_line_bytes` (512), `initialize_timeout` (30 s: the first command), `request_timeout` (30 s), `prompt_timeout` (5 min: a command of an extension answers `prompt` when it is done), `exit_wait` (1 s), `max_tools` (4096), `max_history_messages` (5000), `parser` (`ParserLimits`: `max_title_bytes` 256, `max_told_bytes` 16 KiB, `max_old_bytes` 1 MiB), `list_models` (true), `exit_poll` (100 ms), `close_wait` (2 s), `max_queued_writes` (1024), `title_bytes` (80), `version_wait` (10 s; 0 does not ask), `version_bytes` (4096), `known_version: Option<String>` (what `pi --version` said; the agent sets it), `on_line: Option<LineHook>`.

## Parser (`coqui_acp_pi::parse`)

```rust
pub type Writer = Arc<dyn Fn(&Value) -> io::Result<()> + Send + Sync>;
pub type Answer = (String, Result<Value, String>);     // a response's id, its data or Pi's refusal
pub const ALLOW: &str = "allow";  pub const ALLOW_TOOL: &str = "allow_tool";  pub const REJECT: &str = "reject";
pub fn Parser::new(writer: Writer, max_tools: usize) -> Parser            // Manual mode
pub fn Parser::with_limits(writer: Writer, max_tools: usize, limits: ParserLimits) -> Parser
pub fn with_policy(self, policy: Arc<Mutex<Policy>>) -> Self              // the mode and what the person allowed, shared with whoever sets the mode
pub fn with_roots(self, cwd: &Path, roots: Vec<PathBuf>) -> Self          // relative paths are against cwd; a write's old content is read only inside roots (cwd when empty)
pub fn set_context_window(&mut self, size: Option<u64>)
pub fn line(&mut self, message: &Value) -> Vec<Event>
pub fn history(&mut self, messages: &[Value]) -> Vec<Event>               // get_messages' list
pub fn prompting(&mut self);  pub fn abandon(&mut self);  pub fn handled(&mut self) -> Vec<Event>
pub fn interrupting(&mut self) -> bool;  pub fn running(&self) -> bool;  pub fn retrying(&self) -> bool
pub fn answers(&mut self) -> Vec<Answer>
pub fn text_of(content: &Value) -> String;  pub fn git_patch(path: &str, hunks: &str) -> String
```

| Line | Events |
| --- | --- |
| `message_update` `text_*` | `MessageChunk` by block (`m<n>.<index>`), `MessageEnd`; text not streamed is told whole |
| `message_update` `thinking_*` | `ThoughtChunk`, `ThoughtEnd` (Pi ends a thought after the answer's first deltas; the two are separate messages) |
| `toolcall_start`, `toolcall_end` | `Tool` pending: its kind, title and locations once the arguments are known |
| `tool_execution_start` | `Tool` in progress with its content: an `edit`'s replacements as diffs, a `write`'s file as a diff (an add, or a change with the old content read from disk first), a `bash` as a terminal |
| `tool_execution_update` | a command's output added to its `Terminal` (Pi's text is cumulative; only what is new is sent); other tools' updates are left for the end |
| `tool_execution_end` | `Tool` completed or failed (cancelled when the person stopped the run): an `edit` keeps its diffs and gains a git patch of Pi's hunks and the line it changed; a `bash` ends its terminal with the exit code (`structuredContent.exit_code`, none for a killed command); other tools show their text, cut to `max_told_bytes`; an image in a result is counted, not shown |
| `message_end` of the assistant | `Usage` (input, output, cache read and write, the session's cost so far from Pi's prices, context used and the model's window) when it counted tokens |
| `extension_ui_request` of the gate | by the mode: answered `allow` or `plan`, or `Permission` |
| `extension_ui_request` `setStatus` under the key `coqui-acp-pi-report` | the gate's failure report (see Gate): kept for the turn's end, no event |
| `extension_ui_request` of another extension | `select`, `confirm`, `input` and `editor` are answered cancelled at once with a `Notice`; `notify` is a `Notice`; the rest is ignored |
| `agent_settled` | `TurnEnd`: `aborted` or a stop asked for is `Stopped(Cancelled)`; the last assistant message's `stopReason` `error` is `Limited` with the limit the gate's report gave for that message (kind, bucket, `resets_at`, `retry_after`, `continuable`, source `Reported`), else when its words say a usage limit (`429`, "rate limit", "quota", …; source `Inferred`), and `Failed` in Pi's words otherwise; `length` is `Stopped(MaxTokens)`; else `Stopped(EndTurn)`. A call that never ran ends `cancelled` |
| `auto_retry_start`, `auto_retry_end` | a `Notice`; a final failure is the turn's |
| `compaction_end` | `Compaction` with its summary; a failed one a `Notice` |
| `session_info_changed` | `Title` |
| `extension_error` | `Notice` |
| a `response` | kept for `answers`, never an event |

A tool call's id is Pi's, made unique in the session: a model that repeats one gets `<id>~2`. `history` turns user messages into `UserChunk`/`UserEnd`, assistant messages and tool results into the events above, a command the person ran with Pi's `bash` into a finished command, and a compaction or branch summary into `Compaction`; Pi's system message is left out.

## ACP agent (`PiAgent`)

ACP v1 advertises `mcpCapabilities.stdio: false`. ACP v2 omits `session.mcp`.

```rust
pub fn PiAgent::new() -> PiAgent                    // also Default; pi from PATH, PlainSpawn
pub fn defaults(self, defaults: PiLaunch) -> Self
pub fn spawn(self, spawn: Arc<dyn Spawn>) -> Self
pub fn settings(self, settings: PiSettings) -> Self
pub fn cli_version(&self) -> Option<String>         // pi --version, once, within PiSettings::version_wait
impl Harness for PiAgent
pub const DEFAULT: &str = "default";
```

`agentInfo` is `coqui-acp-pi`, titled `Pi <version>`, at this crate's version. It takes images, embedded context, load, more directories and an appended system prompt; it takes no MCP server (Pi reads its own from its configuration, so a session that brings one is refused `-32602`) and reports no usage allowances (`usage()` is `none`; a turn's tokens, cost and context still arrive as usage updates). A session's parts are added to `defaults`: its `cwd`, `systemPrompt` after the defaults' own, `additionalDirectories`. A session id `valid_session_id` refuses is refused. The session's id is Pi's, a UUID.

Config options: `model` (category `model`): the models Pi has credentials for, by `provider/id`, with Pi's name, the provider, "reasoning" and the context window; `effort` (category `thought_level`, shown as Thinking): the levels the current model takes (`off` alone for a model that does not reason), re-read after a model change; `mode`. Setting one not offered is refused; a choice applies at once (the model and level by Pi's own commands, which Pi may refuse mid-run).

The mode option (`mode`, category `mode`; ids from `coqui_acp_harness::mode`; `coqui_acp_pi::mode` holds the table). The mode decides what the gate does with each call; Pi has no sandbox, so every mode runs what it lets through with the person's rights.

| Mode | `read`, `grep`, `find`, `ls` | `edit`, `write` | commands (`bash`, `powershell`) and any other tool (an extension's, an MCP server's) |
| --- | --- | --- | --- |
| `manual` | run inside the session's directories (asked with `ask_for_reads`) | asked | asked |
| `accept_edits` | run inside the directories | run inside the directories and away from what Pi loads, else asked | asked |
| `plan` | as Manual (asked with `ask_for_reads`) | refused as a plan | refused as a plan |
| `bypass` | run | run | run |

A read outside the session's directories (`cwd`, the more directories, or `working_roots`) is asked about in every mode but Bypass, and a network path is never resolved to find out. A read of a protected path is refused (`protected`) in every mode but Bypass, in every spelling Pi opens to it (below), and never asked about; a spelling this port cannot place (a drive with no root, a `file:` URL Pi itself refuses) is asked about, and Pi opens nothing for it. Which paths are protected is a list in gitignore syntax that the person owns (`PiLaunch::protected`, the provider setting `protected`, `--protected PATTERN` repeated): a line is a pattern, `!` allows what an earlier line protected, the last line that matches wins, a pattern that matches a directory covers what is under it, `*`, `?` and `**` are wildcards, `#` is a comment; `~/` anchors at the home directory of Pi's environment, a drive or `/` at the file system, anything else matches in any place (`.env`, `keys/*.pem`). Paths are matched after the normalisation below, so every spelling Pi rewrites reaches the same entry. Absent a list the launch uses `coqui_acp_pi::protect::RECOMMENDED` (Pi's own `auth.json`, `models.json` and `mcp-auth.json`, and the sign-in files of git, gh, gcloud, Azure, AWS, Kubernetes, Docker, Cargo, npm, Codex and Claude Code under the home directory), plus those three files of a custom `PI_CODING_AGENT_DIR`; these are recommendations, not code that always applies: a list the person writes replaces them whole (copy the entries to keep, add `!` lines to take one back, add their own). The directory that holds the gate (the launch's private one) is code Pi loads: a write in it is refused the same way. A protected file is refused (`protected`) when the model would change it, in every mode but Bypass, as when it would read it. An edit is never run unasked on a path that Pi loads code or configuration from: any path under the agent directory or `~/.pi`, any `.pi` or `.git` directory (hooks); Accept edits asks about those and about every path outside the directories (links followed), and about an edit whose path is missing or cut. `coqui_acp_pi::Scope` is that reasoning, and it decides on the path Pi will use, not the text: `paths::resolve` is a port of Pi 1.5.2's `resolveToCwd` (Unicode spaces flattened, one leading `@` dropped, on Windows `/c/…`, `/mnt/c/…` and `/cygdrive/c/…` read as drives, `~` and `~/` expanded to the home directory of Pi's environment, a `file://` URL read as the path it names, then resolved against the working directory), held by its tests to a table `tools/record_harnesses/pi/path_table.mjs` printed from that Pi, and to be re-checked with each Pi version. As a fail-safe against a Pi that rewrites more, a path whose text starts with `~` or `@`, holds a `file:` URL, or (Windows) names a drive without a root is asked about every time: never run unasked, never remembered. A network path, however it is hidden (`\\host\share`, `//host/share`, `/\host\share`, `\/host/share`, `\\?\UNC\host\share`, `file://host/share`, any of them after `@`), is asked about and never resolved here. On Windows the port also reads `/mnt/` and `/cygdrive/` whatever their case, a `file:` URL as URL parsing reads it (tab and newline removed wherever they are, `C|` for `C:`, a drive in the host's place, backslashes as slashes, the query and fragment dropped), `\\?\C:\x`, `\\.\C:\x` and `//?/C:/x` as the file `C:\x`, and three or more leading separators as the root of the drive, so each of them reaches the credential check. **A name with a `:` in it** (an NTFS stream: `.git::$INDEX_ALLOCATION/config` is `.git`) is refused (`protected`) for `read`, `grep`, `find`, `ls`, `edit` and `write` in every mode but Bypass. **A search from above a credential**: `grep` passes `--hidden`, so `grep`, `find` and `ls` whose root (their `path`, else the working directory) holds a place the list names outright (a `~/` or absolute pattern with no wildcard) are asked about in Manual and Accept edits and refused in Plan, whatever the pattern; and a session whose working directory holds one of them (a home directory with the recommended list) is `Error::Refused` unless `allow_credential_roots` (`--allow-credential-roots`). `PI_CODING_AGENT_DIR` is read as Pi reads it: `~`, `~/`, a Windows shell path and a `file:` URL expanded, a relative one against the working directory.

`auto` is never offered: Pi has no automatic reviewer to back it. What a client may choose is the start mode (`PiLaunch::mode`, Manual by default) and every stricter one in the order Plan, Manual, Accept edits, Bypass, and what `PiLaunch::modes` names besides; Bypass only with `allow_bypass`. A question offers `allow` (once), `reject`, and where it can be said exactly `allow_tool`, which is remembered for the rest of the session in every mode but Plan: a plain command by its program ("Always allow `git …` in this session: every `git` command, including ones that run other programs", so `git -c alias.x=!cmd x` is covered; a command the gate cut for its size is never remembered, nor answered from a remembered rule, and is shown as cut; a command with a separator, substitution, redirection, variable or an assignment before its first word offers nothing to remember), `edit` or `write` inside the directories ("Always allow `write` inside the working directories in this session"), any other tool by its name ("Always allow the tool `name` in this session"); never a tool that only reads. A cancelled answer ends the run; a question that comes after the person stopped the run is answered cancelled and not asked. Plan refuses without asking and tells the model why.

**Node and script.** A host that keeps its own Node and Pi's `dist/bundle/cli.js` (a private install) sets `node` and `script` instead of an `executable` on `PATH`: the launch is `node [--require guard via NODE_OPTIONS] script --mode rpc ...`, with the same guard and `PATH` cleaning, on every system, and nothing is looked up and no `.cmd` shim is run. They are set together or not at all, and not with an `executable` other than `pi` (the default means unset); each must be an absolute path to an existing file, not on the network, not a `.cmd` or `.bat`, and not inside a directory of the session (the working directories and `cwd`, links followed and `..` resolved), else `command()` and every launch is `Error::Refused`. The provider's `program()` answers the node. Pi's own variables (`PI_SKIP_VERSION_CHECK=1`) go in `env`.

## Export and import (feature `history`, `coqui_acp_pi::history`)

Pi keeps a session as a JSON Lines file, `sessions/--<working directory>--/<time>_<id>.jsonl` under its agent directory (the leading separator of the directory dropped and each `/`, `\` and `:` made `-`; `coqui_acp_pi::paths::session_directory` makes the name). Line 1 is the header (`type` `session`, `version` 3, `id`, `timestamp`, `cwd`); the rest are entries with an `id` and a `parentId` that form a tree (`message`, `model_change`, `thinking_level_change`, `compaction`, `branch_summary`, `custom_message`, `context_edit`, `usage`, `label`, `session_info`, `custom`). `pi --session <id>` finds the file by the id in its header, in the directory of the process's working directory only (the file's name is free); a header with no entry after it resumes too. Measured on Pi 1.5.2.

```rust
pub const HARNESS: &str = "pi";  pub const CONTENT_DROPPED: &str;  pub const DEFAULT_MAX_BYTES: u64;  pub const SESSION_VERSION: u64;   // 3
pub fn export(text: &str, id: &str) -> Result<Document, Error>                       // a session file's text; `id` the host's UUID
pub fn import(doc: &Document, cwd: &str, id: &str, options: &ImportOptions) -> Result<Imported, Error>   // the session file's text
pub fn export_file(directory: &Path, id: &str, max_bytes: u64) -> Result<Document, Error>   // the file in `directory` whose header names `id`
pub fn import_file(directory: &Path, cwd: &Path, id: &str, doc: &Document, options: &ImportOptions) -> Result<Imported, Error>   // writes its folders 0700 and file 0600 on Unix; refuses a `cwd` that is a symbolic link (Error::Refused naming it)
pub fn find(directory: &Path, id: &str) -> Result<Option<PathBuf>, Error>              // by the id in the header, a file named for it first
#[non_exhaustive] pub struct ImportOptions { pub use_summary: bool /* true */ }        // Default; .use_summary(bool)
#[non_exhaustive] pub struct Imported { pub text: String, pub created: String, pub report: LossReport, pub seeded_from: Option<SeedPoint>, pub closed_calls: u64, pub closed_turn: bool }   // file_name(id) -> "<created with : and . as ->_<id>.jsonl"
```

`history export [--agent-dir DIR] CWD ID` (`cli::History`, run by `cli::run_history`) writes the history of a session to standard output; `history import [--agent-dir DIR] [--no-summary] CWD ID` reads one from standard input, writes the session file and prints what it lost on standard error. `--agent-dir` is Pi's agent directory, by default `PI_CODING_AGENT_DIR` else `.pi/agent` in the home directory; the sessions directory is `PiLaunch::sessions_dir`'s. A session file is never replaced.

**Export** reads the active branch: the entries from the file's last one back through `parentId` to the root, or, when an entry has no id (a version 1 file) or a link is missing, every entry in file order. A file of a version above 3 is refused. A `user` message is a `session/prompt` (text and image blocks); an `assistant` message is `agent_message_chunk` for each text block, `agent_thought_chunk` for each thinking block (its signature and `redacted` flag in `_meta`) and a `tool_call` for each `toolCall` (ACP version 2's `name` the Pi tool, `kind`, `title`, `locations` against the session's directory, `rawInput` exactly as Pi's, and a diff for `write` and `edit`); a `toolResult` is the `tool_call_update` (`rawOutput` the content blocks as Pi has them, `failed` for `isError`). A call id a model repeats (`call_1` in two turns) is told `call_1~2`. A turn ends where the next prompt begins or the file ends: `end_turn`, `max_tokens` for `length`, `cancelled` after an `aborted` message (with a `session/cancel` line) or with the agent owing an answer, `error` for a message that ended `error` (its `errorMessage`; the retries of one failure are one turn end); a file that ends with the agent owing an answer leaves the turn open. A `compaction` entry is a `history/compaction` with its summary and `tokensBefore`; a `branch_summary` and a `custom_message` (or a message of role `custom`) are `user_message_chunk` notes, between two turns; a `bashExecution` message (a command the person ran with `!`) is a `bash` call and its result outside any turn, marked `userCommand` in `_meta`. The system messages, `usage`, `label`, `session_info`, `custom` and `context_edit` entries, the branches the active one left, and the tool loadout are not carried. The header has the session id, `cwd`, `createdAt`, the last model as `provider/id` and the last thinking level. `_meta` (`dev.boriken.history/native`, `harness` `pi`): `entryId`, `provider`, `model`, `api`, `signature`, `redacted`, `customType`, `display`, `userCommand`, `exitCode`, `truncated`.

**Import** writes one entry per block or message, chained by `parentId`, with ids made from the host's UUID (the same history gives the same file), the host's directory and the header's time. A history from Pi writes a `model_change` and a `thinking_level_change` first. It seeds with `Conversation::of`: with `use_summary` the latest compaction that has a summary becomes a `compaction` entry whose `firstKeptEntryId` is its own id (it keeps nothing before it), and nothing before it is written; a boundary without a summary is `summary_missing`. Blocks of one assistant turn go into one `assistant` message, `toolUse` when it holds a call. A tool call is written as Pi's own when the origin is Pi, and otherwise through the normalised tool table: `read`, `write`, `grep` (`-i` as `ignoreCase`), `find` for Glob, `bash` for `shell` (a command vector joined into a line, the timeout in seconds, any directory or description dropped), `edit` for an Edit of one replacement and a Codex `apply_patch` as `write` when it adds one file and as `edit` when it replaces one run of lines in one file; a call the table does not name (a fetch, a patch of several files, a replacement of every match, an MCP tool) is written as a text note of the call and its result and counted `tool_as_note`. A call id Pi's providers would not take is made one they do. Assistant messages from another harness carry the harness as `provider`, `imported` as `api` and its model, so Pi reads them as another model's and drops the thinking they hold; thinking is written only for a history from Pi, with the signature it had, and otherwise dropped and counted `thinking`; a block the history left out by digest, or of a kind Pi does not take, is counted `attachment_by_digest` or `content_dropped`. A note becomes a `custom_message` (type `history-note`, or the one a Pi history named); a failed turn is the empty `assistant` message with `stopReason` `error` and the `context_edit` that hides it from the model, as Pi writes one; a cancelled turn marks its last message `aborted`. The rules for hostile histories: a call with no result gets one that says it did not finish, and a turn left open is ended as stopped (rule a); a permission request or answer is not written and no rule is (b); the file is `<directory>/<time>_<host's UUID>.jsonl` with the host's `cwd` whatever the history says (d); the summary goes only to the summary entry (e).

The provider imports and exports when its spawner runs on this machine (`SpawnerInfo::local`; else `UNSUPPORTED`): the sessions directory is `PiLaunch::sessions_dir` of the request's environment (and, for a Pi key or sign-in, of the account's directory, `PI_CODING_AGENT_DIR` of the grant). The provider never passes Pi's `--session-dir`, so the environment variable and the setting are the only ways the directory moves. An id that is not a UUID or already names a session is `BAD_VALUE`, a session with no file is `NOT_FOUND`, and an unknown history version is `UNSUPPORTED`. An empty history writes a header and no entry, which Pi resumes; export of it is a history with nothing in it. Export pages are `coqui_acp_history::paging`'s. A `session/resume` or `session/load` of an imported id is `pi --session <id>`.

## Provider (`PiProvider`, id `pi`)

```rust
#[derive(Provider)] pub struct PiProvider;                           // an `acp_harness` provider; Debug
pub fn PiProvider::new(settings: ProviderSettings) -> PiProvider     // also From<ProviderSettings>
pub struct ProviderSettings {                                        // ToValue, FromValue, Schema, Default; every field defaults
    pub executable: String,              // "pi": a path, or a name looked up where the spawner runs it
    pub node: Option<String>,            // None; with script, an absolute Node that runs Pi's script (program() answers it)
    pub script: Option<String>,          // None; Pi's CLI script, absolute
    pub model: Option<String>, pub effort: Option<String>,
    pub mode: Option<Mode>,              // None: manual
    #[flatten] pub connection: ConnectionSettings,   // coqui_acp_harness: `access` (None), `allow_client_access` (false: a session's `_meta` access is ignored unless true), `allow_bypass` (false), `modes` (None; here `manual`, `accept_edits`, `plan` and `bypass` are offered, never `auto`), `max_acp_version` (2), `max_sessions` (8), `max_requests` (32), `max_message_bytes` (64 MiB) and the optional limits listed under `coqui_acp_harness` "Settings"; every key is written flat, beside this struct's own
    pub ask_for_reads: bool,             // false
    pub isolated: bool,                  // false: Pi loads only the gate (--no-extensions --no-mcp)
    pub extensions: Vec<String>,         // empty: absolute paths, each loaded as `-e` after the gate (before the caller's `extra_args`); a relative one is BAD_VALUE
    pub allow_client_plugins: bool,      // false: a session `_meta.pi` (`{"folder": absolute path}`, nothing else) is refused; true loads the folder's `extension.ts` as `extensions` are
    pub protected: Option<Vec<String>>,  // None: the recommended list; a list replaces it
    pub allow_credential_roots: bool,    // false: a working directory that holds the places credentials are kept in is refused
    #[flatten] pub session: SessionSettings,   // how each session reads Pi's output, waits for it and ends it
}
pub mod accounts { pub static DEF: HarnessDef;  pub fn catalog() -> AccountCatalog;  pub fn logins() -> Vec<LoginMethodInfo> /* the `api-key` method */;  pub const API_KEY, OAUTH, KEY_METHOD: &str; }
```

The account provider, `PiAccounts` (id `pi_accounts`), is offered by the same library file:

```rust
#[derive(Provider)] pub struct PiAccounts;                             // an `account_provider` provider; Debug
pub fn PiAccounts::new(settings: AccountSettings) -> PiAccounts          // also From<AccountSettings>
pub struct AccountSettings { pub renew_poll_ms: u64 /* 30000: how often a watch looks at auth.json; 0 looks only when it begins and ends */,
    pub executable: String /* "pi": what `models` starts */, pub node: Option<String>, pub script: Option<String> /* a Node and Pi's CLI script, as the harness's settings of the same names */,
    #[flatten] pub session: SessionSettings /* the session that lists models */ }   // ToValue, FromValue, Schema, Default
```

Register it with `Registry::register_local`, or build it into a library with `guatiao::providers!` (`examples/pi_provider.rs`, built by `cargo test`). Each connection serves a `PiAgent` over the channel with `coqui_acp_harness::provider::Serving`; it starts `pi --mode rpc` through the host's spawner. `examples/fake_pi.rs` is a stand-in for Pi that behaves as the contract agent does (it needs `PI_CODING_AGENT_DIR` or the suite's home, keeps sessions there as Pi does (`sessions/--<directory>--/<time>_<id>.jsonl`, a header and entries; `--session` finds a file by its header, and an imported session is resumed), and logs its arguments, the names (never the values) of its environment and the gate it was given to `COQUI_ACP_FAKE_PI_LOG` and to `fake-pi.log` of the home); the suite runs against it as `check harness --library <pi_provider> --provider pi --settings '{"executable": "<fake_pi>"}' --program-agent --no-logins --holds none` (with `--no-imports` when built without the `history` feature).

- `describe`: title `Pi`, ACP versions 1 and 2, what `PiAgent` takes and `session/resume`, `resumes_wider`, usage none, and the cache hint: `cache_lifetime` says `ignored` and `cache_choices` is empty (Off included), and `accounts` links `pi_accounts` and shares `executable`, `node` and `script`, since this provider passes Pi no setting for it.
- `refusal`, `start`: holds no requirement; each is `GUATIAO_ERR_UNSUPPORTED` with its name (Pi has no sandbox, no read-only mode and loads the person's extensions, skills and MCP servers). `start` on a spawner whose programs run elsewhere (`describe().local` false) is `UNSUPPORTED`: the gate is a file on this machine.
- Standards: `pi-oauth` and `harness-login` provide `pi`; `pi-api-key` provides nothing as a kind, but an account of it provides the API its `variable` names a key of: `ANTHROPIC_API_KEY` is `anthropic-api`, `OPENAI_API_KEY` `openai-api`, `GEMINI_API_KEY` `gemini-api`, `XAI_API_KEY` `xai-api`, as the `variable` property's `"x-provides-by-value"` says and `coqui_acp_harness::stdio::accounts::provided(info, settings)` reads (any other variable, such as an OAuth or bearer token's, provides none); the credential stays `api_key`, so a harness that accepts the API takes the key. It accepts `pi` (`auth_json` as `pi-oauth`, `auth.json` in `PI_CODING_AGENT_DIR`) and a key (`api_key` only, run as `pi-api-key` with `variable` fixed, in a directory of its own) of `anthropic-api` (`ANTHROPIC_API_KEY`), `openai-api` (`OPENAI_API_KEY`), `gemini-api` (`GEMINI_API_KEY`) and `xai-api` (`XAI_API_KEY`). It moves no endpoint: an account of those that names a `base_url`, or an `auth_token`, is `BAD_VALUE`. Pi's other providers' keys are made as `pi-api-key` accounts and are Pi's only.
- `accounts`: `harness-login` and the two kinds that were the stdio provider's. `pi-api-key` (credential `api_key`; setting `variable`, any name of ASCII letters, digits and underscores with no digit first, except the host's own `AOS_*`, `*_OVERLAY_ROOT` and `*_OVERLAY_STATE` in any case; Pi's thirteen provider key variables are the schema's `examples` for a form to suggest, never checked): the variable named carries the key and `PI_CODING_AGENT_DIR` is the `state_dir`, which holds no `auth.json` or `models.json` to override the key or its `baseUrl`. `pi-oauth` (credential `auth_json`, the text of `auth.json`; rotating): the file is placed in `state_dir` through the spawner under the rules in `coqui_acp_harness::account`; **nothing watches it and the keeper a call is handed is destroyed unused**: a sign-in Pi refreshes itself, under a lock, while it runs is told by the account provider's `watch`. A start on any kind but `harness-login` removes every credential, endpoint and cloud-identity variable Pi reads (`accounts::DEF.variables`, also the catalog's `credential_variables`) from what it starts, and from the request's environment, names compared without case on Windows. Not measured: the variables Pi's dependencies add for providers newer than 1.5.0.
- The harness has no `models` or `usage` method: both are the account provider's.
- The harness has no `login` or `renew` and takes no keeper: the account provider below answers for both. `import_session`, `export_session`: with the `history` feature the session file's, as above (a spawner that runs Pi elsewhere is refused: the file is on this machine); without it `GUATIAO_ERR_UNSUPPORTED` with a reason (after checking the account). `session_record`, `non_defaults`: the kind's defaults.

## Account provider (`PiAccounts`, id `pi_accounts`)

`AccountContract` holds it to the kind, with its one login method (`tests/account_provider.rs`). It runs no agent and no program.

- `describe`, `offers`: title `Pi accounts`; two kinds, `pi-api-key` (provides no standard as a kind: an account's `variable` picks it, as above) and `pi-oauth` (provides `pi`, rotating, keeps a directory; `renews` false); one login method, `api-key` (below), and no usage kind. Every call but `describe` and `offers` refuses `BAD_VALUE` an id that is not one and a kind it does not list, **including a kind of another provider that provides `pi`**.
- `login`: `api-key` (`accounts::KEY_METHOD`, `accounts::logins()`) takes the input `variable` (any variable name `check_variable_name` takes; Pi's provider variables are the schema's `examples`), asks for the key in a form (`api_key`, sensitive), runs no program and makes a `pi-api-key` account whose settings are `{variable}`, not checked (whether the provider accepts the key is not known without a model turn); a blank or control-character key, or a variable that is none, is `BAD_VALUE`. Any other method is `BAD_VALUE` with the terminal reason above: Pi's own sign-in needs its terminal interface. `renew`: `UNSUPPORTED` (Pi refreshes a sign-in itself, under a lock, when it needs one; it has no command that does so without a model turn).
- `watch`: looks at `auth.json` every `renew_poll_ms` through the spawner and tells the keeper `renewed` (whole credentials, `from_revision` the grant's) or `lost` (missing or blank), once each; a half-written file is neither; it writes nothing.
- `usage`: `AccountUsage` of `account_usage::read_limits`: not offered, with the reason; the automatic `local` account (Pi's own sign-in, `offers().local`) the same.
- `models`: starts `pi --mode rpc --no-session` (`AccountSettings::executable`, `node` and `script`, the query's `environment` added) through the spawner on the account, with the grant applied as `start` applies it and its login file placed and held for the call (the keeper hears a login Pi renews meanwhile), lists `get_available_models` and ends it (no session, no turn); for the `local` account nothing is applied. A list with no entry at all is `unknown`, in Pi's words: no model has a credential. A list with entries and no id in any is a `Failed` listing that says so (`ModelListing::read`). `is_default` marks the model Pi would use, and only that model has `efforts` (its `get_available_thinking_levels`) and `default_effort` (Pi's starting level): Pi lists levels for the model in use only, so the others have none and `resolved` and `version` are unset.
- `signed_in`: whether Pi has a login, with nothing started, no network and no secret in the answer (`coqui_acp_pi::signed_in::check`): signed in when a provider's key variable (`accounts::KEY_VARIABLES`) is set and not empty (named in `variable`), or `auth.json` of `PI_CODING_AGENT_DIR` (else `.pi/agent` below the home) holds an entry; signed out otherwise. A file that cannot be read is `unknown`.

## Plan limits of an account (`coqui_acp_pi::account_usage`)

`pub fn read_limits(grant: &AccountGrant) -> Result<UsageReport, ProviderError>`: the account's side, with no harness. Pi reports no plan limits, so after the grant is checked as everywhere (`BAD_VALUE` for one the provider refuses) every Pi account answers `UsageReport::unsupported` with the reason (`pi-api-key`: billed by use; `pi-oauth`: Pi reports none for the sign-in it keeps), `account` echoed. `PiAccounts::usage` answers from it.

## Environment (`coqui_acp_pi::environment`)

`ENVIRONMENT_WAYS` is `[Native, Tools]`. `NativeTools::start(Arc<coqui_acp_env::Env>, Arc<dyn CallPolicy>, cwd: Option<&str>) -> io::Result<NativeTools>` opens a loopback channel behind a random token and writes `environment.ts` (`ENVIRONMENT_SOURCE` with the launch's channel, working folder, path syntax and the environment's name, OS and shell in place of `__CHANNEL__`, `__CWD__`, `__POSIX__` and `__FACTS__`) into a private directory of its own, removed with it. `arguments()` is `["-e", file]` for `PiLaunch::extra_args`; `extension()`, `channel()` and `directory()` name the parts. `cwd` is where Pi's tools start there, the environment's own working folder when `None`.

The extension registers `read`, `write`, `edit`, `ls` and `bash` over Pi's own factories (`createReadTool(cwd, {operations})`, ...), so Pi keeps its rendering, diffs and truncation; the same name replaces the built-in. Its operations call the host, one connection each, and any failure throws (nothing falls back to this computer). A path Pi resolved against its own working folder becomes the environment's (`toEnv`). Pi's own environment variables are not sent. `find` and `grep` are registered to refuse and say to search with `bash`; `bash` states the environment's name, OS, shell and starting folder in its `promptGuidelines`. The channel is JSON lines (`token`, `op` among `read|access|exists|stat|readdir|write|mkdir|exec`; answers `{...}`, `{"error": TEXT}`, or for `exec` `{"data": BASE64}` lines and a last `{"done": true, "exitCode"}` or `{"done": true, "timedOut": true}`); a request without the token is dropped unanswered, a connection that ends ends its command, and every operation is put to the policy first. The gate stays the permission flow. Written against `@earendil-works/pi-coding-agent` 1.5.2's tool operations; not run against a real Pi.

## Errors

`Error` (`#[non_exhaustive]`): `Spawn(io::Error)`, `Refused(String)`, `Timeout { what, limit }`, `Harness(String)` in Pi's words or saying how it ended. Into `HarnessError`: `Refused` stays refused, the rest is `Failed`.

## Arguments

`cli::Args` (a `clap::Args` type) and `cli::run(&Args) -> Result<u8, String>` serve `PiAgent` on standard input and output. The crate runs no program of its own: `examples/serve_pi.rs` is a command line over them, and a host runs `run`. Flags: `--executable` (`COQUI_ACP_PI_EXECUTABLE`, default `pi`), `--node` and `--script` (`COQUI_ACP_PI_NODE`, `COQUI_ACP_PI_SCRIPT`; each needs the other), `--model`, `--effort`, `--mode`, `--allow-bypass`, `--ask-for-reads`, `--max-acp-version` (1 or 2, default 2), `--max-sessions` (8), `--working-root` (repeated; a session's `cwd` and more directories must lie in one), `--allow-network-paths`. Notices and exits go to standard error. With the `history` feature the subcommand `history export|import` (above) runs instead of serving. Exit status 0 when the client closes, 1 when reading it failed, 2 for a wrong invocation.

## Environment variables

`COQUI_ACP_PI_EXECUTABLE`, as `--executable`; `COQUI_ACP_PI_NODE` and `COQUI_ACP_PI_SCRIPT`, as `--node` and `--script`. Pi reads its own (`PI_CODING_AGENT_DIR`, `ANTHROPIC_API_KEY` and others) from the environment the agent runs in, or `PiLaunch::env`.

## Gotchas

- `abort` does not end an open dialog: Pi answers it only after the dialog is answered. Every open question is answered cancelled before the abort.
- `prompt` is answered before anything runs, and a run ends at `agent_settled`, not `agent_end`. `abort`'s response comes after the run's `agent_settled`.
- `set_thinking_level` with a level the model lacks, or with nonsense, succeeds and is clamped; the crate checks against `get_available_thinking_levels`.
- `get_state` with nothing configured answers a placeholder model (`unknown/unknown`) and `get_available_models` an empty list; a prompt is then refused. The model option shows `default`.
- Pi loads `AGENTS.md` and `CLAUDE.md` from the working directory and every parent into its system prompt, and the person's own extensions: an extension's question that this client cannot show is answered cancelled.
- A tool call Pi runs concurrently with another ends in completion order; each has its own question.
- A write's old content is read from disk when Pi starts the call, before the gate answers, so it is the file as it was; the translator reads it only inside the session's directories, and a spawner on another machine shows an add.
- A tool whose result holds an image shows its text only: the protocol's tool content has no image.
- An empty message with an image is taken by Pi 1.5.2.
- Project-local Pi extensions, settings and MCP servers are never loaded (`--no-approve`); `--approve` in `PiLaunch::extra_args` would undo that and is not advised.
- The key variable of a `pi-api-key` account is in the environment of Pi, so an approved `bash` command can read it, and so can a command remembered with "Always allow".
- On Windows nothing goes through `cmd.exe`: see `PiLaunch::command`. A `pi.cmd` the crate cannot read a script from, or no `node.exe` outside the session's directories, is `Error::Refused`.
- Everything Pi writes is the model's or Pi's: untrusted.
