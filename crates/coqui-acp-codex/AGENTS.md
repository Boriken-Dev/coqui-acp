# `coqui-acp-codex` — API header

Header-file-style reference for the `coqui-acp-codex` crate: every public item with its signature, contract and gotchas, so the crate can be used without reading its source. It ships inside the package and is self-contained. Development documentation lives with the source at <https://github.com/Boriken-Dev/coqui-acp>.

Cargo feature `history` (off by default): export and import of Codex's rollout in the standard history format. MSRV Rust 1.89. A default build depends on `coqui-acp-api`, `coqui-acp-harness` (with its `kind` feature), `serde_json` and `clap` (the `cli` arguments). Version `0.0.0-alpha.0`, not published; the API may change in any release before 1.0. Tested with Codex 0.164.0 and 0.166.0 (`TESTED_VERSIONS`).

Imports: everything is at the crate root, and `parse` is public. `coqui_acp_codex::harness` is `coqui-acp-harness`, for its events, processes and ACP server; `Launch`, `PlainSpawn`, `Spawn` and `Spawned` are re-exported from it.

`access::TARGET: Target` is Codex's table for an `Access`, under the AOS harness id "codex": `Access::translate(&TARGET)` says each setting's words and what it cannot express (`coqui_acp_harness::Target`).

No `unsafe` code (`#![forbid(unsafe_code)]`). No process-wide state.

## Launch (`CodexLaunch`)

```rust
#[non_exhaustive]                                       // Clone, PartialEq; Debug shows env names only
pub struct CodexLaunch {
    pub executable: OsString,                  // "codex"
    pub cwd: PathBuf,
    pub thread: ThreadStart,                   // New | Resume(id) | Load(id)
    pub model: Option<String>,
    pub effort: Option<String>,
    pub developer_instructions: Option<String>,
    pub mcp_servers: Vec<McpServer>,
    pub additional_directories: Vec<PathBuf>,
    pub working_roots: Vec<PathBuf>,           // a resumed thread's own directory must lie in one; empty takes any
    pub approval_policy: Option<String>,       // untrusted, on-failure, on-request, never
    pub sandbox: Option<String>,               // read-only, workspace-write, danger-full-access
    pub access: Option<Access>,                // None; `apply_access(access)` fills approval_policy (ask untrusted, edits on-request, never never), sandbox (none danger-full-access, workspace workspace-write, read-only read-only) and thread_config sandbox_workspace_write.network_access (workspace only), each one the launch does not name itself
    pub allow_bypass: bool,                    // false: the Bypass mode is not offered
    pub modes: Option<Vec<Mode>>,              // those named widen the host's mode and stricter ones (Bypass still needs allow_bypass)
    pub thread_config: Map<String, Value>,     // merged into the thread's config, as given
    pub config_overrides: Vec<(String, Value)>,
    pub hooks: Vec<(String, Value)>,           // hooks given by flag, `--config=hooks.EVENT=...` (event name, list of matcher groups); a session with one makes Codex trust it, see Take-over
    pub extra_args: Vec<OsString>,             // the caller's own, after the overrides, unchecked
    pub client_info: ClientInfo,               // how it names itself in initialize; this crate by default
    pub env: BTreeMap<OsString, OsString>,
    pub clear_env: bool,
}
pub fn CodexLaunch::new(cwd: impl Into<PathBuf>) -> CodexLaunch
pub fn launch(&self) -> Launch                 // app-server and one --config=key=value per override
pub fn config(&self) -> Map<String, Value>     // mcp_servers, sandbox_workspace_write.writable_roots, thread_config
pub fn skill_roots(&self) -> Vec<String>       // the Agent Skills directory of each
pub fn has_server(&self, name: &str) -> bool   // in mcp_servers or thread_config
pub fn thread_params(&self) -> Value           // thread/start's, or thread/resume's with threadId and excludeTurns
#[non_exhaustive] pub enum ThreadStart { New, Resume(String), Load(String) }
#[non_exhaustive] pub struct ClientInfo { pub name: String, pub title: String, pub version: String }
pub fn ClientInfo::new(name, version) -> ClientInfo
pub fn valid_config_key(key: &str) -> bool;  pub fn toml_value(value: &Value) -> String
pub fn valid_thread_id(id: &str) -> bool       // letters, digits and dashes, 1 to 128
```

The command line holds only `app-server` and the overrides, each one argument `--config=<key>=<value>`: a key part that is not letters, digits, `_` and `-` is a quoted TOML string, and every value is TOML written here (strings with quotes, backslashes and control characters escaped, arrays, objects as inline tables, `null` as `""`), so no value can end its own or start another. MCP servers are `config.mcp_servers.<name>`: `{command, args, env}` for stdio, `{url, http_headers}` for HTTP; Codex has no SSE. Session-supplied servers set `tool_timeout_sec` to 3600 so a tool can wait for a person.

## Session (`CodexSession`)

```rust
pub fn CodexSession::start(launch: &CodexLaunch, spawn: &dyn Spawn, settings: CodexSettings,
    sink: impl Fn(Event) -> bool + Send + Sync + 'static) -> Result<CodexSession, Error>
pub fn thread(&self) -> String                                 // the thread the session is on: the opened one, or the last `new_thread` made
pub fn new_thread(&self) -> Result<String, Error>               // `thread/start` with the launch's parameters on the same app server (a new thread though the launch resumed one); prompt, interrupt and steer then name it and the parser follows it; model, effort and a chosen mode stay; the old thread is left, not closed
pub fn version(&self) -> Option<&str>
pub fn models(&self) -> Option<&[Model]>                        // None: not listed or could not be
pub fn choice(&self) -> (Option<String>, Option<String>)        // model and effort the next turn names
pub fn set_model(&self, model: Option<&str>);  pub fn set_effort(&self, effort: Option<&str>)
pub fn prompt(&self, content: &[Content]) -> Result<(), Error>
pub fn interrupt(&self) -> Result<(), Error>
pub fn steer(&self, turn: &str, content: &[Content]) -> Result<String, Error>   // writes turn/steer and gives its message id
pub fn request(&self, method: &str, params: Value, limit: Duration) -> Result<Value, Error>
pub fn limit_of_message(message: &Value, exhausted: Option<&LimitHit>) -> Option<LimitHit>   // an `error` / `turn/failed` / failed `turn/completed` message (or the error object itself) that states a limit: `kind` and `continuable` by the `codexErrorInfo` variant (usage, rate, spend and transient ones continuable; context window and session budget not), `text` the error's words, `resets_at` from `resetsAt` else `exhausted` (the window or spend control the account said was used up, which also gives `bucket`); None for a failure that is no limit. What a host reading the lines itself calls, as the provider does
pub fn read_usage(&self) -> Result<Vec<Bucket>, Error>      // account/rateLimits/read: needs no turn; the answer is the base later updates merge into
pub fn CodexSession::read_models(launch: &CodexLaunch, spawn: &dyn Spawn, settings: CodexSettings) -> Result<ModelRead, Error>   // starts app-server, initializes, lists models, asks account/read, ends it: no thread, no turn
#[non_exhaustive] pub struct ModelRead { pub models: Option<Vec<Model>>, pub rows: usize, pub signed_out: bool }   // rows: the entries the list held that are not hidden, one with no id included; signed_out: account null with requiresOpenaiAuth
pub fn CodexSession::read_account_usage(launch: &CodexLaunch, spawn: &dyn Spawn, settings: CodexSettings) -> Result<Vec<Bucket>, Error>   // starts app-server, initializes, reads, ends it: no thread, no turn
pub fn close(&self)                                              // also on drop
#[non_exhaustive] pub struct Model { pub id: String, pub name: String, pub description: Option<String>,
    pub efforts: Vec<String>, pub default_effort: Option<String>, pub is_default: bool }
pub fn models_of(result: &Value) -> Option<Vec<Model>>          // hidden models left out; None: no list at all
pub fn version_of(answer: &Value) -> Option<String>             // from initialize's userAgent
pub fn user_input(content: &[Content]) -> Result<Vec<Value>, Error>
```

