# `coqui-acp-env` — API header

Header-file-style reference for the `coqui-acp-env` crate: every public item with its signature, contract and gotchas, so the crate can be used without reading its source. It ships inside the package and is self-contained. The design (the four ways, which adapter supports which) is in `docs/environments.md` of <https://github.com/Boriken-Dev/coqui-acp>.

What it is: where an Agent Client Protocol agent's work acts. An `agentic_host::Environment` (a machine, a container, a device, as the shared `environment` kind describes it) is given to an agent in one of four **ways** ([`Way`]), from the one that keeps the most of the agent to the one that keeps the least: `Native` (the harness's own backend: a Codex exec-server, a Pi extension; in `coqui-acp-codex` and `coqui-acp-pi`), `Served` (the agent's `fs/*` and `terminal/*` calls answered from the environment), `TakeOver` (the agent's own tools turned by its hook: the stopgap), `Tools` (the environment as MCP tools the agent may use). This crate holds the last three and the seams; the adapters hold the first.

What it is not: no policy (every call is put to the host's `CallPolicy`), no configuration, no list of environments, harnesses or accounts, no HTTP server (the host serves tool servers where it likes, through `ToolHost`), no kind of environment (the host makes an `Env` from a provider it loaded). Every limit is a `Limits` value with a default and no floor.

MSRV Rust 1.89. Dependencies: `agentic-host` (the contract crate only, re-exported as `coqui_acp_env::agentic_host`), `coqui-acp-api` (feature `rpc`: the JSON-RPC envelope the link answers with and the MCP tool types of `Access`), `coqui-transport` (the `Channel` the layer wraps), `serde_json`, `sha2`, `data-encoding`, `getrandom`, `tracing`, and on Unix `rustix`. Feature `testing` adds `testing::MemoryEnvironment`. Synchronous: threads and blocking I/O, no async runtime. Version `0.0.0-alpha.0`, not published; the API may change in any release before 1.0.

## The environment (`env`)

```rust
pub struct Env;   // Debug
Env::new(name: impl Into<String>, provider: Arc<dyn agentic_host::Environment>) -> Env;  .with_limits(Limits) -> Env;
    .name() -> &str; .limits() -> &Limits; .provider() -> &Arc<dyn Environment>; .info() -> EnvironmentInfo   // a provider that cannot describe itself is `Down`, with why
    .needs(Part) -> Result<EnvironmentInfo, String>; .needs_capability(&str) -> Result<EnvironmentInfo, String>   // refuses a `Down`/`Waiting` environment and a part it does not declare, in words that name it
    .spawner() / .terminal_spawner() -> Result<Object<dyn ProcessSpawner>, String>;  .start(SpawnSpec) -> Result<Object<dyn SpawnedProcess>, String>
    .read(path) -> Result<Vec<u8>, String>;  .write(path, &[u8]) -> Result<(), String>;  .list(path) -> Result<Vec<DirEntryModel>, String>;  .stat(path) -> Result<FileStat, String>
    .create_dir(path, parents: bool);  .remove(path, recursive: bool);  .call(capability, arguments_json) -> Result<String, String>
    .with_variables(ProcessVariables) -> Env; .with_variables_from(Fn() -> ProcessVariables + Send + Sync) -> Env /*asked at each start*/; .variables() -> ProcessVariables; .given(SpawnSpec) -> SpawnSpec   // see below
Env::rules(&EnvironmentInfo) -> agentic_host::path::Rules;   // the environment's own path rules, by its operating system, whatever the host runs
pub enum Part { Exec, Terminal, Read, Write, List }   // word(): "exec", "terminal", "fs.read", "fs.write", "fs.list"; declared(&EnvironmentInfo) -> bool
pub fn offered(env: &str, info: EnvironmentInfo, word: &str, declares: impl Fn(&EnvironmentInfo) -> bool) -> Result<EnvironmentInfo, String>;
pub fn briefing(&[(Arc<Env>, Vec<String>)]) -> String;   // what a session's agent is told of its environments: how each is attached, what it offers and lacks
```

```rust
pub struct ProcessVariables;   // Clone, Default, PartialEq; ProcessVariables::new() .set(name, value) .remove(name) .is_empty()
```

`ProcessVariables` are the variables the host gives every process the environment starts for the agent: a served `terminal/create`, the `exec` and terminal tools, and the commands the take-over forwards (`Env::start`, and the terminal tool's start, add them). Resolved and ordered, as the host computed them: `set` gives a value, `remove` takes the name out of the spawner's own variables, the last word on a name wins. They sit **below** the start's own: a variable a call names (`terminal/create`'s `env`) keeps its value and is never removed. `Debug` names the variables (a removal as `-NAME`) and never shows a value, since a value may be a secret. None given, nothing changes. `Env::spawner()` and `terminal_spawner()` hand out the raw spawner: a caller that starts a process through them passes the spec through `Env::given` first.

A part is **declared** when the environment's description says so: `Exec` when it hands out a spawner, `Terminal` when that spawner can give a terminal, `Read`/`List` when its files part is available and offers `read`, `Write` when it offers `write`. A refusal names the missing capability (`environment X has no capability fs.write (it offers fs.read, exec)`), and the served `fs/*` and `terminal/*` answers map that phrase to JSON-RPC `-32601`. A path is in the environment's syntax; a relative one is taken from the environment's `cwd` (refused when it names none). `write` makes the folders above the file, writes beside it and renames over it (`files::write_replacing`), and a file is read whole into one buffer of at most `Limits::message_bytes`.

```rust
pub struct Limits;   // Default, Clone, PartialEq; non_exhaustive; one builder of the field's name for each
    exec_seconds: u64 /*3600; 0 waits for ever*/, message_bytes: usize /*16 MiB: the longest file read or written whole*/, output_bytes: usize /*1 MiB: what terminal/create keeps*/,
    scrollback_bytes: usize /*4 MiB: an interactive terminal's output the tools keep*/, max_tool_sessions: usize /*256*/, hook_seconds: u64 /*30; 0: as long as the hook can wait*/,
    hook_handlers: u64 /*16; 0 any*/, hook_read_ms: u64 /*1000; 0 as long as it takes*/, prepared_seconds: u64 /*600; 0 for the session*/, max_prepared: u64 /*256; 0 any*/
```

## Policy (`policy`)

```rust
pub trait CallPolicy: Send + Sync {
    fn judge(&self, call: &Call<'_>) -> Result<(), String>;          // as a call runs; Err(reason): the agent reads it as the tool's refusal
    fn decide(&self, call: &Call<'_>) -> Decision {}                 // as the agent's hook asks, before its own rules and mode; default: judge's answer as Allow or Deny
    fn session_opened(&self, session: &str) {}  fn session_closed(&self, session: &str) {}
    fn client_said(&self, message: &Value) {}   fn agent_said(&self, message: &Value) {}   // parsed traffic, to learn a session's mode; it cannot change a message
}
pub struct AllowAll;   // the policy that allows everything: the environment's declarations are all that limit a tool
pub enum Decision { Allow, Ask(String), Deny(String) }   // non_exhaustive; Ask: the agent asks the person, whatever its mode and rules say
pub struct Call<'a> { pub session: Option<&'a str>, pub environment: &'a str, pub info: &'a EnvironmentInfo, pub agent_mode: Option<&'a str>, pub agent_home: Option<&'a str>, pub project: Option<&'a str>, pub action: Action<'a> }   // non_exhaustive; Call::new(env, info, action).session(..).agent_mode(..).folders(agent_home, project)
pub enum Action<'a> { Read(&str), Write(&str), List(&str), Run { program: &str, args: &[String], cwd: Option<&str>, script: Option<&str> }, Shell { command }, Terminal { cwd }, Capability(&str) }   // non_exhaustive; Action::run(program, args, cwd) finds the script
```

Every tool calls `judge` before it acts: `fs_read` `Read`, `fs_write` `Write`, `edit` `Read` then `Write`, `apply_patch` `Write` for each file (and `Read` for each it updates), `fs_list` `List`, `exec` `Run`, `terminal_open` `Terminal`, `terminal_send` `Shell` (the text typed), `call_NAME` `Capability`; a command the take-over rewrites is `Shell` (judged again when its `env-exec` arrives, since the session's mode may have changed meanwhile); served `fs/*` and `terminal/create` are judged the same way (`Served::with_policy`). `agent_mode` is the agent's own word for its permission mode as its hook reports it, translated to a harness-neutral id (`manual`, `accept_edits`, `auto`, `plan`, `bypass`, `dont_ask`); it can only make a policy stricter. `client_said` sees every client message the layer parses (`initialize` and `session/*` requests, and any message with a backslash); `agent_said` every agent message with an `id` and the mode updates. `Run` carries the program's arguments, and `script` for a shell given one (`sh -c "ls && rm x"`, `pwsh -Command ...`, `cmd /c ...`: the argument after the flag), so a policy can judge each command a line holds. `agent_home` and `project` are the agent's own settings folder (the value of `ToolHook::home_variable` in the agent's process) and the session's working folder on the agent's computer, so a policy can find the person's own rules for the agent; they are set where the hook asks and when its command runs, never for a tool. `decide` is asked where the agent's hook is (a shell command, and a call to an environment's MCP tool, see Take-over) and may answer `Ask`; `judge` is asked as the call runs, where nobody can be asked, so a policy that asked at the hook allows what the person allowed. A host's permission modes, a gate and a list of protected places are policies; none is here.

## Served and the layer (`served`, `layer`, `link`)

```rust
pub struct Served;   // Debug; Served::new(Arc<Env>) .with_policy(Arc<dyn CallPolicy>)
    .env() -> &Arc<Env>;  .client_capabilities() -> Value;   // {"fs": {"readTextFile", "writeTextFile"}, "terminal"}: true only for what the environment declares and is ready for
    .answer(method: &str, params: &Value) -> Result<Value, (i64, String)>;  .end_all()   // kills the terminals the agent left running
pub fn serves(method: &str) -> bool;   // fs/read_text_file, fs/write_text_file, terminal/{create,output,wait_for_exit,kill,release}
pub struct EnvLayer<'a, C: coqui_transport::Channel + ?Sized>;   EnvLayer::new(&C, Option<&Arc<Link>>);   // implements Channel; dropping it closes the link
```

`fs/read_text_file` honours `line` and `limit`; `terminal/create` merges standard error into the output, keeps the latest `outputByteLimit` bytes (default `Limits::output_bytes`, a cut never inside a character) and says `truncated`. The layer wraps the channel **to the client**: what the agent's driver receives is what the client sent after the link rewrote it, and what the driver sends is answered by the host when it is a call the link serves, else goes on to the client. A prompt that waits for its session's hook holds back what the client sends after it.

```rust
Link::builder() -> LinkBuilder;   LinkBuilder: .run(Arc<Env>) .serve(Arc<Env>) .tool(Arc<Env>) .policy(Arc<dyn CallPolicy>) .tool_host(Arc<dyn ToolHost>) .agent(AgentTools) .own_work(Fn(&str) -> Option<String>) .note(..) .build() -> Result<Option<Arc<Link>>, String>
pub enum AgentTools { Standard, Own { harness: String, vendor: Option<Arc<dyn HookVendor>>, forwarder: Option<Forwarder> } }
pub trait ToolHost: Send + Sync { fn offer(&self, name: &str, access: Arc<Access>, transport: ToolTransport) -> Result<ToolOffer, String>; }
pub enum ToolTransport { Http, Stdio { version: u64 } }   pub struct ToolOffer { pub entry: Value, pub guard: Box<dyn Send + Sync> }   // ToolOffer::new(entry, guard); dropping the guard ends the bearer
Link: .client_said(Vec<u8>) -> Said;  .agent_said(&[u8]) -> bool;  .next_answer() -> Option<Vec<u8>>;  .holding() -> bool;  .release() -> Option<Said>;  .briefing() -> String;  .note(impl Into<String>)   // a line the briefing ends with, also LinkBuilder::note; at most 64, none twice
      .close();  .gives_plugins() -> bool;  .plugins_are_hosts();  .interception() -> Option<&Interception>
pub enum Said { On(Vec<u8>), Answered(Vec<u8>), Held }
pub struct Placement { pub run, pub serve: Option<String>, pub tools: Vec<String> }   Placement::in_message(first: &[u8], key: &str) -> Result<Placement, String>; .is_plain()
```

`build` returns `None` when nothing is asked. With `serve`, `initialize`'s `clientCapabilities.fs` and `.terminal` are replaced by what the environment offers (the client's own claims are never kept). With `tool`s and a `ToolHost`, each session request gains one MCP server `env_NAME` per environment, as an HTTP entry when the agent said it takes HTTP in `initialize`, else a stdio entry (`ToolTransport::Stdio` with the ACP version; `"type": "stdio"` from version 2), after removing any `env_*` server the client put there; the bearer is bound to the session once the agent opens it, and ends with `session/close`, with the connection, or at once when the agent refused the request. `Own` agents (they do their own file and shell work) served from an environment that is not the host's (`EnvironmentInfo::local` false) and not the one they run in are **taken over**: the link needs the adapter's `vendor` and the host's `forwarder`, writes a plugin for each session request into `_meta`, merges it (objects by key, lists by appending; a value of the client's where the host's object or list goes refuses the request), and holds each session's prompts until its hook reports it is in force (`hook_seconds`), refusing them when it does not. An agent that runs in the environment it is served from, or whose environment is local, needs none. The first prompt of each session gets a text block first, from `briefing`.

## Tools (`mcp`)

```rust
pub const SERVER_PREFIX: &str = "env_";  pub fn server_name(env: &str) -> String;   // "my env.1" -> "env_my_env_1"
pub struct Access;   Access::new(Arc<Env>) | Access::with_policy(Arc<Env>, Arc<dyn CallPolicy>);   .list() -> coqui_acp_api::mcp::ToolList /*tools/list*/;  .call::<A: ToValue>(tool: &str, &A) -> ToolResult /*tools/call, with the struct the tool takes*/;  .answer(&ToolCall) -> ToolResult /*tools/call as a transport carries it*/;  .opened(session);  .env();  .calls() -> &AtomicUsize
```

One `Access` is what one bearer opens: the tools of one environment for one session, as MCP `tools/list` and `tools/call` values with no transport. Tools, each only when the environment declares what it needs: `exec` (`program`, `args`, `cwd`; answers `exit: CODE` and the output; ended at `exec_seconds`), `terminal_open|send|read|close`, `fs_read` (`path`, `line`, `limit`), `fs_write`, `edit` (`old_string`, `new_string`, `replace_all`: replaced as bytes, so a file that is not UTF-8 keeps every byte the edit does not change), `apply_patch` (`*** Begin Patch` with `Add File` and `Update File`; every hunk is found before anything is written; no delete or move), `fs_list`, and `call_NAME` for each capability of the environment's own (`.` in a name becomes `_`). Each tool's arguments are a struct of its own, public in `mcp` (`ExecArgs { program, args, cwd }`, `TerminalOpenArgs { shell, cwd }`, `TerminalSendArgs { id, text }`, `TerminalReadArgs { id, wait_ms }`, `TerminalCloseArgs { id }`, `FsReadArgs { path, line, limit }`, `FsWriteArgs { path, content }`, `EditArgs { path, old_string, new_string, replace_all }`, `ApplyPatchArgs { patch }`, `FsListArgs { path }`; all `Default`, `ToValue`, `FromValue`, `Schema`): `list` gives each tool the schema of its struct (`ToolInfo::taking`), `call` takes the struct, and `answer` reads a call off the wire into it, refusing a wrong type as a result that names the tool and the member. A `call_NAME` tool takes `CapabilityArgs { arguments: Option<Map> }`, a map, because the capability's own shape is only the environment's to know. A refusal is a result with `isError`. There is no `glob` or `grep`: the shared kinds have no search.

## Take-over (`hook`, `intercept`, `private`)

```rust
pub trait HookVendor: Send + Sync { fn tool_hook(&self) -> ToolHook; fn hooks_delivery(&self, &HooksRequest) -> Option<HooksDelivery>; }   // an adapter's: how its hook is read, answered and delivered
pub struct ToolHook { pub tools: Vec<HookTool>, pub pass_prefixes, name_at, input_at, mode_at, modes: Vec<ModeWord>, deny, deny_reason_at, rewrite, rewrite_input_at,
    ask: Option<String>, ask_reason_at: Option<String> /*the answer that has the agent ask the person; none: a question is a refusal*/,
    mcp_prefix: Option<String>, mcp_separator: Option<String> /*how the agent names an MCP server's tool: PREFIX SERVER SEPARATOR TOOL*/,
    home_variable: Option<String> /*the variable naming the agent's own folder*/, call_name_at: Option<String> /*below `_meta` of a tool_call update: the tool's name*/,
    min_version: Option<String> /*the oldest agent the hook is honoured in*/, started_by_answer: bool /*false; true: the agent's answer to a session request says its hook is in force, so no start hook is needed*/ }   // ToolHook::new(tools, (name_at, input_at), (deny, reason_at), (rewrite, input_at)); the rest are set as fields
pub struct HookTool { name, role: ToolRole, command: Option<String>, shell: Option<ShellFamily> }   // HookTool::shell(name, key, ShellFamily) | ::background(name, key, ShellFamily) | ::files(name) | ::passes(name)
pub enum ToolRole { Shell, Background /*a watcher that goes on after the call (Claude Code's Monitor): turned like a shell, never named as the way to run a command*/, Files, Pass }   pub enum ShellFamily { Bash, Zsh, Powershell, Cmd, Other }   pub struct ModeWord { word, mode }   // ModeWord::new
pub enum HookKind { Start, PreTool }  pub struct HookCommand { kind, command }  pub struct HooksRequest { commands, timeout_seconds }  pub struct DeliveredFile { path, text }
pub struct HooksDelivery { files: Vec<DeliveredFile>, folder: String, meta: Value }   pub const PLUGIN_PATH: &str = "{path}";   // in `meta`, a string that is exactly this becomes the folder's absolute path
pub struct Forwarder { program, before, subcommand /*"hook-forward"*/, label }   Forwarder::new(program) .before(Vec<String>) .subcommand(..) .label(..)
Interception::open(Arc<Env>, Arc<dyn HookVendor>, Forwarder, Arc<dyn CallPolicy>, tools: &[Arc<Env>]) -> io::Result<Interception>;   .plugin_for(request_id, cwd) -> Result<Value, String>;  .answered(request_id, Option<&str>);  .closed(session);  .started(session) -> bool;  .seconds() -> u64;  .channel_of(request_id) -> Option<PathBuf>;  .min_version() -> Option<&str>;  .saw(session, &update) -> Result<(), String>
pub fn forward(label: &str, kind: &str, channel: &Path, id: Option<&str>, stdin: impl Read, stdout: &mut impl Write, stderr: &mut impl Write) -> u8;   // what the host's forwarder subcommand runs
pub fn evaluate(&ToolHook, &Scope, &dyn CallPolicy, &Value, prepare) -> Verdict;  pub fn answer(&ToolHook, Verdict) -> Option<String>;  pub fn rewritten(prefix, id, ShellFamily, original) -> Result<String, String>
pub struct Scope<'a> { env, info, session, servers: &[(&str, &EnvironmentInfo)], agent_home, project }   // non_exhaustive; Scope::new(env, &info).session(..).servers(..).folders(agent_home, project)
pub enum Verdict { Deny(String), Rewrite(Map<String, Value>), Ask { reason: String, input: Option<Map<String, Value>> }, Pass }   // Ask with an input: the question and the rewritten command in one answer   pub const KIND_TOOL/KIND_EXEC/KIND_START: &str = "env-tool"/"env-exec"/"env-start";  pub const REFUSED: u8 = 2; pub const NOT_RUN: u8 = 126
```

The host's own program carries a subcommand (`hook-forward` by default) that calls `forward` with its own streams and exits with the status it answers: for `env-tool` 0 with the agent's answer printed, or 2 with why on standard error; for `env-exec` the command's own status or 126 when nothing ran; for `env-start` 0 or 1. The hook **changes where a command runs, never whether it may**: a shell tool's command is judged by the policy, rewritten to `FORWARDER env-exec ID; exit $?; ORIGINAL` (PowerShell: a `try`/`finally` with the original as the body of a script block that is never invoked; a command naming `trap` or `#requires` is not rewritten), and answered with a rewritten input and **no decision**, so the agent's own mode and the person's rules judge the call as rewritten. A policy that answers `Ask` for a command has the agent ask the person with the rewritten command in the same answer, so what the person allows is what runs in the environment (an agent with no `ask` answer is refused with the reason). A call to a tool of an environment's own MCP server (`mcp_prefix` + `env_NAME` + `mcp_separator` + tool, for the scope's environment and its `servers`) is put to `decide` first, whatever the agent's mode (bypass included) and before its own rules: `fs_read` `Read`, `fs_list` `List`, `fs_write` `Write`, `edit` `Read` then `Write`, `apply_patch` `Write` for each file, `exec` `Run`, `terminal_open` `Terminal`, `terminal_send` `Shell`, `call_NAME` `Capability`; a refusal wins over a question, and an allowed call goes on as it did (`pass_prefixes`). A file tool is refused naming the MCP tools that do the same there; a tool that touches nothing of the computer (`ToolRole::Pass`, `pass_prefixes`) goes as it is; **every other is refused**. Every failure refuses the call and nothing runs on the host: a forwarder that cannot read its channel or reach the host, a payload past `message_bytes`, an answer not signed for the request, one budget of `hook_seconds` for the connection and every read, an `env-exec` naming no command this session's hook prepared within `prepared_seconds` (at most `max_prepared` wait; the oldest is dropped), a connection past `hook_handlers`, one that sends nothing within `hook_read_ms`. The channel is a loopback TCP port; its address and secret are in a file in a private directory (`private::Private`: this user's alone, `0700` or an ACL) written for each session request; a request names its secret by a public key and signs itself with HMAC-SHA-256, and the host signs its answers, so the secret never crosses the channel. The loopback peer's user is not checked (the secret is the guard). `Link::agent_said` follows `session/update`'s `tool_call` and `tool_call_update` (`Interception::saw`): a call announced with a tool name at `ToolHook::call_name_at` that is reported `completed` must be a tool that passes or a command this session's hook prepared; when a file tool, an unlisted tool or an unprepared command ran, the link queues `session/cancel` for the agent (`next_answer`), so nothing more runs on this computer in the turn. A session request is refused when the agent's `initialize` says (`agentInfo.title`, its first dotted number) a version older than `min_version`, or, with `LinkBuilder::own_work`, when `agentInfo.name` is an agent that does its own work and no take-over was made for it where one is needed. The forwarder reads `home_variable` in the agent's process and sends it beside the payload (`Call::agent_home`; a value the agent's own payload carries under that key is dropped). The agent's hook must fail closed itself: the adapter's `hooks_delivery` says how (Claude Code: `|| exit 2` and `onFailure: "block"`).

## Other

```rust
pub enum Way { Native, Served, TakeOver, Tools }   // best first; name(); moves_own_tools() is false only for Tools
pub struct Ways;   Ways::new(&'static [Way]) /*const*/;  .all();  .supports(Way);  .preferred() -> Option<Way>;  .pick(unavailable: &[Way]) -> Option<Way>
pub mod patch { count(bytes, old) -> usize;  replace(bytes, old, new, all, limit) -> Result<Vec<u8>, String>;  parse(text) -> Result<Patch, String>;  Patch::paths() -> Vec<&str>;  Patch::apply(read, write) -> Result<Vec<String>, String> }
pub mod remote { Remote /*a process as Read/Write ends and an exit code*/;  code_of(&ProcessExit) -> i32 }
pub mod testing { MemoryEnvironment }   // feature `testing`
```

`testing::MemoryEnvironment`: files in memory below `/`, starting in `/work`, and scripted programs (`echo`, `cat`, `printenv`, `pwd`, `exit N`, `true`, `false`, `fail`, `hang`, and `sh`/`bash`/`pwsh`/`cmd` running one of them with `-c`, or line by line on a terminal), behind the real `Environment` kind. Builders `with_file`, `without_exec`, `read_only`, `without_files`, `in_state`, `local`, `with_capability`; `file(path)`, `put`, and `log()` (what reached it: `spawn`, `open`, `list`, `remove`, `call`).

## Gotchas

- Paths are in the environment's syntax, never the host's: a Windows host serving a Linux environment passes `/work/a`, and the path rules (`Env::rules`) are the environment's.
- The spawner merges standard error into standard output (`ErrorOutput::Merged`), and a terminal is the spawner's `terminal` option; `open_terminal` and the `exec` source of an environment are not used, so an environment that lacks a spawner runs nothing here.
- `ToolHost` is the host's: it mints a bearer, serves the `Access`, and drops the guard to end it. An entry's name is `server_name(env)`.
- The take-over matches tool names; a tool an adapter does not list is refused, never let through. It is the stopgap for an agent with no backend of its own.
- A `Link` serves one connection. Its served calls run on a thread each, and answers reach the agent through `next_answer`, which `EnvLayer::receive` drains first.
