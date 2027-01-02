// What one sign-in says and asks as it runs, and how it ended.

import 'dart:async';

import 'package:caney/shell.dart' show CopyButton, openAddressText;
import 'package:caney/text.dart' show showHidden;
import 'package:coqui_acp_chat/accounts.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart' show shortLine;
import 'package:material_ui/material_ui.dart';

import '../cards.dart' show plainText;
import '../look.dart';
import '../secret_cards.dart' show SecretRequestCard;
import 'form.dart';
import 'options.dart';
import 'words.dart';

/// One sign-in, followed as it changes: the lines it printed, the page to open with its code, the form it asks and how it ended.
/// It does not scroll and has no buttons to leave: `AccountDialog` gives both, and an app that draws it elsewhere does.
///
/// A page opens only on a press, after caney's dialog has shown its whole address.
class SignInPanel extends StatefulWidget {
  const SignInPanel({super.key, required this.signIn, this.options = const AccountOptions()});

  final SignIn signIn;
  final AccountOptions options;

  @override
  State<SignInPanel> createState() => _SignInPanelState();
}

class _SignInPanelState extends State<SignInPanel> {
  @override
  void initState() {
    super.initState();
    widget.signIn.addListener(_changed);
  }

  @override
  void didUpdateWidget(SignInPanel oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.signIn, widget.signIn)) {
      oldWidget.signIn.removeListener(_changed);
      widget.signIn.addListener(_changed);
    }
  }

  @override
  void dispose() {
    widget.signIn.removeListener(_changed);
    super.dispose();
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  Widget build(BuildContext context) {
    final signIn = widget.signIn;
    final words = widget.options.words ?? AccountWords.of(context);
    final scheme = Theme.of(context).colorScheme;
    final page = signIn.page, asking = signIn.asking;
    final ended = switch (signIn.phase) {
      SignInPhase.running => null,
      SignInPhase.done => (const Key('sign-in-done'), signIn.again ? words.signedIn(signIn.account!) : words.added(signIn.account!)),
      SignInPhase.failed => (const Key('sign-in-failed'), words.failed(plainText(signIn.problem!))),
      SignInPhase.cancelled => (const Key('sign-in-cancelled'), words.cancelled),
    };
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      for (final line in signIn.said) Padding(padding: const EdgeInsets.only(bottom: 4), child: SelectableText(plainText(line))),
      if (signIn.running && page != null) _PageStep(page: page, words: words),
      if (asking != null) KeyedSubtree(key: ObjectKey(asking), child: _asked(context, asking, words)),
      if (signIn.running && !signIn.linked)
        _Status(key: const Key('sign-in-disconnected'), mark: Icon(Icons.cloud_off_outlined, size: 16, color: context.chatLook.muted), text: words.disconnected)
      else if (signIn.running && asking == null)
        _Status(mark: const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2)), text: words.waiting),
      if (ended case (final key, final text))
        Semantics(
          liveRegion: true,
          child: SelectableText(text, key: key, style: signIn.phase == SignInPhase.failed ? TextStyle(color: scheme.error) : null),
        ),
    ]);
  }

  Widget _asked(BuildContext context, SignInAsk<Object?> ask, AccountWords words) {
    final own = widget.options.ask?.call(context, widget.signIn, ask);
    if (own != null) return own;
    return switch (ask) {
      SealedSignInAsk(:final request, :final environment) => SecretRequestCard(
        request: request,
        environment: environment,
        agent: environment.host,
        words: words.secret,
        onReply: (reply) => widget.signIn.answer(ask, reply),
      ),
      SignInFormAsk() => _AskedForm(ask: ask, words: words, onSend: (values) => widget.signIn.answer(ask, values)),
      UnsealedSignInAsk() => UnsealedForm(ask: ask, words: words, onSend: (reply) => widget.signIn.answer(ask, reply)),
      // Its own kind, with no widget for it: nothing to fill, and the dialog's Cancel ends the sign-in.
      _ => Text(words.secretNotSealed, key: const Key('sign-in-ask-unknown')),
    };
  }
}