`start` spawns the app server, sends `initialize` (as `coqui-acp-codex`) and `initialized`, lists `model/list` page by page, sends `skills/extraRoots/set` when there are directories, and `thread/start` or `thread/resume` with `thread_params`, then `skills/list` for `cwd`: the enabled skills go to `sink` as one `Event::Commands`, and a prompt (or steer) whose first text opens with `/name` of one is sent as text `$name …` plus a `skill` input item; an answer of an error lists none. A resumed thread other than the one asked for is `Error::Harness`, and the app server is ended. For `Load` the earlier turns of `thread/resume`'s answer go to `sink` as history, the person's messages included, the latest `max_history_turns` of them. A version not in `TESTED_VERSIONS` is an `Event::Notice`. Events reach `sink` from a thread of the session's own until it answers `false`; the output's end is one `Event::Exited`, saying how Codex ended and the last lines it wrote that were not protocol, standard error's included; none after `close`.

A `turn/start` that goes unanswered within `request_timeout` fails the prompt, and that turn is interrupted whenever it shows itself: its answer, its start and its end touch no later turn. `prompt` sends `turn/start` with the input (text; an image as a data URL; a link as `[@name](uri)`; a text resource in `<context ref="uri">…</context>`; an image resource as an image; any other resource is `Error::Refused`) and the chosen model and effort, and returns once Codex has answered. The first prompt's first line, cut to 80 bytes, is the `Event::Title`. `interrupt` sends `turn/interrupt` with the running turn's id and does not wait; with no turn running it does nothing.

`steer` writes `turn/steer` with `expectedTurnId` and `clientUserMessageId`. The output thread
reports the reply as `Event::Steered`. A successful reply is `Now`, even if the turn is then
interrupted. A refusal or a process gone before replying is `NotTaken`. Closing the session
settles any outstanding steers. Codex cuts the answer it is writing when it accepts a steer.

`SessionSettings` (`ToValue`, `FromValue`, `Schema`, `Default`; `.settings() -> CodexSettings`) is every one of these as a setting of a provider, written flat and optional (absent keeps the default below): the `SessionLimits` keys of `coqui_acp_harness` (`max_line_bytes`, `tail_lines`, `tail_line_bytes`, `initialize_timeout_ms`, `request_timeout_ms`, `exit_wait_ms`, `exit_poll_ms`, `close_wait_ms`, `max_tools`, `max_queued_writes`, `title_bytes`, `version_wait_ms`, `version_bytes`, `warm_ahead`, `warm_idle_ms`, `warm_scope`), `max_model_pages`, `max_history_turns`, `list_models`, `resume_unconfirmed_environment`, `max_tool_title_bytes`, `max_told_bytes` and `max_streamed_messages`.

`CodexSettings` (`new()`, `Default`; set its fields): `max_line` (64 MiB), `tail_lines` (8), `tail_line_bytes` (512), `initialize_timeout` (20 s), `request_timeout` (30 s), `exit_wait` (1 s), `max_tools` (4096 items kept), `max_model_pages` (10), `max_history_turns` (1000). Also: `parser` (`ParserLimits`: `max_title_bytes` 256, `max_told_bytes` 16 KiB, `max_streamed` 64), `list_models` (true; Codex's models failing to list stops nothing), `exit_poll` (100 ms), `close_wait` (2 s), `max_queued_writes` (1024), `title_bytes` (80), `version_wait` (10 s; 0 does not ask), `version_bytes` (4096), `on_line: Option<LineHook>`, `check_config: Option<AnswerCheck>` (asks `config/read` before the thread; a refusal fails the start), `check_thread: Option<AnswerCheck>` (the answer that opened the thread; the same), `warm: WarmPolicy` (`coqui_acp_harness`'s; default none ahead, 300 s idle, empty scope). A resumed or loaded thread whose own directory lies outside `working_roots`, links followed, is refused.

## Parser (`coqui_acp_codex::parse`)

```rust
pub type Writer = Arc<dyn Fn(&Value) -> io::Result<()> + Send + Sync>;
pub type Answer = (String, Result<Value, String>);
pub const ALLOW_ONCE: &str = "accept";  pub const ALLOW_SESSION: &str = "accept_for_session";
pub const ALLOW_RULE: &str = "accept_with_rule";  pub const ALLOW_ALWAYS: &str = "accept_always";  pub const REJECT: &str = "decline";
pub const ALLOW_NETWORK_RULE: &str = "allow_network_rule";  pub const REJECT_NETWORK_RULE: &str = "reject_network_rule";
pub fn Parser::new(writer: Writer, max_tools: usize) -> Parser
pub fn Parser::with_limits(writer: Writer, max_tools: usize, limits: ParserLimits) -> Parser
pub fn kept_output(&self) -> usize
pub fn line(&mut self, message: &Value) -> Vec<Event>
pub fn history(&mut self, turn: &Value) -> Vec<Event>
pub fn turn(&self) -> Option<&str>;  pub fn started(&mut self, turn: &str);  pub fn interrupting(&mut self)
pub fn set_thread(&mut self, thread: &str);  pub fn prompting(&mut self);  pub fn abandon(&mut self, request: &str)
pub fn answers(&mut self) -> Vec<Answer>
pub fn id_text(id: &Value) -> String
pub fn git_patch(path: &str, change: FileChange, diff: &str) -> String   // `diff` as Codex sends it: the file's text for Add and Delete (one hunk of it, none when empty), hunks for Modify, with `\n\nMoved to: PATH` after them for a move (`rename from`, `rename to`)
```

