# coqui_acp_chat_ui

Flutter widgets for an agent chat, over [`coqui_acp_chat`](../coqui_acp_chat): a transcript, the cards, the queue, a composer, a changes
pane and diffs, a **renderer registry** so an app adds its own content without forking, and **`ChatLook`**, the one theme extension they
draw with. It builds for the web (JavaScript and WebAssembly) and for desktop. Not published; the API may change in any release before 1.0.

Tool and permission cards draw Caney's numbered, syntax-highlighted diffs with foldable context. For a view of your own,
import `package:caney/diff.dart` at `fa83317d` and use `DiffView.inline(diff: compareTexts(before, after), path: path)`
or `DiffView.inline(diff: readDiff(patch))`. Compute the diff when the inputs change and keep it between builds, and pass
`limits: toolDiffLimits` (of `coqui_acp_chat`) to compare all a tool's text holds, as the cards do.
These replace the chat UI's `DiffView`, `diffLines`, `patchLines` and `withContext`. `ShellWords` supplies diff labels.
A permission card takes every change of a request (`changes`, each a `ToolDiff` or a `ToolPatch`, and `changesLeftOut`), draws
them one under the other with their paths, and shows the proposed text of a comparison that is too large.

- **Transcript** with three densities: *Verbose* shows every entry, *Thinking* folds a burst of finished tool calls into one line
  ("Edited calc.js, ran a command +1 −1"), *Normal* also folds a finished turn into "Worked for 1m 29s". A tool call that failed or
  waits is never folded. The agent's plan is a live checklist at the end.
- **Cards**: permission (the agent's own answers, plus slots for the app's), question (a form from the agent's schema), the prompt queue.
- **Composer**: one rounded box: `+` at the left, the text, attachments as picture or file cards above the text, and at the right the app's one control
  (a microphone) while the message is empty and Send once it holds something (Queue, Steer and Stop while a turn runs). `/` commands and the host's own
  actions, `@` mentions, paste (an image, files, a long text as an attachment). The app's choices (a source, mode or model chooser) go in a quiet line under the box,
  and a header and items in the `+` menu have slots too.
- **ChatLook**: semantic tokens (`bg`, `surface`, `raised`, `text`, `muted`, `accent`, `border`, `success`, `warning`, `danger`, sizes,
  `density`, `codeFont`) that default from the `material_ui` `ColorScheme`; an app's look is a preset.
- **Renderers**: `ChatRenderers(entry:, tool:, block:, burst:, work:, plan:)`.
- **Accounts** (`package:coqui_acp_chat_ui/accounts.dart`): add an account, sign in to one again and follow a sign-in, at any width, in
  English or Spanish, over an interface the app implements. A running sign-in may ask a sealed form (`SealedSignInAsk`), a form
  with no secret (`SignInFormAsk`) or one with secrets that the far side seals itself (`UnsealedSignInAsk`).

```dart
final scheme = ColorScheme.fromSeed(seedColor: Colors.orange, brightness: Brightness.dark);
MaterialApp(
  theme: ThemeData(colorScheme: scheme, extensions: [ChatLook.fromScheme(scheme, density: ChatDensity.normal)]),
  home: Scaffold(
    body: ChatTranscript(
      entries: [for (final message in session.messages) ModelEntry(message)],   // session: a coqui_acp_chat ChatSession
      terminals: session.terminals,
      plan: session.plan,
      working: session.status == ChatStatus.working,
      renderers: renderers,   // made once, outside build
    ),
  ),
);
```

A streamed update draws what changed: the turns from the first entry that changed are folded again and only the items that changed are built
again. An entry that carries a `key` and a `version` (`ChatEntry(key:, version:)`, or `VersionedEntry`) is the same when both are, whatever object it
is; a `ModelEntry` over the same message is the same until the message changes. Keep the same `renderers` between builds when they read nothing but
the entry (a new one has everything drawn again), and give a new `terminals` map when a terminal joins or prints. See [`AGENTS.md`](AGENTS.md).

[`AGENTS.md`](AGENTS.md) lists the whole API; [`example/`](example) is a scripted conversation.

## Development

```sh
flutter pub get
flutter analyze
flutter test
(cd example && flutter build web --release && flutter build web --release --wasm)
```