/// A mark beside what the sign-in is doing.
class _Status extends StatelessWidget {
  const _Status({super.key, required this.mark, required this.text});

  final Widget mark;
  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 8),
    child: Row(children: [
      mark,
      const SizedBox(width: 12),
      Flexible(child: Semantics(liveRegion: true, child: Text(text))),
    ]),
  );
}

class _PageStep extends StatelessWidget {
  const _PageStep({required this.page, required this.words});

  final SignInPage page;
  final AccountWords words;

  /// Opens the page at the press: the whole address is above the button, so it is not shown and asked about again. An address
  /// that is no `https` one, or that the system does not open, is still shown with why.
  VoidCallback _open(BuildContext context) => () {
    final host = Uri.tryParse(page.url)?.host ?? '';
    unawaited(openAddressText(context, page.url, trusted: {if (host.isNotEmpty) host}));
  };

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    final code = page.userCode, until = page.expiresAt;
    return Container(
      key: const Key('sign-in-page'),
      margin: const EdgeInsets.symmetric(vertical: 8),
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(color: Theme.of(context).colorScheme.surfaceContainerHighest, borderRadius: BorderRadius.circular(8)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text(words.openThisPage),
        const SizedBox(height: 4),
        Row(children: [
          Expanded(child: SelectableText(showHidden(page.url), key: const Key('sign-in-url'), textDirection: TextDirection.ltr)),
          CopyButton(page.url, key: const Key('sign-in-copy-url'), tooltip: words.copyLink),
        ]),
        if (code != null) ...[
          const SizedBox(height: 8),
          Text(words.confirmCode),
          Row(children: [
            Flexible(
              child: SelectableText(
                showHidden(shortLine(code) ?? ''),
                key: const Key('sign-in-code'),
                textDirection: TextDirection.ltr,
                style: TextStyle(fontFamily: look.codeFont, fontSize: 18, letterSpacing: 2),
              ),
            ),
            const SizedBox(width: 8),
            CopyButton(code, key: const Key('sign-in-copy-code'), tooltip: words.copyCode),
          ]),
        ],
        if (until != null)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Text(
              words.goodUntil(MaterialLocalizations.of(context).formatTimeOfDay(TimeOfDay.fromDateTime(until.toLocal()))),
              style: Theme.of(context).textTheme.bodySmall?.copyWith(color: look.muted),
            ),
          ),
        const SizedBox(height: 8),
        OutlinedButton(key: const Key('sign-in-open'), onPressed: _open(context), child: Text(words.openPage)),
      ]),
    );
  }
}

/// A form the sign-in asks that is not sealed: its fields travel as they are, so one with a secret is not drawn.
class _AskedForm extends StatefulWidget {
  const _AskedForm({required this.ask, required this.words, required this.onSend});

  final SignInFormAsk ask;
  final AccountWords words;
  final ValueChanged<Map<String, Object?>> onSend;

  @override
  State<_AskedForm> createState() => _AskedFormState();
}

class _AskedFormState extends State<_AskedForm> {
  Map<String, Object?>? _values;
  bool _tried = false;

  @override
  Widget build(BuildContext context) {
    if (asksSecret(widget.ask.schema)) return Text(widget.words.secretNotSealed, key: const Key('sign-in-ask-refused'));
    final values = _values;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Text(plainText(widget.ask.title), style: Theme.of(context).textTheme.titleSmall),
        AccountForm(schema: widget.ask.schema, words: widget.words.fields, tried: _tried, onChanged: (values) => setState(() => _values = values)),
        const SizedBox(height: 8),
        Align(
          alignment: AlignmentDirectional.centerEnd,
          child: FilledButton(
            key: const Key('sign-in-form-send'),
            onPressed: () => values == null ? setState(() => _tried = true) : widget.onSend(values),
            child: Text(widget.words.send),
          ),
        ),
      ]),
    );
  }
}
