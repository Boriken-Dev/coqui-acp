# coqui_acp_chat_ui: API header

Flutter, `import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';`. Depends on `coqui_acp` and `coqui_acp_chat` (paths `../coqui_acp`,
`../coqui_acp_chat`: their types are what the widgets draw), `caney` (git `3fa7c484`, for Markdown, diffs and selection) and `material_ui` (^1.11.1). An app that names
caney too names the same commit, or pub finds no versions. Builds for the web (JavaScript and WebAssembly) and desktop; nothing here reads a file, opens a socket or
touches `dart:io`. Not published; alpha.

Draws with `package:material_ui/material_ui.dart`, never `package:flutter/material.dart`: an app uses that library's `MaterialApp`, `ThemeData`, `ColorScheme` and `ThemeExtension`, or `ChatLook` is not found in its theme. Needs what caney needs: Flutter `main` (Dart `>=3.15.0-173.0.dev`, Flutter `>=3.52.0-1.0.pre-438`), built against the commit in caney's `tool/flutter.lock`.

The widgets take **data and callbacks**, never a session class: an app that keeps its own session state, and one that uses
`ChatSession` from `coqui_acp_chat`, draw the same widgets. Everything the app owns (sources, worktrees, profiles, remembered rules,
modes, a browser panel) enters through a slot, never a fork.

## ChatLook

`ChatLook extends ThemeExtension<ChatLook>`, read as `context.chatLook` (the theme's, else made from its `ColorScheme`).

- Tokens: `bg`, `surface`, `raised`, `text`, `muted`, `accent`, `border`, `success`, `warning`, `danger`.
- Roles that follow the tokens unless a preset gives them: `user` (raised), `agent` (surface), `notice` (surface), `composer` (raised),
  `code`, `added` (success over bg), `removed` (danger over bg).
- Sizes: `messageWidth` 780, `gap` 22, `padding` 12, `radius` 12, `bodySize` 16, `codeFont` `'monospace'`.
- Switches: `agentInBubble` (false), `userToTheRight` (true), `monospace`, `userPrefix` (such as `'> '`).
- `density: ChatDensity` (`normal`, `thinking`, `verbose`; `.label`, `ChatDensity.named`): what a transcript folds, below.
- `centred` (false: the column of `messageWidth` sits at the left; true: in the middle of a wider space) and `bubbleBorder` (a line round a bubble; none by default).
- `codeSpans: CodeSpans?` (null), `typedef CodeSpans = TextSpan Function(String line, String? path, TextStyle style)`: colours the clickable rows of `ChangesPane`.
  Its row numbers and signs stay plain. Tool and permission diffs use Caney's syntax colours by file extension.
- `ChatLook.fromScheme(scheme, {density, messageWidth, ...})`, `copyWith`, `lerp`, `==` by value (a look made anew at each build that is the same has nothing drawn again; `codeSpans` is compared as an
  object, so keep one function). An app's look is a preset: build one, put it in `ThemeData(extensions: [...])`.

## ChatTranscript

`ChatTranscript({entries, terminals, plan, working, renderers, density, controller, narrow, turns, agentName, clock})`: the conversation as a list, one
selection over all of it, the end followed as entries arrive until the
person scrolls away, a "Jump to latest" button. Its state (`ChatTranscriptState`, by a `GlobalKey`) has `jumpToLatest()` and `following`.

- **Selection** is caney's `SelectableTextArea` and `CopiedList` (caney's `lib/src/shell/TEXT.md`, its limits too). A drag, Ctrl+A
  (⌘A) and the menu reach the whole range, built or not. Where a copy goes beyond one entry, each message has who said it on the line
  before ("You", or `agentName`, else "Agent"; a turn's folded work is the agent's) and a blank line sets entries apart. The first and
  the last entry of a drag are copied as drawn; one between them, and every one after Select all, from its data: a message as
  `plainMarkdown` gives it, a thought and a summary with their words, a tool call, folded or closed too, with its title, places, output
  and the lines of its changes, the plan with its steps. What a host's `ChatRenderers` draws that the entry's data does not say is
  copied only where drawn. The working row is never copied.
- **Inside a selection of the app's** (a `SelectionArea`, a part of caney's shell) the transcript is part of that one. Under
  `SelectionContainer.disabled` nothing in it can be selected: for a selection of its own, keep the app's areas beside it, not around it.