| Message | Events |
| --- | --- |
| `item/agentMessage/delta`, `item/completed` `agentMessage` | `MessageChunk` by item id, `MessageEnd`; text not streamed is told whole |
| `item/reasoning/summaryTextDelta`, `textDelta`, `item/completed` `reasoning` | `ThoughtChunk`, `ThoughtEnd` |
| `collabAgentToolCall` items | `Tool` (`spawnAgent`, `wait`, `closeAgent`, ...) and a `Child` for each thread in `receiverThreadIds` or `agentsStates`, named by its thread id: a spawn gives title, task, model and `Starting`; `agentsStates[thread].status` gives the state (`running`, `completed`, `errored`, `interrupted`/`shutdown`) and its `message` the result. A call that was accepted is never `Completed` by itself. Codex sends a child's own messages on its own thread, which the parser leaves out, so a Codex child has no progress. Built from the app-server schema, not a recording |
| `subAgentActivity` items | `Child` named by `agentPath`, `Working` on `started`, `Completed`, `Cancelled` on `interrupted` |
| `commandExecution` items, `item/commandExecution/outputDelta` | `Tool` (`exec_command`, execute, its terminal) and `Terminal`: the command, output, exit code; `declined` fails |
| `fileChange` items | `Tool` (`apply_patch`, edit) with a diff per change, its `patch` a git patch (`git_patch`): Codex's hunks for an update, the file's text as one hunk for an add or a delete |
| `mcpToolCall`, `dynamicToolCall` | `Tool` named `mcp__<server>__<tool>`, its result or error text as a `ToolChunk` |
| `webSearch`, `imageView` | `Tool` |
| `turn/plan/updated` | `Plan` |
| `thread/tokenUsage/updated` | `Usage` of `last`: cached input split out, not cumulative, no cost, context used and `modelContextWindow`; its `spend` is the thread's `total` (cached split out, reasoning kept, `cost_micro_usd` unset), which a resumed thread carries over from its earlier turns; another thread's has no `spend`; `turn` holds the running turn's own counts in all its requests (the thread's `total` less what it was when the turn began, cached input split out, `reasoning` the part of the output that was reasoning), which the turn's answer reports as its `usage` (`inputTokens`, `outputTokens`, `cachedReadTokens`, `cachedWriteTokens`, `thoughtTokens`) in place of the last request's |
| `account/rateLimits/updated` | merged into the last `account/rateLimits/read` (a sparse update: an object merges key by key, a null clears nothing), then `Buckets` for that limit when its buckets changed, none when they did not; the exhausted window kept for the limit error that follows |
| `account/rateLimits/read` answer | `Buckets` of every limit (`CodexSession::read_usage`, asked by the harness once the session has opened, after each turn and on each poll, through `Conversation::read_usage`; the answer is applied where it is read, so an update read after it is kept, and a used-up window in it names a later limit error): `rateLimitsByLimitId`, else `rateLimits`; each snapshot's window is `<limitId>:<five_hour|weekly|primary|secondary>` (300 min, 10080 min, else its position), `usedPercent` as permille of 1000, a fixed window with `windowDurationMins` as its length and `resetsAt`, `ok` below 100 and `exhausted` from 100; `limitName` the label; `normalModelSlug` makes the coverage `only {slug}`, else unknown; `individualLimit` is `<limitId>:spend_control` (permille `1000 - remainingPercent * 10`, exhausted when `spendControlReached` or none remains); `ordinaryUsageAllowed: false` holds every bucket exhausted until a later read says otherwise (Codex: recovery is not to be inferred from percentages); `credits.balance` is left unmapped, its unit being unknown |
| `turn/completed`, `turn/failed` | `TurnEnd`: an error (`error` kept for the turn, else the turn's own) that is a limit ("Limits" below) is `Limited`; `interrupted`, or `failed` after `interrupting`, is `Stopped(Cancelled)`; `failed` is `Failed` with a `TurnFailure` ("Failures" below); else `Stopped(EndTurn)`. Before it an `Event::TurnMeta` says what the turn ran on and what its error said, which the connection puts in the answer's `_meta` |
| `error` | kept for the running turn's end, unless Codex will retry or it names another turn |
| `model/rerouted` | the turn's model becomes `toModel`; a `Notice`, and the answer's `_meta` `codex:rerouted_from` and `codex:reroute_reason` |
| `thread/compacted`, `contextCompaction` items | `Compaction` |
| `warning`, `configWarning`, `deprecationNotice`, `guardianWarning`, an MCP server that failed to start | `Notice` |
| `thread/name/updated` | `Title` |
| an answer to our request | kept for `answers`, never an event |

### Limits

A turn that ends in an error is a limit of the standard form (`coqui_acp_api::usage::LimitHit`, the answer's `_meta` under `LIMIT_META_KEY`) when the error's `codexErrorInfo` says an allowance is used up, and a failure when it says anything else. The variant is a string or an object with one key; its name is compared with case and underscores removed, so `usage_limit_exceeded` is `usageLimitExceeded`. The schema read is `app-server-protocol/schema/typescript/v2/CodexErrorInfo.ts` at `rust-v0.166.0`, at `rust-v0.172.0`, which adds the spend limits, `bioPolicy` and `inferenceHookDenied`, and at `rust-v0.180.0`, which adds `gatewaySpendLimitExceeded`.

| `codexErrorInfo` | `kind` | `continuable` | Reset |
| --- | --- | --- | --- |
| `usageLimitExceeded` | `usage_quota`; `credit` when the turn's snapshot says `rateLimitReachedType` `workspace_owner_credits_depleted` or `workspace_member_credits_depleted` | true | the error's `resetsAt`, else the used-up window's (`bucket` `<limitId>:five_hour` or `weekly`) |
| `rateLimitExceeded`; `httpConnectionFailed`, `responseStreamConnectionFailed`, `responseStreamDisconnected`, `responseTooManyFailedAttempts` with `httpStatusCode` 429 | `rate_limit` | true | the error's `resetsAt` when it has one |
| `apiKeySpendLimitExceeded`, `projectSpendLimitExceeded`, `organizationSpendLimitExceeded`, `gatewaySpendLimitExceeded` | `credit` | true | the error's `resetsAt`, else the used-up spend control's (`bucket` `<limitId>:spend_control`: `spendControlReached`, or no `remainingPercent`) |
| `sessionBudgetExceeded` | `credit` | false (a budget the person set on the session is a stop, not one to route around) | none |
| `contextWindowExceeded` | `context_window` | false | none |
| `serverOverloaded`, `flexUnavailable`, `policyCapacityUnavailable`, `unauthorized` | `other` | true | the error's `resetsAt` when it has one |
| a name a later Codex adds | read by what it says: `spendlimit` or `budget` is `credit`, `usagelimit` `usage_quota`, `ratelimit` `rate_limit`, `contextwindow` `context_window`; anything else is a failure | | |
| any other (`modelNotFound`, `inferenceHookDenied`, `cyberPolicy`, `bioPolicy`, `misalignmentPolicyViolation`, `tooManyDenials`, `internalServerError`, `badRequest`, `threadRollbackFailed`, `sandboxError`, `activeTurnNotSteerable`, `other`, a connection variant with another status) | none: `Failed` ("Failures" below) | | |

### Failures

A failed turn that is no limit ends `Failed` with a `coqui_acp_api::TurnFailure`: the ACP error's `message` is Codex's own ("the turn failed" when it gives none), and the answer's `_meta` holds the whole under `FAILURE_META_KEY`. `name` is the `codexErrorInfo` variant as Codex wrote it, one this crate does not know too; `http_status` is a connection variant's `httpStatusCode`; `details` is `additionalDetails`; `kind` is `policy` for `cyberPolicy`, `bioPolicy` and `misalignmentPolicyViolation`, where Codex's service stopped the work itself, and absent for every other.

The limit's `text` is the error's `message`, which the connection finds among the turn's messages to mark them as the limit's words (`text_ids` or `text_indexes`). `willRetry: true` is no limit. `retry_after` is never set: Codex states none. The reset of a window or spend control comes from the last `account/rateLimits/read` and `updated` of the account; `rateLimitReachedType` counts only when a snapshot named it during the turn.

For every error with a `codexErrorInfo`, limit or not, the answer's `_meta` holds `codex:error_info` (the variant as Codex wrote it), `codex:http_status` and `codex:additional_details` when it has them, and `codex:rate_limit_reached_type` when the turn's snapshot named one. The turn's `model` (the one named for the turn, else the thread's, else Codex's default; `toModel` after a reroute) is in `_meta` under `model` and its token counts are the answer's `usage`; a host takes both for the turn's record, and its `acp:` tags are the other keys (`acp:codex:error_info`, ...). `tests/fixtures/codex-0.166.0/limits.jsonl` holds one case for each variant, built from the schema above (its header cites the sources), and `tests/limits.rs` runs them.

Approvals are `Event::Permission`; their responders answer the server request by its own id:

| Request | Options | Answer |
| --- | --- | --- |
| `item/commandExecution/requestApproval` | `accept`, `accept_for_session`, `accept_with_rule` when Codex proposed a rule, `decline` | `accept`, `acceptForSession`, `{acceptWithExecpolicyAmendment}`, `decline`; nobody answered: `cancel` |
| `item/fileChange/requestApproval` | `accept`, `accept_for_session`, `decline` | the same words |
| `item/permissions/requestApproval` | `accept` (this turn), `accept_for_session`, `decline` | the permissions asked with `scope`, or none |
| `mcpServer/elicitation/request` of an MCP tool | `accept`, `accept_for_session` and `accept_always` as Codex's `persist` allows, `decline` | `{action: "accept", _meta: {persist}}`, `decline`; nobody answered: `cancel` |
| `execCommandApproval`, `applyPatchApproval` | `accept`, `accept_for_session`, `decline` | `approved`, `approved_for_session`, `{denied}`; nobody answered: `abort` |

Any other server request is answered `-32601` at once.

### Export and import (feature `history`, `coqui_acp_codex::history`)

Cargo feature `history` (off by default) depends on `coqui-acp-history` and adds the module, the provider's `import_session` and `export_session` (without it they answer `GUATIAO_ERR_UNSUPPORTED`) and the `history` subcommand of the program.

```rust
pub const HARNESS: &str = "codex";  pub const CONTENT_DROPPED: &str = "content_dropped";  pub const DEFAULT_MAX_BYTES: u64 = 256 << 20;
pub fn codex_home(env: &BTreeMap<OsString, OsString>, clear_env: bool) -> Option<PathBuf>   // CODEX_HOME, else .codex in the home directory
pub fn rollout(home: &Path, id: &str) -> Result<PathBuf, Error>                      // the one sessions/Y/M/D/rollout-*-<id>.jsonl, not through a link
pub fn export(text: &str, id: &str) -> Result<Document, Error>
pub fn import(doc: &Document, cwd: &str, id: &str, options: &ImportOptions) -> Result<Imported, Error>
pub fn export_file(home: &Path, id: &str, max_bytes: u64) -> Result<Document, Error>
pub fn import_file(home: &Path, cwd: &Path, id: &str, doc: &Document, options: &ImportOptions) -> Result<Imported, Error>   // writes its folders 0700 and file 0600 on Unix; refuses a `cwd` that is a symbolic link (Error::Refused naming it)
#[non_exhaustive] pub struct ImportOptions { pub use_summary: bool /* true */, pub version, model_provider, started: Option<String> }   // Default; builders of the same names
#[non_exhaustive] pub struct Imported { pub text: String, pub report: LossReport, pub seeded_from: Option<SeedPoint>, pub closed_calls: u64, pub closed_turn: bool, pub path: String }
```

`history export [--config DIR] ID` (`cli::History`, run by `cli::run_history`) writes the history of a thread to standard output, as it is; `history import [--config DIR] [--no-summary] [--model-provider ID] CWD ID` reads one from standard input, writes the rollout (Codex resumes a thread only under the model provider it names, `openai` unless told: a provider with another id needs the same one here) and prints what it lost on standard error. `--config` is a Codex home, by default `CODEX_HOME` else `.codex`. A rollout of that thread is never replaced.

**Export** reads `response_item`, `compacted` and the turn events of a rollout, in either of its forms (older rollouts, and 0.166's paginated ones). What Codex adds to a thread by itself is not part of the history: the base instructions, developer messages, `additional_tools`, `<environment_context>`, AGENTS.md and permission instructions, `world_state`, `turn_context` settings (only the model and effort go to the header), token counts and the other events. Codex adds its own again on the next turn, so nothing of it is carried or reported. A user message is a prompt unless Codex's own `content_item_kinds` (or, in older rollouts, its tag) says it is context; an assistant message is `agent_message_chunk`; reasoning is `agent_thought_chunk` (summary text, with the summary, id, raw content and encrypted content in `_meta`); `function_call` (`rawInput` the parsed arguments), `custom_tool_call` (`rawInput` `{"input": text}`: `exec`'s script, `apply_patch`'s patch), `local_shell_call` and `web_search_call` are `tool_call`s with the name Codex gave (ACP version 2's `name`), a `kind` from the tool table (else `execute` for shells and `exec`, `edit` for `apply_patch` with its paths as `locations`, `think` for `update_plan`) and their outputs `tool_call_update`s with `rawOutput` exactly as Codex has them (`failed` for `success: false` and a script that says `Script failed`). `task_complete` ends a turn `end_turn`, `turn_aborted` `cancelled`, and an `error` event makes the turn `error`. A `compacted` item is a `history/compaction` whose summary is its message without Codex's fixed lead-in (the whole message in `_meta`). `_meta` (`harness` `codex`): `item`, `arguments`, `itemId`, `namespace`, `summary`, `id`, `content`, `encrypted`, `message`.

**Import** writes the older (legacy) form of a rollout, which every Codex version reads and which shows the turns on `thread/resume`: `session_meta` with the host's UUID as the thread id and the host's directory, `task_started`, the `response_item`s with the matching `user_message`, `agent_message` and `agent_reasoning` events, `task_complete` or `turn_aborted`. The file is `sessions/<year>/<month>/<day>/rollout-<time>-<UUID>.jsonl` from the history's `createdAt` (the time of the import without one); Codex's own instructions, environment and tools are not written, and Codex adds them after the history on its next turn (measured on 0.166.0 against the stand-in model). With `use_summary` the latest compaction summary becomes a `compacted` item holding it in Codex's slot; without, none is written. A tool call is written as Codex's own when the origin is Codex (the arguments text it had, while it says the same), and otherwise through the normalised tool table: `shell`/`shell_command` as a `shell_command` function call, and Write and Edit as an `apply_patch` custom call (a whole file added, or one run of lines replaced); a call the table does not name (Read, Grep, Glob, WebFetch, an MCP tool) is written as a text note of the call and its result and counted `tool_as_note`. Reasoning is written only for a history from Codex, with the encrypted content it had, and otherwise dropped and counted `thinking`. Content blocks are counted `attachment_by_digest` or `content_dropped` as for Claude Code. The hostile-history rules are kept as for Claude Code: calls without outputs get an output saying they did not finish and an open turn ends `turn_aborted`; no permission, approval or execution-policy rule is written; the file's name and place come from the host's UUID, directory and `createdAt` (checked as RFC 3339), never from a name in the history.

An empty history seeds nothing on disk either: Codex gives a thread an id of its own (`thread/start` takes none), so the provider keeps the host's id (`CodexAgent::seeded_sessions`, shared with the agents it starts), the first open of it by `session/resume` or `session/load` starts a thread and keeps which, later opens reach that thread (a thread nothing was said in is not kept by Codex, so it starts over), and every session id the agent reports is the host's. Measured on Codex 0.166.0: a thread started and never prompted cannot be resumed (`no rollout found`); a prompted one resumes under its own id.

The provider behaves as Claude Code's does, an unknown history version being `UNSUPPORTED` too (a local spawner; the grant's `state_dir` is the Codex home for a login kind).

## ACP agent (`CodexAgent`)

```rust
pub fn CodexAgent::new() -> CodexAgent                    // also Default; codex from PATH, PlainSpawn
pub fn defaults(self, defaults: CodexLaunch) -> Self
pub fn spawn(self, spawn: Arc<dyn Spawn>) -> Self
pub fn settings(self, settings: CodexSettings) -> Self
pub fn cli_version(&self) -> Option<String>               // codex --version, once per version of the program file in this process (`harness::version::cached`), within CodexSettings::version_wait
pub fn prewarm(&self)                                     // starts app servers until `settings.warm.ahead` are ready or starting; nothing with ahead 0
pub fn warm_ready(&self) -> usize                         // those waiting for a session: not the starting, not the exited
impl Harness for CodexAgent
pub const DEFAULT: &str = "default";
```

**Warm app servers** (`CodexSettings::warm`, a `WarmPolicy`; off by default). With `ahead` above 0, a session takes a `codex app-server` that has answered `initialize` and listed the models (about 150 to 350 ms of a session's start), and only starts its thread (`thread/start` or `thread/resume`) on it; a replacement is started once the session has what it needs. With none ready a session starts its own as always and warms the next. The pool is one `static` of the process, so every agent of it shares the app servers, and `coqui_acp_harness::drop_all()` stops them all. What the key holds, because Codex fixes it at spawn: the policy's `scope`, the program, its arguments (`--config` overrides, `extra_args`), the environment (set and removed variables, `clear_env`, which carry the account's home) and the client name, title and version `initialize` sends. The working directory is not in it: a thread names its own, so the model, effort, instructions, MCP servers, access, sandbox and directories of a session are applied to its thread and one warm app server serves a session in any directory; the process itself runs in the directory of `defaults`. Any opening takes one (new, resumed or loaded). A warm app server holds no thread; what it said before it was taken (a version notice) is told to the session that takes it. One that has exited, or said more than 1024 events unprompted, is stopped and never handed out. A taken app server keeps the spawner and settings of the agent that started it, so a host that starts programs through more than one spawner gives each its own `scope` (`warm_scope`); a spawner that ends its processes with the connection leaves none to take. `prewarm()` is for a host that wants one before the first session asks; otherwise the second session is the first to find one. A thread opened ahead of the session (`thread/start` is the larger part left, 250 to 340 ms) is not done.

`agentInfo` is `coqui-acp-codex`, titled `Codex <version>`, at this crate's version. It takes images, embedded context, MCP servers over stdio and HTTP, load, more directories and an appended system prompt. A session's parts are added to `defaults`: its `cwd`, `systemPrompt` after the defaults' developer instructions, `mcpServers`, and `additionalDirectories`, each a skill root (the Agent Skills directory inside it) and writable in a `workspace-write` sandbox. An SSE server or a thread id `valid_thread_id` refuses is refused. The session's id is the thread's.

The mode option (`mode`, category `mode`; ids from `coqui_acp_harness::mode`; `coqui_acp_codex::mode` holds the table), measured on Codex 0.166.0 from `app-server generate-json-schema` and a `thread/start` with no turn. Approval policy is `untrusted`, `on-request` or `never`; the sandbox `read-only`, `workspace-write` or `danger-full-access`; the approvals reviewer `user`, `auto_review` or `guardian_subagent`; the collaboration modes (`collaborationMode/list`) `plan` and `default`.

| Mode | `approvalPolicy` | `sandboxPolicy.type` | `approvalsReviewer` | `collaborationMode.mode` |
| --- | --- | --- | --- | --- |
| `manual` | `untrusted` | `workspaceWrite` | `user` | `default` |
| `accept_edits` | `on-request` | `workspaceWrite` | `user` | `default` |
| `auto` | `on-request` | `workspaceWrite` | `auto_review` | `default` |
| `plan` | `on-request` | `readOnly` | `user` | `plan` |
| `bypass` | `never` | `dangerFullAccess` | `user` | `default` |

What a client may choose is capped by the host: the mode the launch's `approval_policy` and `sandbox` amount to (`coqui_acp_codex::mode::configured`; the thread's real state when the launch sets neither) and every stricter one, in the order Plan, Manual, Accept edits, Auto, Bypass. `CodexLaunch::modes` names more; Bypass is offered only with `allow_bypass`, whatever is named. A host whose policy and sandbox amount to no mode offers Plan only.

The current mode at the start is read from `thread/start`'s `approvalPolicy`, `approvalsReviewer` and `sandbox`, exactly: it is a mode only when all three are what the mode sets (Plan never reads back: a thread has no collaboration mode to report, so its `on-request`, `readOnly`, `user` is shown as it is (`custom`) until a client chooses Plan). Any other pair shows as `custom` with its real values (`Custom: untrusted, readOnly`), never as a mode, and cannot be chosen. Choosing the mode shown still applies it from the next turn. Until a client chooses a mode no turn names any of the four settings, and the thread's own configuration holds; once one has, each `turn/start` carries all four (`sandboxPolicy` keeps the thread's `sandbox_workspace_write` roots and network setting), so a switch holds from the next turn, not the one running. `collaborationMode.settings` names the model (the turn's, else the thread's, else Codex's default; with none the turn carries the approval and sandbox only and a warning), the session's effort (else the thread's `reasoningEffort`) and the launch's developer instructions, each only when there is one: Codex's schema says a collaboration mode takes precedence over the thread's model, effort and developer instructions, and that `null` instructions mean the mode's built-in ones, so nothing is sent as `null`. A session with developer instructions has them replace Plan's built-in ones in a Plan turn. A `workspace-write` sandbox falls back to `readOnly` in a directory the Codex home does not trust, as `thread/start` answers show.

Config options: `model` (category `model`): `default` and the models Codex lists; `effort` (category `thought_level`): `default` and the current model's efforts. Setting one not offered is refused; a choice applies from the next turn.

## Provider (`CodexProvider`, id `codex`)

```rust
#[derive(Provider)] pub struct CodexProvider;                        // an `acp_harness` provider; Debug
pub fn CodexProvider::new(settings: ProviderSettings) -> CodexProvider    // also From<ProviderSettings>
pub fn CodexProvider::warm_ready(&self, environment: &Environment) -> usize  // app servers waiting for a connection started with that environment and nothing else
// AcpHarness::prewarm(cwd, environment, spawner): CodexAgent::prewarm for the launch such a connection makes (cwd is no part of an app server), started through spawner; nothing while `warm_ahead` keeps none
pub struct ProviderSettings {                                        // ToValue, FromValue, Schema, Default; every field defaults
    pub executable: String,              // "codex": a path, or a name looked up where the spawner runs it
    pub model: Option<String>, pub effort: Option<String>,
    pub approval_policy: Option<String>, pub sandbox: Option<String>,
    #[flatten] pub connection: ConnectionSettings,   // coqui_acp_harness: `access` (None), `allow_client_access` (false: a session's `_meta` access is ignored unless true), `allow_bypass` (false), `modes` (None; ids `manual`, `accept_edits`, `auto`, `plan`, `bypass`: widen what approval_policy and sandbox amount to and every stricter mode; Bypass still needs allow_bypass), `max_acp_version` (2), `max_sessions` (8), `max_requests` (32), `max_message_bytes` (64 MiB) and the optional limits listed under `coqui_acp_harness` "Settings"; every key is written flat, beside this struct's own
    pub client_mcp_servers: bool,        // true
    pub command_timeout_ms: u64,         // 60000: the longest `codex login` may take to save a key or token for an account
    pub import_version: Option<String>,  // None: the version a seeded rollout names as its writer; the newest in TESTED_VERSIONS when absent
    pub import_model_provider: Option<String>,   // None: the model provider a seeded rollout names; `openai` when absent
    pub config: BTreeMap<String, String>,   // empty: Codex's own configuration, `codex -c key=value`: a dotted key to a value written as JSON (`true`, `30`, `["a"]`) or, when it is not JSON, as the text itself; each is a `--config key=value` of the app server. This crate sets no `shell_environment_policy`, so Codex's own default decides which of the host's variables reach the commands the model runs (`config/read` of 0.164.0 reports every key of it unset); `shell_environment_policy.inherit`, `.set`, `.exclude` and `.include_only` change that. A key Codex does not read is refused when the session starts
    #[flatten] pub session: SessionSettings,   // how each session reads the app server's output, waits for it and ends it
}
pub mod accounts { pub fn catalog() -> AccountCatalog;  pub fn offer() -> AccountOffer;  pub fn apply(grant: &AccountGrant, launch: &mut CodexLaunch, files: &Files) -> Result<Applied, ProviderError>;
    pub fn apply_with(grant, launch, files, options: &ApplyOptions) -> Result<Applied, ProviderError>;  pub struct ApplyOptions { pub timeout: Duration /* 60 s */, pub leading: Vec<OsString> /* before `login`, for a wrapper program */ }  /* #[non_exhaustive]; ApplyOptions::new().timeout(..).leading(..) */
    pub struct Applied;  /* .dir() -> &str, .keeps_files() -> bool, .hold(self, &Arc<Accounts>, &Files) -> Result<Option<Hold>, ProviderError> */  pub const CHATGPT, API_KEY, ACCESS_TOKEN: &str;
    pub const CHATGPT_METHOD, DEVICE_METHOD, API_KEY_METHOD, ACCESS_TOKEN_METHOD: &str;  pub const AUTH_FILE, FILE_KEY: &str; }
pub fn CodexSession::refresh_account(launch: &CodexLaunch, spawn: &dyn Spawn, settings: CodexSettings) -> Result<Value, Error>   // starts app-server, initializes, asks account/read with refreshToken: true, ends it: no thread, no turn
```

Register it with `Registry::register_local`, or build it into a library with `guatiao::providers!` (`examples/codex_provider.rs`, built by `cargo test`). Each connection serves a `CodexAgent` over the channel with `coqui_acp_harness::provider::Serving`; it starts `codex app-server` through the host's spawner. `examples/fake_codex.rs` is a stand-in for the app server that behaves as the contract agent does (it needs `CODEX_HOME` or the suite's home, keeps threads and the five-hour window there, answers `login` as recorded and `account/read`, rotating the refresh token when asked to refresh, and logs its arguments and environment names (never values) to `COQUI_ACP_FAKE_CODEX_LOG` and to `fake-codex.log` of the home; `fake-refresh` in the home holding `refuse-blank` or `refuse-delete` scripts a refused refresh, `fake-login` holding `refuse` a refused login); the suite runs against it as `check harness --library <codex_provider> --provider codex --settings '{"executable": "<fake_codex>"}' --program-agent --no-imports --holds none`; `--program-agent` runs the checker in a home of its own, which the stand-in uses when `CODEX_HOME` is not set.

- `describe`: title `Codex`, ACP versions 1 and 2, what `CodexAgent` takes and `session/resume`, `resumes_wider`, usage `reported` and `inferred` with spend, readable with no turn, and the cache hint: `cache_lifetime` says `ignored` and `cache_choices` is empty (Off included), and `accounts` links `codex_accounts` and shares `executable`, since Codex's app server has no setting for how long its prompt cache lives (`app-server generate-json-schema` of 0.166.0 names none).
- `refusal`, `start`: holds no requirement; each is `GUATIAO_ERR_UNSUPPORTED` with its name, `mcp_only` included: no Codex setting that turns off its shell, web search and sub-agents is measured here. `read_only` is not the read-only sandbox alone: an approval policy that asks lets Codex escalate, Bypass is still offered unless `allow_bypass` is off, Plan mode applies `on-request` again, and the MCP servers of the person's own configuration start outside the sandbox. What would make it enforceable: Bypass off and never offered, the harness declining file-change and escalation approvals itself instead of asking the person, and the configuration's MCP servers disabled with an override measured on the Codex in use (`-c mcp_servers={}` is the candidate; unmeasured).
- `accounts`: `harness-login` and the kinds measured on Codex 0.166.0, with every credential variable, and no login method: the harness signs no one in and every kind says `renews` false (the account provider below does both). All three keep their credential in `auth.json` of Codex's home (`state_dir`), and the provider writes `config.toml` there (`cli_auth_credentials_store = "file"`) when it is absent. `codex-chatgpt` (credential `auth_file`, the file's text; rotating; setting `chatgpt_base_url`), `codex-api-key` (`api_key`; `openai_base_url`), `codex-access-token` (`access_token`; `chatgpt_base_url`; **taken not to rotate**, since its success path was not run and Codex checks the token offline with no refresh credential: a catalog fact to revisit once measured). A key or token is saved by `codex login --with-api-key|--with-access-token` in the home with the secret on standard input, never in an argument; a key already in `auth.json` is not saved again. The login methods are the account provider's (`accounts::offer()`).
- Standards: `codex-chatgpt`, `codex-access-token` and `harness-login` provide `codex`; `codex-api-key` provides `openai-api`. It accepts `codex` (`auth_file` as `codex-chatgpt`: `auth.json` in `CODEX_HOME`, the grant's `state_dir`; `access_token` as `codex-access-token`, both with `base_url` as `chatgpt_base_url`) and `openai-api` (`api_key` as `codex-api-key`, saved by `codex login --with-api-key`; `base_url` as the `openai_base_url` configuration key). An account made elsewhere that provides one of them is applied as that kind; any other is `BAD_VALUE` naming `codex, openai-api`.
- **`accounts::apply(grant, launch, files)`** (`apply_with` with an `ApplyOptions`) is what `start` and the account provider's `models` apply a grant with. It removes every credential variable from `launch.env` and sets `launch.remove_env` to them, sets `CODEX_HOME` to the grant's `state_dir`, adds the endpoint the account names to `launch.config_overrides`, writes `config.toml` (`cli_auth_credentials_store = "file"`) in the home when none is there, and saves a key or token by running `launch.executable login --with-api-key|--with-access-token` through `files`' spawner, the secret on standard input only (a key `auth.json` already holds is not saved again; `BAD_VALUE` `login refused: ...` when Codex refuses it, `INTERNAL` when it cannot run or overruns `timeout`). A ChatGPT login the grant carries is placed and watched by `Applied::hold(&Arc<Accounts>, &Files)`, not by `apply`; `hold` is `None` for a key or token. A `codex-chatgpt` grant that carries **no** `auth_file` and has a `state_dir` is applied **in place**: Codex runs on that home as it is, nothing is written (not even `config.toml`), no program is run, `hold` is `None`; `start` still refuses such a grant. `UNSUPPORTED` for a spawner with no files when something is to be written. The endpoint variables (`OPENAI_BASE_URL`, the `CODEX_*_URL_OVERRIDE` levers) are cleared with the rest: a host that keeps a person's own puts them back (they are in `credential_variables` and not in `secret_variables`). `Applied`'s `Debug` shows no credential.
- Applying a grant (`start`, and the account provider's `models`): every credential variable is removed from what Codex starts with, and from the request's environment, `CODEX_HOME` is the `state_dir`, endpoint settings go as `--config` overrides, and the file of `codex-chatgpt` is written through the spawner under the rules in `coqui_acp_harness::account`; **nothing watches it and the keeper handed to a call is destroyed unused**: a login Codex renews while it runs is told by the account provider's `watch`, which a host holds for as long as a connection runs. `BAD_VALUE` and `UNSUPPORTED` as for Claude Code. **What is removed** is `accounts::VARIABLES`, also `credential_variables` (its `secret_variables` are `CODEX_API_KEY`, `OPENAI_API_KEY` and `CODEX_ACCESS_TOKEN`, not the endpoints, issuers or state directory): the credentials, `CODEX_REFRESH_TOKEN_URL_OVERRIDE`, `CODEX_APP_SERVER_LOGIN_ISSUER`, `CODEX_REVOKE_TOKEN_URL_OVERRIDE` and `CODEX_SQLITE_HOME` (measured in the binary's strings) and `OPENAI_BASE_URL` (not measured), from the request's environment and the inherited one; the endpoint reaches Codex only as a `--config` override from the grant. A token is saved with `codex login --with-access-token` once for a home while its `auth.json` is there (not on every `models` call).
- The harness has no `models` or `usage` method: both are the account provider's.
- The harness has no `login` or `renew` and takes no keeper: the account provider below signs in, renews and watches.
- `import_session`, `export_session`: with the `history` feature the rollout's, as above; without it `GUATIAO_ERR_UNSUPPORTED` with a reason (after checking the account). `session_record`, `non_defaults`: the kind's defaults.

## Account provider (`CodexAccounts`, id `codex_accounts`)

```rust
#[derive(Provider)] pub struct CodexAccounts;                         // an `account_provider` provider; Debug
pub fn CodexAccounts::new(settings: AccountSettings) -> CodexAccounts    // also From<AccountSettings>
pub struct AccountSettings {                                          // ToValue, FromValue, Schema, Default; every field defaults
    pub executable: String,              // "codex": what signs in and renews
    pub renew_poll_ms: u64,              // 30000: how often a watch looks at the login's file; 0 looks only when it begins and ends
    pub command_timeout_ms: u64,         // 60000: the longest `codex login` may take
    pub usage_endpoint: Option<String>,  // None: the account's own chatgpt_base_url, then ChatGPT's (also the model API for a key with no openai_base_url)
    pub usage_timeout_ms: u64,           // 10000: the longest a plan-limits read may take in all
    pub login_file_limit: u64,           // 1048576: the most of `auth.json` read for the local account's usage; a larger file is left to Codex
    pub signed_in_timeout_ms: u64,       // 5000: the longest the keyring may take to say whether Codex's login is there; unknown past it
    #[flatten] pub session: SessionSettings,   // the same section: the sessions that list models, read allowances and refresh a login
}
```

The same library file (`examples/codex_provider.rs`) offers it beside `CodexProvider`; `coqui_acp_api::contract::AccountContract` holds it to the kind (`tests/account_provider.rs`, with `.program(true)` so the suite starts `fake_codex` for real). It runs no agent and keeps no state but what it learned of each account's files and the last usage it told.

- `describe`, `offers`: title `Codex accounts`; `accounts::offer()`: the two kinds `codex-chatgpt` and `codex-access-token` (not `harness-login`) with `renews` true for `codex-chatgpt`, the three sign-in methods (`chatgpt`, `chatgpt-device`, `access-token`), `usage` for both kinds and for the automatic `local` account (`local` true). Only the program's own logins: an OpenAI API key (`codex-api-key`, the API vendor's account, method `api-key`) is in no kind, method or usage list and every call refuses it `BAD_VALUE`; the harness still applies it (`accounts::catalog()`, `accounts::apply`) and `account_usage::read_limits` still reads its rate limits for the consumer that holds such an account. Every call but `describe` and `offers` refuses `BAD_VALUE` an id that is not one and a kind it does not list, **including a kind of another provider that provides the same standard**.
- `login`: `chatgpt` (`codex login`, steps `open_url` and `paste_code`, remote: the callback returns to this machine, or the person pastes the address their browser ended on) and `chatgpt-device` (`--device-auth`, `open_url` with a `user_code`, remote) run the command in the login's home, relay the page (and the code) with `open_url`, and wait for the command to end (for `chatgpt` the person is also asked, on a thread of its own, for the address the browser ended on: it must be `http://127.0.0.1:<the port the sign-in page's `redirect_uri` names>/auth/callback` (`localhost` too) with that page's `state` and a `code`, and is then requested on this machine's loopback for the waiting `codex login`, which is how a browser on another machine finishes it; any other address is refused with a reason that repeats none of it and asked again, three times; the address and code are in no log, error or answer; with a spawner that is not local, or a front that cannot ask, nothing is asked and only a browser on this machine finishes it), then read `auth.json` and check it with `codex login status`; `access-token` (`ask`) asks for the secret and saves it on standard input (`BAD_VALUE` `login refused: ...` with the command's last line when it refuses). Cancelling or `timeout_ms` ends the command's tree and answers `GONE` within a moment.
- `session_copy` (measured on Codex 0.166.0, Linux arm64, against a stand-in; Windows and macOS not run): for `codex-chatgpt`, `auth.json` with `auth_mode`, `last_refresh` and `tokens` (`id_token`, `access_token`, `account_id`, `refresh_token` empty), `OPENAI_API_KEY` null and nothing else, `expires_at` from the access token; `codex-access-token` is `UNSUPPORTED`. A running app server reads a rewritten file only after the service refuses its token, then retries in the same turn (`takes_renewed` `reads_file`). Past the token's end a turn fails `unauthorized`, "Your access token could not be refreshed. Please log out and sign in again.", and the same server goes on once a new file is there. Two minutes before the end (not at one hour) Codex sends the empty token to its token address to renew, nothing can rotate, the turn completes, and `account/read` answers no account. A `last_refresh` 40 days old renews nothing. The app server's `chatgptAuthTokens` login (the client gives and renews the tokens) is not used: its own schema marks it "FOR OPENAI INTERNAL USE ONLY".
- `renew`: for `codex-chatgpt`, the app server is asked `account/read` with `refreshToken: true` and the file is read: changed is `credentials` (and `expires_at` from the `exp` of its access token), unchanged `not_renewed_because`, missing or blank (or no account in the answer) `GONE`. The home is **looked at, never filled from the grant**, so a host that wants the grant's copy there lets a harness start on the account first. Other kinds: `UNSUPPORTED`.
- `watch`: for `codex-chatgpt`, looks at `auth.json` every `renew_poll_ms` through the spawner and tells the keeper `renewed` (whole credentials, `from_revision` the grant's, `expires_at`) or `lost` (a file missing or blank, or one whose `tokens.account_id` differs from the grant's), once each, with a sequence every live watch of the account in the instance hears. It reports what it finds when it begins and never writes a file. Other kinds: `UNSUPPORTED`.
- `usage`: `account_usage::read_limits`, as `AccountUsage` (a login's windows); `revision` grows when what is read changes. The automatic `local` account is read from the login Codex keeps for itself: `auth.json` of the query's `CODEX_HOME` (else the process's, else `.codex` below the user's home) is read, never written, and its ChatGPT access token reads the same document `read_limits` does, with no process started; a login holding only an API key has no allowances and reports nothing. Only a login that file cannot answer for is read by Codex: no file, a file that is not JSON or holds no sign-in (Codex's keyring mode keeps it elsewhere), one larger than `login_file_limit`, or an access token that expired or was refused. `codex app-server` is then started (`AccountSettings::executable`, the query's `environment` added) through the spawner and asked `account/rateLimits/read` with no thread and no turn, which also renews the login and stores the renewal; a login with no allowances reports nothing. The token is never renewed here: ChatGPT replaces a refresh token each time it is used, so a renewal not written into the file would end the sign-in.
- `models`: starts the app server through the spawner on the account, with the grant applied as `start` applies it (`accounts::apply_as`, a token saved once for a home) and its login's file placed and held for the call (`Applied::hold_keeping`), lists `model/list` and ends it (no thread, no turn); for the `local` account nothing is applied. Unknown, with the reason, when it could not be asked, when it answered no list, and when its list is empty or has no entry with an id, hidden models not counted (`ModelListing::read`, `Failed`); `signed_out` when nobody is signed in.
- `signed_in`: whether Codex has a login, with nothing started, no network and no secret in the answer (`coqui_acp_codex::signed_in::check`): signed in when `CODEX_API_KEY` or `OPENAI_API_KEY` is set and not empty (named in `variable`), else by where `cli_auth_credentials_store` of `config.toml` (the top level only; the query's `CODEX_HOME`, else `.codex` below the home) puts the login: `file` (the default) is `auth.json` holding something, `keyring` is the keyring entry (service `Codex Auth`, user `cli|` and the first sixteen digits of the SHA-256 of the home's canonical path) asked for presence, `auto` is the file, then the keyring. A missing or empty file is signed out in `file` mode; an entry not found in the keyring modes is `unknown`, since the name was read from Codex's source and not run against a keyring-kept login. A setting given by `-c` is not seen.

## Plan limits of an account (`coqui_acp_codex::account_usage`)

```rust
pub fn read_limits(grant: &AccountGrant, options: &ReadOptions) -> Result<UsageReport, ProviderError>
pub struct ReadOptions { pub endpoint: Option<String>, pub timeout: Duration /* 10 s */, pub now: Option<i64> }   // #[non_exhaustive]; ReadOptions::new().endpoint(..).timeout(..).now(..); `endpoint` also moves the read of an API key whose account names no `openai_base_url`
pub const DEFAULT_ENDPOINT: &str = "https://chatgpt.com/backend-api";
```

The account's side, with no harness, session or program (`codex app-server` is not started): `GET <chatgpt_base_url>/wham/usage` (`/api/codex/usage` when the address has no `/backend-api`; a trailing `/codex` dropped) with the access token as a bearer token and `ChatGPT-Account-Id` (the file's `tokens.account_id`, else the token's claim), the request `account/rateLimits/read` makes (measured on Codex 0.166.0 against a loopback stand-in). The address is the account's own `chatgpt_base_url` setting, where Codex sends the token too. The buckets are the harness reader's own: `codex:five_hour`, `codex:weekly` and `<metered_feature>:five_hour|weekly` for an additional limit, labelled by its `limit_name`; a disallowed plan holds every bucket exhausted. `codex-chatgpt` and `codex-access-token` read (an expired token is `GONE`, never refreshed here; 401 and 403 are `GONE`; anything else that fails `INTERNAL`); `codex-api-key`, `harness-login` and a document with no limit answer `UsageReport::unsupported` with the reason. No message holds the token or the answer. `CodexProvider::usage` (app-server) is unchanged. The `local` account's read uses it through the same function, with the file's text as the credential.

## Environment (`coqui_acp_codex::environment`)

`ENVIRONMENT_WAYS` is `[Native, TakeOver, Tools]` (the take-over is below). `CodexLaunch::environment: Option<CodexEnvironment>` (`CodexEnvironment::new(id, url, bearer, cwd)`; `Debug` never shows the bearer) makes a session send `initialize` with `capabilities: {"experimentalApi": true}`, then `environment/add` (`environmentId`, `execServerUrl`, `authBearerToken`), and start a **new** thread with `thread/start.environments: [{environmentId, cwd}]` (`thread/resume` takes no `environments`, measured with `generate-json-schema --experimental` on 0.166.0, only its answer reports `thread.environments`: so a thread opened again, as `Resume` or `Load` or from a history import, is **refused when the session starts** (`Error::Refused`, naming `resume_unconfirmed_environment`) unless the resume answer already names the environment first (`CodexEnvironment::check_resumed`). With `CodexSettings::resume_unconfirmed_environment` on (the provider setting of the same name, `SessionSettings::resume_unconfirmed_environment: Option<bool>`, default off) it is given the environment on **every `turn/start`** (`environments`, which Codex keeps for the thread's later turns: its schema says "for this turn and subsequent turns"). Otherwise the first `prompt` reads the thread back with `thread/read` and accepts it only when its first environment is the launch's (`CodexEnvironment::check_turn`). A Codex that did not take the field is answered by interrupting that turn at once and `Error::Refused` with the reason (the thread runs in Codex's local environment) from that `prompt` and every later one: no second turn is started. A Codex before 0.166.0 (`check_version`, from `initialize`'s `userAgent`) is refused by `start` as before, since its `turn/start` has no field either. Until the read-back, the first turn is held back: it is sent with `approvalPolicy: "untrusted"` and `approvalsReviewer: "user"` (`turn/start` takes both, and both stay for later turns), so Codex asks before any command or file change that is not one of its own known-safe reads, and the session keeps every permission request of that turn until `thread/read` answers. Confirmed, they go to the host as Codex asked; refused, each is answered as a refusal and nothing reaches the host. The next turn names the thread's own policy and reviewer again (from the resume answer; a chosen mode names its own every turn). What this cannot hold: the commands Codex itself runs without asking under `untrusted` (known-safe reads such as `ls` or `cat`), which in that window of a few milliseconds would run on the machine Codex is on; they change nothing. Codex 0.166.0 and later; `FIRST_VERSION`. The schema was measured with `codex app-server generate-json-schema --experimental`; the exec-server's own protocol is read from Codex's source, and is experimental and unversioned.

`ExecServer::start(Arc<coqui_acp_env::Env>, Arc<dyn CallPolicy>) -> io::Result<ExecServer>` serves an environment: a WebSocket server on a loopback port (`url()`, `ws://127.0.0.1:PORT`) that upgrades only a connection holding `Authorization: Bearer` (`bearer()`, 128 random bits; nothing is answered to one that does not), and speaks Codex's JSON-RPC dialect (no `jsonrpc` member): `initialize`, `environment/info`, `process/start|read|write|signal|terminate` with `process/output|exited|closed` notifications (`stream` is `pty` for a terminal and `stdout` otherwise; the environment's spawner merges standard error into it), and `fs/readFile|writeFile|createDirectory|getMetadata|readDirectory|canonicalize|remove|copy|open|readBlock|writeBlock|close`. Paths are `file:` URIs; a native path is refused. Not served, answered `-32601`: `fs/walk`, `fs/watchMissing`, `capabilityRoots/discoverV1`, `http/request`, a recursive `fs/copy`, a signal for a program with no terminal. Every call is put to the policy first (`Run`, `Read`, `Write`, `List`); a connection that closes ends every process it started. `connections()` counts the upgraded; dropping the server ends it. `ExecServer::environment(id, cwd)` is the `CodexEnvironment` for it.

## Take-over (`coqui_acp_codex::take_over`, `coqui_acp_codex::trust`)

A session whose tools are served from an environment that is not the one Codex runs in has its own tools turned by a `PreToolUse` hook given to the app server by flag. Codex's `exec_command` reaches the hook as the tool `Bash` and `apply_patch` as `apply_patch`, each with its text at `tool_input.command`; the tools of an MCP server are `mcp__SERVER__TOOL`; `write_stdin` and every other tool are refused, and a tool with no hook payload (`view_image`, planning and sub-agent tools) is never seen by the hook.

```rust
pub struct CodexHooks;   // coqui_acp_env::hook::HookVendor
CodexHooks::hook() -> ToolHook                       // Bash: shell (PowerShell on Windows, else Bash); apply_patch: files (refused with the environment's MCP tool); `mcp__` passes; payload /tool_name /tool_input /permission_mode (default, acceptEdits, plan, dontAsk, bypassPermissions); no `ask` answer; min_version 0.166.0; started_by_answer
CodexHooks::delivery(&HooksRequest) -> Option<HooksDelivery>   // `_meta.codex.hooks.PreToolUse` (one group, one command with `command` and `commandWindows`) and `_meta.codex.env.COQUI_ACP_HOOK_DIR` = the session's folder
pub const CHANNEL_VARIABLE: &str;  META_KEY: &str /*"codex"*/;  FIRST_VERSION: &str
pub fn read_meta(&Map<String, Value>) -> Result<Option<(Value /*groups*/, String /*folder*/)>, String>   // exactly one PreToolUse group of one command and exactly the variable; anything else is refused
pub fn trust::set_trusted_hash(config: &Path, key: &str, hash: &str) -> Result<bool, String>   // the one line, atomically; true when the file changed
pub fn trust::edited(text: &str, key: &str, hash: &str) -> Result<Option<String>, String>        // the same on text
pub fn trust::codex_home(env: &BTreeMap<OsString, OsString>, clear_env: bool) -> Option<PathBuf>
```

The hook answers a rewrite with `permissionDecision: "allow"` and `updatedInput` (Codex takes a changed input only with a decision; the `allow` does not grant: `untrusted` still asks, shows the rewritten command, and `on-request` and `never` run it). It has no `ask` answer. Codex lets a call go on when its hook fails to start, times out, or exits with any status but 2, or exits 2 with nothing on standard error, so the command is `FORWARDER || { echo "..." >&2; exit 2; }` (`commandWindows`: a `try`/`catch` and `[Console]::Error.WriteLine`, then `exit 2`) and its timeout is five seconds past the forwarder's budget. The command names the session by the variable, never by a path, so it is the same for every session of one host program and Codex's hash of it is too.

`CodexAgent::client_plugins(true)` (the provider setting `allow_client_plugins`, default false) lets a client's session request carry `_meta.codex`: the hook goes to the app server as `--config=hooks.PreToolUse=...`, the variable is set in its environment, and the session start (before any thread) asks `hooks/list`, writes `[hooks.state.'KEY'] trusted_hash = "HASH"` for the one hook given by flag, with Codex's own key and `currentHash`, into `config.toml` of the `CODEX_HOME` in effect (the launch's, else this process's, else `~/.codex`), asks again, and refuses the session when Codex does not list exactly that hook as trusted: its prompts would run on this computer. The edit keeps every other byte of the file (comments, order, line endings), adds the table or replaces only the hash's value, writes a temporary file beside it and renames it, writes through a link, and refuses (the file untouched) a form it cannot be sure of: an unterminated value, `hooks` or `hooks.state` as a value, the key as dotted keys, an inline table or an array of tables. A launch whose own `config_overrides` set `hooks` is refused. An app server started for a hook is never taken from, or put in, the warm pool.

## Errors

`Error` (`#[non_exhaustive]`): `Spawn(io::Error)`, `Refused(String)`, `Timeout { what, limit }`, `Harness(String)` in Codex's words or saying how it ended. Into `HarnessError`: `Refused` stays refused, the rest is `Failed`.

## Arguments

`cli::Args` (a `clap::Args` type) and `cli::run(&Args) -> Result<u8, String>` serve `CodexAgent` on standard input and output. The crate runs no program of its own: `examples/serve_codex.rs` is a command line over them, and a host runs `run`. Flags: `--executable` (`COQUI_ACP_CODEX_EXECUTABLE`, default `codex`), `--model`, `--effort`, `--approval-policy`, `--sandbox`, `--allow-bypass`, `--max-acp-version` (1 or 2, default 2), `--max-sessions` (8), `--working-root` (repeated; a session's `cwd` and more directories must lie in one), `--no-client-mcp-servers`, `--allow-network-paths`. Notices and exits go to standard error. Exit status 0 when the client closes, 1 when reading it failed, 2 for a wrong invocation.

## Environment variables

`COQUI_ACP_CODEX_EXECUTABLE`, as `--executable`. Codex reads its own (`CODEX_HOME`, `OPENAI_API_KEY` and others) from the environment the agent runs in, or `CodexLaunch::env`.

## Gotchas

- `turn/interrupt` needs the turn's id, which `turn/start`'s answer and `turn/started` give.
- `availableDecisions` is what a command's approval offers; `decline` is always offered, since 0.164.0 and 0.166.0 take it where they list only `cancel`, mark the command `declined` and go on with the turn (each one's recording `turn`). A version after those is untested.
- A tool call is named as ACP's clients expect, `web_search` and `mcp__<server>__<tool>`; the server and tool are in the name.
- An `error` with `willRetry` is no limit: Codex may yet succeed. The turn's end decides, with the window an earlier report said was used up.
- `describe` says `usage.needs_turn` false: with no session open, a poll starts an app server for the read (`CodexAgent` as a `Harness`), so how often is the host's cost; with one open it asks that session's. A login with no allowances answers the read with an error, and nothing is reported. Measured on Codex 0.166.0 with no turn: one `codex` limit with a five-hour and a weekly window, `credits` and reset credits (`rateLimitResetCredits`, unmapped); `tests/fixtures/codex-0.166.0/rate_limits_read.stdout` is that answer with its account id and credit ids replaced. Every recorded `updated` line has null windows: it changes nothing.
- Another thread's usage comes as `Usage` with `elsewhere`, as spent and no part of this conversation's context; nothing else of it does.
- `--config` keys are not TOML: Codex splits the argument at its first `=` and the key at each `.`, and a quote is part of a name. A key holding `=` cannot be written and is refused. A JSON `null` value is the empty string, which is not unset.
- A login file needs `tokens.refresh_token` to be read, or Codex answers every turn `401`. Empty, a second client cannot rotate the person's login, and the access token goes on working until it expires.
- With `additionalDirectories` from a client, `workspace-write` writes where the client says, `/` included, with no approval. A host that does not trust its client gives `--working-root`; `--no-client-mcp-servers` keeps a client from starting programs.
- Whether Codex sends another thread's messages on this connection is not recorded. A notification of another thread is dropped, and a question of another thread says so in its title. When that thread is a child that a `collabAgentToolCall` or `subAgentActivity` item of this session named (at most `max_tools` of them are kept), the question is that child's (`PermissionRequest::child`); a thread no item named, a child of a child among them, stays the session's own question.
- A question Codex settles itself (`serverRequest/resolved`) stays open at the client until the turn ends; a late answer is harmless.
- An MCP tool call asks through `mcpServer/elicitation/request` with `_meta.codex_approval_kind` `mcp_tool_call`, not a tool approval.
- Codex merges a thread's `config.mcp_servers` with the person's own configuration; a server of the same name in it wins.
- A fresh `CODEX_HOME` makes Codex set the machine up again; give it the login, or use the person's own.
- Everything the app server writes is the model's or Codex's: untrusted.
