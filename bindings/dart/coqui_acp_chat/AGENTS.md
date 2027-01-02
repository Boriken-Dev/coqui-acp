# coqui_acp_chat: API header

Pure Dart, `import 'package:coqui_acp_chat/coqui_acp_chat.dart';`. Depends on `coqui_acp` (path `../coqui_acp`; its protocol types
are this package's input) and `caney_core` at `3fa7c484` for patch reading. Dart 3.10 or later. No Flutter, no `dart:io`, no `dart:html`: it runs on the VM and in browsers, and a test checks the
import graph. Not published; alpha.

## The shape

`ChatStore` holds `ChatSession`s. A session is one conversation: its state is read through getters (lists and maps are unmodifiable
views) and changed only by its methods; it tells `addListener` listeners after each change and `events` (a stream) for what
happens once. A `ChatConnection` carries the agent's updates in and the session's requests out; the session never opens, verifies
or retries anything. Everything an agent sends is bounded by `ChatLimits` and read as untrusted: wrong types are ignored, text is
cut between characters, names lose control and bidi characters. Words for a person to read (usage figures, mode labels) belong
to the UI, not here.

## Connection

- `abstract class ChatConnection`: `updates: Stream<AcpSessionUpdate>`, `events: Stream<AcpEvent>`, `isClosed`, `protocolVersion`,
  `prompt(sessionId, text, {attachments}) -> Future<String?>` (v2: the inserted message's id; v1: completes when the turn ends),
  `cancel`, `setMode`, `setConfigOption -> Future<Map>`, `close`. Optional: `reportsUsage` (false), `usageNotices`, `fetchUsage`.
- `AcpChatConnection(AcpClient)`, or `AcpChatConnection.routed(requests, (decider, elicitor) => AcpClient(...))`, which wires the
  client's decider and elicitor to `requests` (a `ChatRequests`, which `ChatStore` is) under this connection.
- Requests are routed by the connection they came on **and** the session id (two agents can both say `s1`):
  `ChatStore.askPermission(request, from)`; none: `AcpDeny` (question: `AcpElicitCancel`).
- A v1 turn ends by the connection's `AcpCompleted`/`AcpCancelled`/`AcpFailed` for **this session's id** while it is working
  (`coqui_acp` names the session in them), or else by the answer to its prompt. An end for a session that is not working is
  ignored. `AcpOutputLost` carries no session and is noted in every session on the connection.

## ChatStore (extends `ChatNotifier`)

`ChatStore({limits, recorder, hostNoticesKey, clock})`. `add({title, agent, peerId, sessionId, cwd}) -> ChatSession` (inserted first,
selected), `sessions`, `selected`, `selectedId`, `select(id)` (clears `unread`), `waiting`, `attention: Stream<Attention>`
(`({session, kind})`; a stopped turn is not news; a finished turn in a session not selected sets `unread` **before** any listener is
told), `forget(session)` (detach, keep the connection), `close(session)` (answer what waits cancelled, end the connection when no
other session uses it), `dispose()`.

## ChatSession (extends `ChatNotifier`)

During `reopen`, a host replaying from a cursor can put back the prior user messages with `addMessage` and their original
timestamps. This retains their message ids and any pending prompt, which its first echo resolves even across a disconnect.

`ChatSession({required id, title, agent, peerId, sessionId, cwd, limits, recorder, hostNoticesKey, clock, agentNames = true})`.
Host-owned plain fields: `agent`, `peerId`, `sessionId`, `cwd`, `unread`; hooks `onChange`, `onAttention`, `onModeKept(mode, bypass)`.

- **State** (getters): `messages` (`ChatMessage`: `role`, `text`, `at`, `messageId`, `tool`, `compaction`, `sentBy`, `turn`),
  `toolEntries`, `compactions`, `terminals`, `plan`, `commands`, `options`, `usage`, `usageReport`, `spend`, `reportsUsage`,
  `status` (`disconnected`/`connected`/`working`), `title`, `agentNames`, `turns` (`ChatTurn`: `startedAt`, `endedAt`, `outcome`,
  `duration(now)`), `currentTurn`, `queue`, `queueHeld`, `pendingPermissions`, `pendingQuestions`, `settledPermissions`,
  `settledQuestions`, `pendingChoices`, `bypass`, `mode`, `underlyingMode`, `inBypass`, `chosenMode`, `targetMode`, `refusedModes`,
  `opening`, `isReplaying`, `clients`, `connection`.
- **Children**: `children` (`ChatChild`: `id`, `order`, `parentToolCallId`, `title`, `task`, `state` (`ChildState`: `starting`, `working`, `completed`, `failed`, `cancelled`; null until reported), `result`, `model`, `usage` (`ChildUsage`: `totalTokens`, `toolUses`, `durationMs`), `updates`, `reportsProgress`), `child(id)`. An update whose `_meta[childMetaKey]` (`dev.boriken.coqui.acp/child`) has an `id` is the child's: a `tool_call_update` of the parent's own call id is a report and changes the child (never the parent's tool line); any other joins `child.updates` and never the conversation's messages. A child with no updates shows its task and result only (`reportsProgress` false). Bounds: `ChatLimits.children`, `childUpdates`.
- **Input**: `apply(AcpSessionUpdate)` (a connection's updates arrive by themselves), `applyOpened(AcpOpenedSession)`,
  `attach(connection)` / `detach()`, `rename(name)`.
- **Turns**: a turn starts at a v1 prompt or a v2 `running` state and ends on idle, an end event, the answer to a v1 prompt, or the
  loss of the connection (failed). `ChatMessage.turn` is the turn running when an entry was added, and a prompt belongs to the turn
  it starts. `TurnEvent(turn)` goes out on `events` for every end, cancelled included; what a reopen replays ends none.
- **Prompts**: `send(text, {attachments, from}) -> Future<void>` completes when the agent has been handed the message (v2: its
  acknowledgement; v1: the prompt is under way and was not refused at once). The message is in the conversation before the agent can
  answer, takes its id from the acknowledgement or its echo, and a prompt that is refused leaves nothing behind (a v1 prompt the agent fails before it said anything too; one it echoed in v2 stays). Queued while a turn
  runs, another message is being handed over, or the conversation is being opened (sent after the kept mode is back; held if it did not open); throws `StateError` past `queued`. `steer(text) -> QueuedMessage?` goes first, even past `queued`; it returns
  the message, whose `handedOver` completes when the agent has it. With a turn running, `canSteerTurn` says which of two things it does. True (the agent takes words during a turn): the message is written to the turn, which goes on.
  It is in `steering` until the agent says it has it, and the transcript shows it where the agent took it; one the agent did not take goes to the front of `queue`, and a connection that ends before the agent said puts it there too, held.
  False: the turn is cancelled and the message sent after it, and a steer that cannot be asked of the agent (it throws) or cannot be sent after the turn
  ended (`handedOver` fails with the reason, also when the turn ended any other way than cancelled) leaves the queue, for the host to give back to the person.
  A `ChatConnection` of a host's own says it can steer through `canSteer`, `steer` and `steered`; the defaults say it cannot.
  `send` and `steer` take `origin`, kept on the `QueuedMessage` for the host (never read here).
  `steerQueued`, `sendQueued([m])`, `editQueued`, `removeQueued([m])`, `cancel({from})`.
  `beforeQueued` (`Future<void> Function()?`) is awaited before a queued message is handed over, by the queue's own going on or by `sendQueued`, while no other message is taken directly; when it throws the message stays first and the queue is held with the reason.
- **The queue**: `mergeQueued(m)` joins a message to the one above it (texts with a blank line, one attachment per name; returns the one they became, null for the first; throws
  `StateError` over `ChatLimits.attachments` or across two clients, changing nothing), `mergeAllQueued() -> int`, `moveQueued(m, by)`, `unqueue(m) -> bool` (out of the queue, its `text` and
  `attachments` still readable, for the host to put back in the draft), `sendMerged()` (a held queue as one prompt). `queueDelivery` (`QueueDelivery.each`, the default, or `merge`):
  with `merge` the first send after a turn that ended as it should joins what waits, as many as one prompt holds, and the rest follow in the next turns.
- **Requests**: a request whose `meta[childMetaKey]` names a child the conversation has heard of is that child's: `PermissionQuestion.child` is its `ChatChild`, and the call it asks about is not added to the conversation's own messages. `PermissionQuestion` (`title`, `kind`, `detail` what it would run or touch, `reason` why the agent says it needs it, `changes`
  what an edit would do as a `List<ToolChange>`, empty for none (`describeToolChanges`), `changesLeftOut` how many more the
  request has than `ChatLimits.toolBlocks` keeps, `options` in the agent's order, `forPerson`, `toolCallId`,
  `outcome`), `AgentQuestion`. `answerPermission(allow:, by:)`, `choosePermission(option, by:)`, `cancelPermission`,
  `settle(question, decision, by:)`, `answerQuestion`, `settleQuestion`: each returns whether **it** settled the request (the first
  answer wins; `outcome` is `Settled`: `how` answered/cancelled/withdrawn, `by`, `at`, `answer`, `why`). A request whose connection
  ended or was replaced, or whose conversation was let go, is **withdrawn** (`why`: `Withdrawal.connection`): its tool line is
  `stopped` and the agent is told it was cancelled (so it never waits). Bypass is checked before the waiting limit.
- **Taking a request back**: `withdraw(question, Withdrawal why) -> bool` and `withdrawQuestion(question, why) -> bool` take a
  waiting permission request or form away with no client's answer, for a host that heard of it: `why` is `connection`, `agent`,
  `elsewhere` or `timedOut`. What waits for the answer gets `AcpCancel` / `AcpElicitCancel`, so an agent still on the connection
  is told cancelled. False, changing nothing, for one already settled. Only `connection` marks the tool line `stopped`. The
  session does it itself, with `agent`, when the request's `withdrawn` completes (the agent's `$/cancel_request`); one still
  waiting on `permissionPolicy` then never shows.
- **`_meta` of the answers**: `permissionMeta` (`PermissionMeta`: `(request, decision, AnsweredBy by) -> Map<String, Object?>?`, none by
  default) is asked just before each answer the session gives a permission request, and what it returns goes out as the response's `_meta`
  and is in `Settled.answer`. `by` is `person` (a client's answer), `policy`, `bypass` or `nobody` (cancelled by Stop or close, withdrawn, or past
  the waiting limit). A key the decision has in its own `meta` keeps its value. A callback that throws, or whose map JSON cannot hold, loses its
  `_meta` and never the answer. Not asked for what the client answers without the session: a request the agent took back, one whose policy
  threw, one with no usable options; nor for a request about no session here, or for forms.
- **Modes and options**: `choose(option, value) -> Future<bool refused>` (held while a turn runs or the conversation opens),
  `holdChoice`, `setBypass(on)`, `chooseMode(ModeEntry)`, `cycleMode()`, `leaveBypass()`, `canChangeMode`. Mode changes run one at a
  time in the order asked; presses go on from `targetMode`; a mode the agent refused is in `refusedModes` and cycling skips it; nothing
  changes while `opening`: `chooseMode`, `cycleMode` and `setBypass` do nothing then, so the kept mode holds (`leaveBypass` still leaves the chat's own Bypass, which only makes requests asked, and the ledger hears of it once it is open). `modeEntries(option)`, `nextMode`, `modeOrder`, `isBypassMode`, `bypassAnswer`, `ownBypass`.
- **Reopening**: `reopen(open, {keptMode, keptBypass}) -> Future<AcpOpenedSession>`: when the agent sends the conversation it
  replaces what is held (nothing twice); when it only resumes, what is held stays; history is not news; open tool lines become
  `stopped`, unless what was sent leaves a turn running. A mode update from the replay can name the current mode before the agent lists its options.
  The kept mode and Bypass are put back before anything is sent. A second `reopen` while one is under way throws
  `StateError`. A turn running when it starts ends as cancelled (a `TurnEvent`) and holds the queue; a queue the person held stays
  held, and so does one behind a kept mode the agent did not take (it is then in `refusedModes`, and `chosenMode` follows the agent)
  or that could not be put back; only otherwise are messages written while it opened sent.
- **Clients**: `attachClient(id, {name})`, `detachClient(id)`; `from:`/`by:` must name an attached client (or `bypassClient`).
- **A host's own part** (all optional, plain fields): `permissionPolicy` (`PermissionPolicy`: `prepare(request)` awaited in request order, `review(request, {forPerson}) -> PermissionReview(forPerson, label, ownCall, hostData)` (`forPerson`: the request is already the person's by what it asks; a known child's call is never shown as the conversation's own, whatever `ownCall` says), `answer(request, review) -> PermissionAnswer(decision, note)?` asked after Bypass; with one, requests are decided one after another and Stop, close or a lost connection answers those still waiting cancelled; `PermissionQuestion.hostData` carries what `review` attached), `bypassOnceOnly`, `agentModeIsChosen` (true: a mode the agent moved to by itself is the chosen mode; false: shown only), `modeLabel(Choice)` (words a mode in notes and cycling), and hooks `onPermissionSettled(question)`, `onPrompt(text, attachments)` (after held choices went, before the agent has the prompt), `onChoice(role, value)` (the agent took a choice a person made), `onOptions()`, `onTitle(title)`, `onAgentMode(before, now)`. Content a host puts in: `note(text)`, `addMessage(role, text, {at})`, `retitle(name)` (the agent may still name it), `holdFirst(text, {attachments})` / `releaseFirst()` / `heldFirst` (a draft's first message shown as the person's own before the agent has started; `send` replaces it, keeping its time), `presetBypass(on)` (silent), settable `agentNames`, `dropChoices({where})`, `removeMessages(where)`. A choice made with no connection is held (`PendingChoice.byPerson`, `toJson`/`fromJson`) for the agent that comes.

## Experimental: `package:coqui_acp_chat/experimental.dart`

Not exported by the main library, because the wire a session hub would carry them on is not specified and the `_meta` keys are
provisional: `ChatSessionHub` on `ChatSession` adds `replay() -> List<AcpSessionUpdate>` (messages with `sentBy` and times, tool
calls, terminals, compactions, turns with their times and outcomes, plan, commands, options and the v1 mode, usage, title and
whether the person named it), `applyReplay(updates)` (applies them as history, not news), and `settleElsewhere(question, by:,
optionId:)` (`by` must be attached). Requests still waiting are not carried: read `pendingPermissions`. `chatClientMetaKey`, `chatAtMetaKey` (an update's time) and `chatNamesMetaKey`.

## Accounts: `package:coqui_acp_chat/accounts.dart`

Adding an account and signing in again, as models and state. The screens are `coqui_acp_chat_ui`'s `accounts.dart`.

- **Models**, each with a `fromJson` of `coqui_acp_api`'s wire shape (null without an `id`; a key of the wrong type is as absent):
  `AccountProviderInfo(id, title, description, unavailable)`; `AccountKindInfo` (`settings`, `endpoints` of `AccountEndpoint(key, purpose,
  fallback)`, `rotates`, `historyPortable`, `stateDir`, `renews`, `notices`, `provides`, `key`, `modelEndpoint`);
  `LoginMethodInfo` (`id`, `title`, `description`, `produces` a kind id, `inputs` a schema, `inputFields`, `steps`: `openUrl`,
  `userCode`, `ask`, `pasteCode`; `remote`: it works when the person is not at the machine the sign-in runs on, false when the
  host says nothing; `unavailable`); `AccountCatalog(provider, kinds, logins)` with `kind(id)`, `login(id)`, `preferred(away:)`
  (never one that is `unavailable`). `unavailable` is why a provider or a method cannot be used now, for a person to read; null
  (absent or empty on the wire) when it can.
- **`SignIn`** (extends `ChatNotifier`): `SignIn({required provider, required name, method, again = false, key, onCancel})`
  (`key`: the application's own opaque mark of the account, where a provider and a name do not tell one from another). Read whole
  at any time: `said` (at most `maxSaid` 200 lines), `page` (`SignInPage(url, userCode, expiresAt)`;
  `SignInPage.fromJson(openUrl, now:)` counts `expires_ms` from `now`), `asking` (a `SignInAsk<R>`), `phase` (`SignInPhase`:
  `running`, `done`, `failed`, `cancelled`), `running`, `account`, `problem`, `linked`.
  - The application: `say(line)`, `showPage(page)`, `ask<R>(ask) -> Future<R?>` (null: no answer will come, so send none: cancelled,
    ended, link lost, or another form took its place), `done([account])`, `fail(why)`, `lost()` (the link dropped: the form
    waiting is withdrawn), `restore(said:, page:)` (the whole state of the far side, as after the link is back: these replace what
    was held and a form that was waiting is withdrawn, its `ask` completing with null; ask one still waiting again, after it).
  - A screen: `answer(ask, reply) -> bool`, `cancel()` (tells `onCancel` once). An answer is handed on and never kept.
  - Nothing changes once it has ended.
- **`SignInFormAsk(title, schema)`**: a form whose values travel as they are (`Map<String, Object?>`), so no secret is asked by it.
- **`UnsealedSignInAsk({required title, required schema, required destination})`** (a `SignInAsk<UnsealedSignInReply>`): a form
  with secrets this application does not seal, for a far side that takes them over the person's own proven connection and seals
  them itself. `destination` says where the values go and is always shown. A field marked `writeOnly`, `x-sensitive` or
  `format: password` is a secret. `UnsealedSignInReply({plain, secret})`: `plain` (`Map<String, Object?>`) and `secret`
  (`Map<String, String>`, as typed). `SignIn` hands the reply on and keeps none of it; the application keeps `secret` out of its
  logs and errors. An application chooses this one; `SignInFormAsk` still takes no secret.
  An application's own kinds of form extend `SignInAsk<R>`.
- **`SignInHost`** (the application implements): `providers()`, `catalog(provider)`, `begin({required provider, required name,
  method, inputs, again, key}) -> SignIn` (answers at once; `inputs` hold no secret; `key` is the mark of the account signed in
  to again, for the `SignIn`), `underWay() -> Future<List<SignIn>>`,
  `keepsSignIns` (false: leaving a sign-in's screen ends it).

## Content types and parsers

`ToolCall` (`id`, `title`, `kind`, `status: ToolStatus` pending/running/done/failed/cancelled/stopped, `blocks`, `locations`,
`isOpen`, `changedPaths`, `stop()`) with `ToolBlock`: `ToolText`, `ToolChange` (`ToolDiff(path, oldText?, newText)`, `ToolPatch(text, paths)`),
`ToolTerminal(terminalId)`. `TerminalView` (`command`, `output` from its end, `exitCode`, `isRunning`); `PlanEntry`/`PlanStatus`;
`Compaction`; `AgentCommandInfo`; `ConfigOption`/`Choice` (`value`, `label`, `selectable`, and `description`: what the agent says the value is, read from ACP's `description` of an option value or a mode, cut like any text shown)/`OptionRole`/`roleOf`/`optionIn`/`modeOptionIn`/`PendingChoice`;
`SessionUsage`; `UsageReport.parse(json, [limits])` (the `dev.boriken.coqui.acp/usage` extension: buckets, spend, `fractionPermille`,
`resetsIn`; strings sanitised, lists cut at `usageBuckets`), `UsageSupport.parse`; `reasonOf(error)`, `titleFrom(text, [limits])`,
`toolRuns(entries)` (consecutive tool calls grouped, for a transcript that folds them), `BoundedText` (appendable bounded text), `shortText(value, limits)` and `shortLine(value)` (one clean short line of what an agent called something, or null). Identifiers an agent chooses (tool, terminal, compaction, option and choice ids) are used as they came or not at all: empty, longer than `shortText` or holding a control character, they are dropped.

For comparison and patch parsing, import `package:caney_core/diff.dart` directly, and pass `limits: toolDiffLimits` to `compareTexts`
and `readDiff`: every line of a text `toolText` kept at its default is compared and read, where Caney's own limit stops at 5,000
lines. `describeToolChanges(toolCall, rawInput, limits)`
returns `({List<ToolChange> changes, int leftOut})`: every `ToolDiff` and `ToolPatch` in the call, in its order, else a `ToolDiff`
from the input's old and new strings. A file the call only names, with no patch and no texts, is a `ToolPatch` with empty `text`
and that path (the tool's own `blocks` do not hold it). At most `toolBlocks` are kept and `leftOut` counts the rest. Match the
subtype before reading its fields. Caney reads patch file names using the hunk counts.

## Recording

`UpdateRecorder({write})` records each update's kind and shape (never its text) and `unshown`, the kinds that reached no rendering;
`renderingOf(update, limits) -> Rendering`. A host's test fails when `unshown` is not empty.

## ChatLimits (every field: any value from 0 up)

`entries` 5000, `messageText` 2 MiB, `pendingPermissions` 64, `pendingQuestions` 16, `settledRequests` 32, `queued` 20, `attachments` 8 (per joined queued message), `clients` 16,
`turns` 1000, `toolText` 256 KiB, `terminalOutput` 256 KiB (kept from its end), `planEntries` 200, `commands` 500, `configOptions` 32,
`choices` 200, `toolBlocks` 64, `locations` 64, `shortText` 512, `terminals` 256 (one still running is never dropped), `describedInput`
4000, `hostNotices` 4, `listShapes` 8, `shapeDepth` 8, `titleLength` 60, `usageBuckets` 64, `children` 256, `childUpdates` 1000, `handOverSeconds` 60 (0: no bound; a v2 agent that does not acknowledge a prompt in time fails `send`, and the queue behind it is held). A request past `pendingPermissions` or
`pendingQuestions` is answered cancelled and a notice says so; the names of what went with messages are remembered up to `entries`.

## Gotchas

- `status` is `working` from a v2 `state_update` running, or at once for a v1 prompt.
- `hostNoticesKey` (default none) names the `_meta` key of the host's notices in the answer to `session/new`; they show as the
  agent's word, never the chat's.
- Attachments are `AcpAttachment`s already built; reading files, size checks and what an agent takes are the host's.
- Tests: `dart test -p vm`; `dart test -p chrome` (and `-c dart2wasm`) for the browser; the files tagged `@TestOn('vm')` read files
  (`embedded_test.dart` holds the text the other tests carry to the files it came from; `import_graph_test.dart`).