- `entries` are `ChatEntryData` (`role`, `text`, `at`, `tool`, `compaction`): `ChatEntry` for plain ones (optionally `key:` and `version:`), `ModelEntry(ChatMessage)` for
  `coqui_acp_chat`'s, or implement the interface, and `VersionedEntry` (`key`, `version`) to say which entry it is and which state it is in. `terminals` is what commands printed, by terminal id. `plan` is drawn last as a
  checklist (`Plan: n of m`, a step done, the one running, those to come).
- **What a build draws again.** A build of the transcript folds again only the turns from the first entry that changed (a turn is a
  message of the person and what follows it; one entry at a time at verbose) and builds again only the items that changed. An entry
  is what it was when it is a `VersionedEntry` (`key`, `version`, both given: `ChatEntry(key:, version:)`, or a host's own class
  that implements it) whose key and version are `==` to the last build's, whatever object it is; otherwise when it is the same
  object (a `ModelEntry` over the same `ChatMessage` is the same) and reads the same as at the last build: its role, text, time,
  turn id, and a tool call's title, kind, status, content and locations or a compaction's status, summary and error, which are
  built up in place and so are read each time. **Whatever changes how an entry looks changes its `version`**: an entry class of
  a host whose `ChatRenderers.entry` renderer reads more than the fields above, and is changed in place or made again at each
  build, is a `VersionedEntry` whose version covers all it reads, or a change to it is not drawn. A key names one entry; two that
  share one are told apart by their places and versions, and an entry that moved is compared with what is at its new place. Entries
  made again at each build with neither draw as they did before, and the fold does its work on all of them. What is kept is what
  the last build had: the stamps and items of the turns shown and a widget for each item built, and nothing grows with the number
  of builds.
- `TranscriptFold({trackDropped})`: the fold behind it, `fold(entries, {density, working, showThinking, turns})` as `foldTranscript`
  does but handing out the same items for the turns that did not change, with `visited`, `keptTurns`, `foldedTurns`, `heldTurns`,
  `heldEntries` and, with `trackDropped`, `takeDropped()`. `ChatTranscriptState.fold` is the transcript's own and `keptViews` the
  count of widgets it keeps.
- `density` (null: the look's): **verbose** shows every entry as it is; **thinking** folds each run of finished tool calls into one
  line ("Edited calc.js, ran a command +1 −1") that opens into their cards, and keeps thoughts; **normal** also hides thoughts and
  folds a finished turn, from its first piece of work (a thought alone counts) to its last, into "Worked for 1m 29s · Edited calc.js,
  ran a command", which opens into what the agent did; what it said after its last piece of work stays. A tool call that failed,
  waits or runs is never folded, and a finished turn holding one does not fold. While the last turn runs (`working`), its work so far
  is a "Working · …" block, thoughts kept, up to the first call that is not done with; that call and what follows are drawn as they
  are, and the block keeps its open or closed state when the turn ends.
- `turns: List<TurnSpan>` (`TurnSpan({id, startedAt, endedAt})`, `TurnSpan.of(ChatTurn)`): the duration of "Worked for" is the turn's
  start to its end, matched by the turn id of a `ModelEntry`'s message (or `ChatEntry(turn:)`); without one it is the entries' own
  span, from the person's message to the last piece of work. The running turn's start is what the working row counts from.
- `working` also adds a last row (`WorkingRow`, `ActivityMark`): a pulsing dot (still under `MediaQuery.disableAnimationsOf`), a
  headline from the newest entry (`workingHeadline(entries, agent:)`: "Starting Claude…", "Thinking…", "Running cargo test…",
  "Editing calc.js…", "Responding…") and the time since the turn began, ticked by a one-second timer inside that row only. `agentName`
  names who is starting; `clock` (default `DateTime.now`) is the time it counts to.
- `foldTranscript(entries, {density, working, turns}) -> List<TranscriptItem>` (`EntryItem`, `BurstItem`, `WorkItem(items, duration,
  {turn, running})`) is the folding alone; `summarizeBurst(tools) -> ({text, added, removed})` and `spanLabel(duration)` are its words.

## Renderers

`ChatRenderers({entry, tool, block, burst, work, plan, wide})`, given to `ChatTranscript(renderers:)` and read below it through
`ChatScope`. Every field defaults to the package's own drawing; `a.merge(b)` puts `b` first and over.

`ChatScope({renderers, terminals, child})` tells what is below it when `renderers` or `terminals` is **another object** (`identical`),
and not otherwise, so a transcript draws again only what changed. A host that makes new `ChatRenderers` at each build has every item drawn
again at each build, as it always did. To gain, a host keeps the same `renderers` between builds (a field, not an expression in
`build`), and then they read nothing but the entry they are given, or what else they read tells them itself (they listen to it). The same for
`terminals`: the same map between builds is the same terminals, so a host that changes the map in place (a terminal joins, one is
removed) or whose `TerminalView`s print more gives a new map (`Map.of(terminals)`) when it did. `ChatSession.terminals` is a new view each time it is read,
so a host that passes it as it is has everything drawn again.

- `entry: List<Widget? Function(BuildContext, ChatEntryData)>`: tried in order for each entry; null passes. This is where a host's own
  content goes (a chart, a page, a delegation card, an A2UI surface).
- `tool: Map<String, Widget Function(BuildContext, ToolCall)>`: a card for a tool `kind`.
- `block: List<Widget? Function(BuildContext, ToolCall, ToolBlock)>`: one piece of a tool call's content.
- `wide: bool Function(ChatEntryData)`: the entries that take the whole width instead of the column (a table, a chart).
- `burst`, `work`: the line a burst of finished tool calls, or a finished turn's work (not the running turn's), folds into (`summary`, and the `cards` or `items`
  that open under it); `plan`: the plan.

## Cards and the queue

- `PermissionCard({agent, title, options, onChoose, reason, detail, changes, changesLeftOut, bypassPassed, forPerson, more, onCancel, notes, extraAnswers,
  answerHints, host, rememberedBy})`: a "Needs your input" chip, the question made from `title` ("Allow Claude to edit calc.js?"; a title
  that does not open with a verb is "Allow Claude to use Bash?") with `reason` under it, what it would do inline at the card's width:
  every `ToolChange` of `changes`, one under the other, each with its path (one with no patch and no texts is its path alone), else
  `detail`. A comparison here has no line counting what was added and removed (a tool call's card does). With several, or with `changesLeftOut` over 0, a line says how many (`permission-changes`). An oversized comparison says
  so and shows the proposed text. In both layouts the changes scroll and the answers stay in reach. The card scrolls past a height, says what an "always" answer does, then shows Deny beside a split
  primary: the agent's `allow_always` where it offers one, else its `allow_once`, with every other answer in the menu (once first, the
  refusals for good last). Answers go by the agent's own names. `notes` are lines under the question and `extraAnswers` buttons before the
  answers (an app's own "Always allow here"). `answerHints` maps an option kind (`reject_once`, `allow_once`) to the key the app binds for it
  ("Ctrl+Shift+R"), shown on a card 560 px or wider; the card binds nothing. `host` names the app in the card's sentences. Everything the
  agent wrote is cleaned of control and direction characters. Keys for tests: `permission-card`, `needs-input`, `permission-detail`,
  `permission-deny`, `permission-primary`, `permission-more`, `answer-<kind>`.
- **`PermissionCard(layout: PermissionLayout.onceFirst, ...)`**: an option; `PermissionLayout.split` (the default) draws as above, byte for byte, and ignores the fields of this paragraph. Give `request`, what names the request (`==`): two requests alike in a row are otherwise told apart by how many wait, and the answers of the second could stay off. The filled answer is worded `allowOnce` where the agent offers one, its own name being the tooltip; with several each has its name.
  `onceFirst` fills the agent's first `allow_once` beside Deny (`denyLabel`, "Deny and stop"); with no allow once, none is filled and the agent's `allow_always` answers stand as outlined
  buttons by their own names. "More choices" (`permission-more`, announced expanded or collapsed, not drawn with nothing under it) opens `permission-choices` between what is asked and the
  answers: a row (`choice-<optionId>`, at least 56 high) for each other answer of the agent (lasting ones, kinds the card does not know under the agent's own label) and for each of the host's
  `lasting: List<LastingAnswer>` (`LastingAnswer({label, reach, onPressed})`, data and not widgets; `onPressed` returns whether it answered, so a dialog the person closed leaves the card as it was;
  key `choice-lasting-<i>`), each with a line of how far it reaches, which a screen reader hears with the row (the agent's: `PermissionWords.agentKeeps`, "Canoa cannot see or undo what Claude keeps.").
  Arrows move between the rows and the button, Escape closes the rows and nothing else (the host never sees that Escape; a closed card leaves Escape to the host) and puts the focus on the button.
  `extraAnswers` stays, beside the answers; `rememberedBy` and the "always" sentence give way to each row's reach.
  A press switches every answer off at once and the pressed one shows progress (still under reduced motion) with "Sending your answer…" until the host takes the card away or notifies
  `refused` (a `Listenable`: "Claude did not take the answer. Try again."); two quick presses send one answer; a different request (another title or option ids) starts clean.
  **Focus**: the card never takes focus, not when it appears, not when it changes, not when an answer is refused (then focus goes to More choices, or to the card itself, and only when the person was inside the card); focus never lands on a lasting answer by itself.
  Changed lines wrap below their code column. Caney supplies the line numbers, signs and screen-reader labels. A command or a tool's arguments wrap in lines of their own.
  What is asked, with More choices when open, scrolls inside the card (`permission-asked`) past `askedShare` (0.6) of `availableHeight` (else the card's own bound, else the window's), and the answers stay in view
  (at 200% text under 800 px they stack at the card's width, allow once first). The filled button is the look's `accent` with black or white text, whichever reads at 4.5 to 1 or more.
  Buttons are 40 high, 44 under 730 px of window. Several requests (`more`) say "1 of 3" (`PermissionWords.position`).
  **`PermissionWords`** gives every word of this layout (English by default): `needsInput`, `question(agent, title)`, `unnamedAgent`, the labels `allowOnce`, `allowAlways`, `deny`, `neverAllow`, `answer`,
  `moreChoices`, `agentKeeps(agent, host)`, `onceReach`, `sending`, `refused(agent)`, `position(place, total)`, `noAnswer(host)`, `cancelRequest`, `bypassForPerson`, `bypassAllowOnly`, `proposedText`, `emptyProposedText`, `changeCount(shown, leftOut)`. The last three word the changes in both layouts.
  `ShellWords.diffAdded` and `diffRemoved` replace `PermissionWords.added` and `removed`.
  The other cards and the classic layout keep their English.
- `QuestionCard({request: AcpElicitation, agent, onAnswer, more, host})`: a form from the question's schema; a new `request` object
  starts a new form.
- `QueuePanel({lines: List<QueuedLine>, onEdit, onRemove, onClear, held, working, merged, onSendNext, onMergeSend, onMergeAll, onSteer, onMerge, onToComposer, onMove, dialog})`: messages waiting for the turn
  to end, editable and removable; `dialog` shows the edit with the app's own dialog function. A callback given adds its entry: the row's menu (`queue-more-<i>`) has Steer now, Merge with
  above, Move to composer, Move up and Move down; the header Merge all (`queue-merge-all`) and, held with several, Merge & send (`queue-merge-send`) beside Send next. `merged` words the header for a queue
  that goes as one message.
- `BypassBanner({onLeave})`, `UsageFooter({text})`, `PlanPanel({entries})` (the plan folded to a line, for an app that keeps it above
  the composer).

## Secret prompts

The two cards of the secret-prompt extension (`docs/secrets.md` of coqui-acp, `package:coqui_acp/secret.dart`): a form for values some of which
the model must never see, and a display of values the person chose to look at. The app supplies the identity; the cards do the sealing.

- `SecretCardEnvironment({prover, verifier, expected, host, now})`, of `package:coqui_acp/secret.dart`: `prover` is this frontend's `AcpSecretProver` (its key stays wherever the app
  keeps it: the library takes functions), `verifier` an `AcpSecretVerifier` whose `own` is that identity and that knows the host, `expected` the
  host's `AcpIdentityId` (a request from any other identity is refused though the verifier knows it), `host` what the app calls itself, `now` a
  clock in Unix seconds for tests.
- `SecretRequestCard({request: AcpSecretRequestParams, environment, onReply, agent, more, words})` (`words: SecretWords`,
  English by default): checks the receiver's key binding and the digest of
  what is asked before it draws anything (a request that fails shows no fields and offers only Cancel); then one row per question in Settings'
  grammar (title, words, control): text, number, choice, choices, switch, each tagged "Sealed: only the host can read it" or "The agent sees this" (plain answers go to the agent, whatever the title says). A secret field (the schema's `writeOnly` or `x-sensitive`, never its
  `format` or name) is masked as typed, has no copy or cut (its menu holds Paste alone, for a code shown elsewhere), no suggestions and no autofill. Send sealed seals each secret value to
  the host's per-request key, binds the whole answer, replaces the form with a final state (the fields and their undo history gone) and calls `onReply(AcpSecretAccepted)` once; Decline and Cancel call it with
  `AcpSecretDeclined` and `AcpSecretCancelled`. **`onReply` is the card's only output**: the app sends that to the host, and nothing else carries a
  value. A new `request` object starts a new form; typed text is wiped when the card leaves.
- `SecretShowCard({open: AcpSecretShowOpen, environment, deliver: ValueListenable<AcpSecretShowDeliver?>, onReady, onDone, agent, more, copy, words})` (`words: SecretWords`, English by default): asks
  first (Show, Decline, Cancel; nothing is opened before the person says so). Show makes the per-request key bound to this identity and calls
  `onReady(AcpSecretShowOpened.ready(...))`; when the host's second step reaches `deliver` the card refuses it unless its session and request id are
  this card's, opens it (the sender must be `expected`) and draws each value masked, with Show/Hide and Copy per secret field. Copy writes the clipboard
  only when pressed (`copy` replaces the system's for a test). `onDone(true)` on Done, `onDone(false)` on Cancel or a refusal; leaving the card
  overwrites the opened values and the private key.
- `SecretRequestEntry` and `SecretShowEntry` are `ChatEntryData` (role notice; `text` is the message, never a value), and
  `secretRenderers(environment)` is the `ChatRenderers` that draws them as the cards, merged like any other: `mine.merge(secretRenderers(env))`.

## Accounts: `package:coqui_acp_chat_ui/accounts.dart`

Adding an account and signing in to one again. It exports `package:coqui_acp_chat/accounts.dart` (the models, `SignIn` and
`SignInHost`: that package's `AGENTS.md`), so an application imports this alone, implements `SignInHost` and calls
`showAccountDialog`.

```dart
final account = await showAccountDialog(context, host: myHost);                       // add
await showAccountDialog(context, host: myHost,                                        // sign in again
    again: AccountAgain(provider: 'p', name: 'work', kind: 'subscription'), method: 'device');
await showAccountDialog(context, host: myHost, signIn: running);                      // show one under way
```

- `showAccountDialog(context, {required SignInHost host, AccountOptions options, bool away = false, String? provider,
  AccountAgain? again, String? method, SignIn? signIn}) -> Future<String?>`: the account's name once a sign-in shown in it
  succeeded and was closed, else null. caney's dialog: a sheet in a narrow window.
  - Adding: the provider (a choice with several), a name (suggested, free), a method, then what the method's `inputs` ask, then
    the sign-in. The first usable method is chosen (away: the first that shows a code to confirm), and a single method has no
    radio button. Inputs that may all be left out stand under "More", with no step of their own. Sign-ins under way are listed first, each with Show.
  - `away` (the person is not at the machine the sign-in runs on; the app knows): a method without `remote` is shown, disabled,
    with why.
  - `unavailable` (a provider's or a method's reason): shown greyed with the reason, which a screen reader hears, cannot be
    chosen and never is by default, though `provider` or `method` names it. With no provider usable, each is listed with why.
  - `again` (`AccountAgain({provider, name, kind, key})`): only methods producing `kind`, the first chosen; with `method` usable and asking nothing first it begins at once;
    one under way for that account is shown instead: the one whose `SignIn.key` is `again.key`, or, where either has no key,
    whose provider and name are these. `begin` is given the `key`.
  - Leaving: Cancel on a running sign-in cancels it; "Finish later" only when `keepsSignIns`. Escape, Back and a press outside
    do nothing while one runs that is not kept, and ask "Discard?" over something written. A dialog that leaves the tree while a
    sign-in runs that is not kept cancels it.
  - A field that may also be `null` (`["string","null"]`, `anyOf` with a `null` arm) is shown as its one type. A field
    with a description is not also labelled with its `format`. Nothing is said to be missing before the person typed or
    pressed Send, and help texts are shown whole.
  - A secret field has Paste and show/hide buttons (`paste-<field>`, `reveal-<field>`); in a browser one that is no
    password is told to it as a one-time code, so saved passwords are not offered.
  - `inputs` hold no secret: a method whose schema marks a field `writeOnly`, `x-sensitive` or `format: password` is refused.
- `AccountDialog` (the same arguments): its content, for a dialog of the app's own through caney's `showShellDialog`.
- `SignInPanel({required signIn, options})`: the lines, the page (address and code, each with Copy; "Open the page" opens the
  `https` address shown above it at the press, any other goes through caney's question), the form it asks, the dropped connection,
  the end.
  It does not scroll and has no leaving buttons.
- **A sign-in's form**: `SealedSignInAsk(AcpSecretRequestParams, SecretCardEnvironment)` (a `SignInAsk<AcpSecretRequestReply>`,
  drawn as `SecretRequestCard`; the application sends the reply to its host, and on null an `AcpSecretCancelled` or nothing, as
  its host takes); `SignInFormAsk` (the schema's form; one with a secret field is not drawn); `UnsealedSignInAsk` (title, the
  `destination` line, then the schema's fields with each secret one hidden as `SecretRequestCard`'s are, with no default; a
  secret picked from options cannot be hidden, so it is not asked. Send answers with `UnsealedSignInReply(plain, secret)`; the
  fields are emptied when it is sent, when the sign-in is cancelled and when another ask takes its place).
- `AccountOptions({words, providerIcon, methodIcon, standardTitle, suggestName, taken, more, unavailableAction, inputs, ask})`, each optional:
  `unavailableAction(context, provider, method, reload)` draws beside a reachable method the catalog marks unavailable.
  Call `reload()` after the action succeeds to reread the same provider and keep the typed name.
  `providerIcon(context, provider)` and `methodIcon(context, provider, method)` are widgets (none are drawn without them: the
  package names no service); `standardTitle(id)` words a kind's `provides`; `suggestName(provider)` starts a name (the id,
  then `-2`, `-3` while `taken(name)`); `more(context, AccountDraft(provider, name, method))` is the app's part under "More"
  (null: no "More"; keep what it holds in the app); `inputs(context, method, onChanged)` replaces the form of a method's
  `inputs` (`onChanged(null)` while it cannot be sent); `ask(context, signIn, ask)` replaces the form a sign-in asks, or draws
  a `SignInAsk` of the app's own.
- **Words**: `AccountWords` (English) and `SpanishAccountWords`, chosen by the app's locale unless `words` is given; extend
  either to replace any. Its `fields` are a `FieldWords` and its `secret` a `SecretWords` (also `SecretRequestCard(words:)`).
  The words of caney's dialogs come from the app's `ShellWordsScope`.
- Keys for tests: `account-dialog`, `account-provider`, `unavailable-provider <id>`, `account-name`, `login-method <id>`,
  `under-way <name>`, `sign-in-destination`, `secret-<field>` and `question-<field>` (a sign-in's fields),
  `account-more`, `account-start`, `account-cancel`, `account-back`, `account-later`, `account-done`, `sign-in-page`,
  `sign-in-url`, `sign-in-code`, `sign-in-copy-url`, `sign-in-copy-code`, `sign-in-open`, `sign-in-disconnected`,
  `sign-in-done`, `sign-in-failed`, `sign-in-cancelled`, `sign-in-form-send`.

## Composer

`Composer({controller, onSend, focusNode, enabled, working, starting, onStop, canQueue, onSuggestions, suggestionLimit, onSteer, enterSteers, queueTooltip, steerTooltip, commands, centred, hint, header, attachments, pickFiles,
pickFolder, clipboard, pasteAsFile, primary, holdPrimary, below, plusItems, onShiftTab, recall, actions, commandsTitle, actionsTitle,
mentions})`: one rounded box (key `composer`) holding `+` at the left (`composer-plus`), the field, and at the right one button; above the field, the attachment cards, under the box the host's line. The field has `/` suggestions from the agent's commands (and the host's own `actions`), `@` mentions from the host and paste. `hint` defaults to "Message".
The right end: while the message is empty (no text but spaces, nothing attached) the host's `primary` widget (key `composer-primary`); once it holds text or an attachment, Send (`composer-send`) in its place, or with no `primary`, Send always. A `primary` put away stays in the tree, undrawn, so its state outlives the typing; `holdPrimary` draws it beside Send for a control that is mid-action (a dictation that is listening). While `working`, Stop (`composer-stop`) is always there beside the primary control, and a message typed also shows Queue (`composer-queue`, with `canQueue`) and, with `onSteer`, Steer (`composer-steer`); a spinner stands in while `starting`. Enter does Queue (`onSend`), or Steer when `enterSteers`, and Alt+Enter the other; each tooltip names its key. `queueTooltip` and `steerTooltip` replace the package's English words.
When the `/` list shows, the arrow keys, Enter, Tab and Escape are its (`onSuggestions` says so); `canQueue: false` leaves Stop alone while a turn runs.
`ComposerState.onKey` handles Shift+Tab (`onShiftTab`), Up in an empty message (`recall`: the last message sent, or null) and Ctrl+V (⌘V)
itself, whatever `focusNode` it is given; `paste()` is public.

- Slots: `header` at the top of the box; `primary` at its right; `plusItems` at the top of the `+` menu; `below: List<Widget>` the line
  under the box, right-aligned from `Composer.wideFrom` (600 px) and, narrower, from the left, wrapping onto more lines. A source picker, a mode or
  model chooser, an overlays control go in `below`; `ComposerPill({label, icon, leading, danger, status, enabled, quiet})` is the control's look: in
  `below` (`ComposerQuiet`, which `below` wraps its children in) it is plain muted text with no icon and no chevron, elsewhere it has both; `leading`
  takes the app's own mark (a source's or an agent's logo), drawn at the pill's size and colour in either.
- `ComposerAttachments` (the app implements it): `canAttach`, `chips: List<ComposerChip>`, `addFiles(List<PickedFile>)`,
  `addPaths`, `addImage`, `addText`, `addFolder`, `remove(key)`; each `add` answers problems to tell the person. A chip is a card: an
  image's own picture (72 px square, its name, size and note in the tooltip), a file or folder as an icon with its name and size or note, a refusal outlined
  in the look's danger colour, each with an × (`Remove <name>`). The package adds the
  "Add files or images…", "Add a folder reference…" and "Paste from clipboard" entries when it is given one, using `pickFiles` and
  `pickFolder`; they are off while `canAttach` is false, and `+` stays on for the host's `plusItems`. `ClipboardReader` (`image`, `files`, `text`) is the paste source; `TextClipboard` is the default.
- `actions: List<ComposerAction>` (`name`, `description`, `run`, optional `group`): the host's own `/` entries; an action with a `group` is listed under that heading instead of `actionsTitle`, each group together in the order first listed. With any, `/` lists two groups under titles
  (`commandsTitle`, default "Agent commands", and `actionsTitle`, default "Host actions"); choosing an action runs it, clears the typed
  text and sends nothing. With none, the list is the agent's commands alone, untitled. `hint` is the placeholder, so a host changes it
  whenever its state does; it is kept to one line and ends in an ellipsis when the field is narrower.
- `mentions: ComposerMentions` (the app implements it): `search(query) -> Future<List<MentionCandidate>>` and `pick(candidate) -> String?`
  (a problem to tell the person, or null once taken). An `@` at the start or after whitespace, up to the caret, lists up to 8
  candidates (`MentionCandidate({label, detail, folder, key, group, icon})` (candidates with a `group` are listed under its heading, each group together; an `icon` replaces the file or folder one)); choosing one writes `@label ` in its place after `pick` accepts it, and a
  refusal is shown and leaves the text. An answer to a query that has since changed is dropped. `mentionAt(text, caret)` finds the `@`.
  The package never reads a file: what a mention is, and what it may name, is the host's.
- `UsagePill({report, warnPermille, now})` and `UsageMenu`: an account's usage buckets (`UsageReport` of `coqui_acp_chat`); the words
  are in `usage_text.dart` (`pillText`, `bucketLine`, `headlineOf`, `levelOf`, `describeUsage`, `spanText`, ...).

## Changes and diffs

`changesOf(entries) -> List<FileChange>` (path, before, after, patches, `added`, `removed`, `lines`, `version`),
`ChangesPane({files, isViewed, onViewed, onComment, onClose, color, dialog})`: files as the agent sent them, a mark of viewed per file
version, and a comment on a line written into the message. `FileChange.lines` contains Caney's `DiffLine` values, with
`oldNumber` and `newNumber` in place of `ChangeLine.old` and `now`.
The pane builds rows as they approach the visible portion of each file and keeps a single horizontal scroll per file.

Import `package:caney/diff.dart` for `DiffView.inline(diff: ..., path: ..., wrap: ..., contextLines: ...)`. Use `compareTexts` and
`readDiff` from that library or from plain Dart's `package:caney_core/diff.dart` in place of `diffLines` and `patchLines`. Set
`contextLines` on the view in place of `withContext`. Use Caney's `DiffKind.kept` where the old type used `same`. Keep the result
between builds. Pass `limits: toolDiffLimits` (of `coqui_acp_chat`) to both, as the cards, the fold's counts and the changes pane
do: a text is too large to compare only past what `ChatLimits.toolText` keeps at its default, whatever its number of lines. Changing the diff resets Caney's folds and Show more. Copying a selection across the drawn lines gives their text
without the diff signs or line numbers.

## Also exported

`ToolCard`, `ToolEntry`, `ToolBlockView`, `CodeBox`, `TerminalBlock`, `TranscriptEntry`, `AgentMarkdown` (below), `CopyButton`, `Thought`, `CompactionView`, `MessageBox`, `FoldLine`, `SummaryText`,
`ToolBurst`, `TurnWork`, `PlanChecklist`, `conversationText(entries, {agentName, terminals})` (the text Select all copies of a verbose transcript, less the plan), `plainMarkdown(text)` (caney's: a block to a line, a table's cells by tab).

## AgentMarkdown

```dart
const AgentMarkdown({required String text, MarkdownLinkPress? onTapLink, bool Function(String address)? followsAlso,
    MarkdownFilePress? onFile, MarkdownFilePress? onNetworkFile, bool opensLinks = true, MarkdownPicture? picture, MarkdownCode? code, List<MarkdownWords> words = const [], bool softLineBreak = false});
```

caney's `MarkdownView` in the look in use (`code` is a code block's ground, `raised` that of code in a line and of a table's head). The types are caney's, from
`package:caney/markdown.dart` and `package:caney/code.dart`; what it draws, bounds and never opens is in caney's `lib/src/markdown/AGENTS.md`.

- The text is a stranger's: nothing is fetched, HTML is the text it is, a picture is its words, hidden characters are written `<U+XXXX>`.
- `onTapLink(context, address, label)` is called in the press for `http`, `https` and `mailto`, for what `followsAlso` takes (an app's own scheme, a relative path) and
  for the addresses of `words`. Any other link, and every link without it, shows the whole address, which only a second press opens. `javascript:`, `data:`, `file:`, a
  user name and a backslash never reach it.
- `onFile(context, path, label)` is called in the press for a link to a file of this computer (`file:`, a drive letter, a relative path with a backslash), decoded, with a
  line number or fragment still on it. Without it such a link shows its address. A stranger wrote the path: check that it is a file in a folder the host means to show, and
  never run it (caney's "Links to files").
- `onNetworkFile(context, path, label)` is the same for a link to a file of another computer, with its path as `\\server\share\...`; without it such a link shows
  its address, with Copy and Close. Even a look at such a path may sign the person in at that computer: show it, and touch it only at their word.
- `opensLinks: false` shows an address with Copy and without Open, for a press, a held touch, a key and a screen reader alike.
  `onTapLink` then gets `words` and what `followsAlso` takes, which is asked about `http`, `https` and `mailto` too. A `picture`
  that fetches what the text names is not covered: give none.
- `words: [MarkdownWords(pattern:, address:, asCode:)]`: the host's own words that become links, in the text, or with `asCode` a whole code span.
- `code: codeColours()` colours code blocks; `picture` draws a picture by the host's leave, null for its words.
- **`code`, `picture` and `words` are the same objects from build to build** (a field or a top-level value, not an expression in `build`): others build every block again.
  A `MarkdownWords` is compared by its `pattern` and `address` as objects, so two made alike are not equal. Others are drawn at once, though the text is the same.
- A text that grows, in the same place of the tree, keeps its blocks: a piece builds the last one. What a piece costs still rises slowly with the length, as all of the message is laid out.
- Its text is `RichText`, not `Text`: a test finds it with `find.text(..., findRichText: true)`.
- Inside a selection (`ChatTranscript`'s, an app's) it is part of that one; outside any it can be selected by itself. A paragraph, an item and a table's row are copied on lines of their own, a tab between cells, without list markers.

## Gotchas

- Tests draw with the test font (every glyph a square); the goldens in `test/goldens/` show layout and colour. Regenerate with
  `flutter test --update-goldens test/goldens_test.dart` and look at them.
- New widget tests alone with `--concurrency 1`.
- `example/` is a scripted conversation: `flutter build web --release` (JavaScript) and `--wasm`.
