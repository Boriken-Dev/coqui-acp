import 'dart:async';
import 'dart:math' as math;

import 'package:caney/diff.dart';
import 'package:caney/text.dart' show showHidden;
import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'cards.dart';
import 'look.dart';

/// How a [PermissionCard] lays out its answers.
enum PermissionLayout {
  /// Deny beside a split primary button: the agent's "always" answer where it offers one, else allow once, the rest in a menu.
  split,

  /// Allow once is the filled button beside Deny; the lasting answers are rows under "More choices", each saying how far it reaches.
  onceFirst,
}

/// A lasting answer of the host's own, given to a [PermissionCard] as data: a row under "More choices" with a line of how far it reaches.
class LastingAnswer {
  const LastingAnswer({required this.label, required this.reach, required this.onPressed});

  /// The row's name ("Always allow edits in ledger").
  final String label;

  /// How far it reaches, read by a screen reader before the row can be pressed ("You read the rule before it is saved.").
  final String reach;

  /// What a press does. It returns whether the request was answered: true switches the card's answers off until the host takes
  /// the card away or says it was refused; false (a dialog the person closed) leaves the card as it was.
  final FutureOr<bool> Function() onPressed;
}

/// The card's own words in [PermissionLayout.onceFirst]. Caney's ShellWords supply the labels inside the diff.
class PermissionWords {
  const PermissionWords({
    this.needsInput = 'Needs your input',
    this.question = permissionQuestion,
    this.unnamedAgent = 'The agent',
    this.allowOnce = 'Allow once',
    this.allowAlways = 'Allow always',
    this.deny = 'Deny',
    this.neverAllow = 'Never allow',
    this.answer = 'An answer',
    this.moreChoices = 'More choices',
    this.agentKeeps = _agentKeeps,
    this.onceReach = 'Only this request.',
    this.sending = 'Sending your answer…',
    this.refused = _refused,
    this.position = _position,
    this.noAnswer = _noAnswer,
    this.cancelRequest = 'Cancel the request',
    this.bypassForPerson = 'Bypass leaves a question or a plan to you, so this one is yours to answer.',
    this.bypassAllowOnly = 'Bypass answers only a request that offers to allow, so this one is yours to answer.',
    this.proposedText = 'Proposed text',
    this.emptyProposedText = 'Proposed text is empty',
    this.changeCount = _changeCount,
  });

  /// The question made from the agent's name and the tool's title.
  final String Function(String agent, String title) question;

  /// The labels of an answer the agent sent without a name, by its kind, and of one of no kind the card knows.
  final String needsInput, unnamedAgent, allowOnce, allowAlways, deny, neverAllow, answer, moreChoices;

  /// What an answer of the agent's reaches: it keeps it, and the host cannot see or undo it.
  final String Function(String agent, String host) agentKeeps;

  /// What a second allow-once answer reaches.
  final String onceReach;

  /// Shown while the answer is on its way, and when the agent did not take it.
  final String sending;
  final String Function(String agent) refused;

  /// "1 of 3": the place of this request among those waiting.
  final String Function(int place, int total) position;

  /// The line for a request that came with no answer the host can give.
  final String Function(String host) noAnswer;
  final String cancelRequest, bypassForPerson, bypassAllowOnly;

  /// The heading for the text shown when a comparison is too large.
  final String proposedText, emptyProposedText;

  /// The line over the changes of a request with several: how many the card draws, and how many more a limit left out.
  final String Function(int shown, int leftOut) changeCount;

  static String _agentKeeps(String agent, String host) => '$host cannot see or undo what $agent keeps.';
  static String _refused(String agent) => '$agent did not take the answer. Try again.';
  static String _position(int place, int total) => '$place of $total';
  static String _noAnswer(String host) => 'The agent offered no answer $host can give.';
  static String _changeCount(int shown, int leftOut) =>
      leftOut == 0 ? '$shown changes' : '$shown of ${shown + leftOut} changes shown; $leftOut left out.';
}

/// The line over the changes of a card that has several, or left some out; null otherwise.
Widget? changeCountLine(BuildContext context, PermissionWords words, int shown, int leftOut) => shown + leftOut < 2 && leftOut == 0
    ? null
    : Padding(
        key: const Key('permission-changes'),
        padding: const EdgeInsets.only(bottom: 4),
        child: Text(words.changeCount(shown, leftOut), style: Theme.of(context).textTheme.labelSmall?.copyWith(fontWeight: FontWeight.w600)),
      );

/// Black or white, whichever reads better on [background]: at least 4.5 to 1 on any colour.
Color onColor(Color background) {
  final l = background.computeLuminance();
  final white = 1.05 / (l + 0.05);
  final black = (l + 0.05) / 0.05;
  return white >= black ? const Color(0xFFFFFFFF) : const Color(0xFF000000);
}

/// The body of a [PermissionCard] in [PermissionLayout.onceFirst].
class OnceFirstCard extends StatefulWidget {
  const OnceFirstCard({super.key, required this.card});

  final PermissionCard card;

  @override
  State<OnceFirstCard> createState() => _OnceFirstState();
}

class _Row {
  _Row({required this.id, required this.label, required this.reach, this.option, this.host});

  final String id, label, reach;
  final AcpPermissionOption? option;
  final int? host;
}

class _OnceFirstState extends State<OnceFirstCard> {
  /// The answer pressed and waiting for the host, or a host answer's index; null when none.
  AcpPermissionOption? _pending;
  int? _pendingHost;

  /// A host answer is being decided (a dialog open): the answers are off without a progress mark.
  bool _busy = false;
  bool _open = false;
  bool _refusedShown = false;
  bool _hadFocus = false;

  final FocusNode _cardNode = FocusNode(debugLabel: 'permission-card', skipTraversal: true);
  final FocusNode _moreNode = FocusNode(debugLabel: 'permission-more');
  final List<FocusNode> _rowNodes = [];

  PermissionCard get card => widget.card;
  bool get _locked => _pending != null || _pendingHost != null || _busy;

  @override
  void initState() {
    super.initState();
    card.refused?.addListener(_onRefused);
  }

  @override
  void didUpdateWidget(OnceFirstCard old) {
    super.didUpdateWidget(old);
    if (!identical(old.card.refused, card.refused)) {
      old.card.refused?.removeListener(_onRefused);
      card.refused?.addListener(_onRefused);
    }
    if (_another(old.card, card)) {
      // A different request: nothing carried over, and no focus taken.
      _pending = null;
      _pendingHost = null;
      _busy = false;
      _open = false;
      _refusedShown = false;
    }
  }

  static bool _another(PermissionCard a, PermissionCard b) {
    if (a.request != null || b.request != null) return a.request != b.request;
    if (b.more < a.more) return true;
    if (a.title != b.title || a.options.length != b.options.length || a.lasting.length != b.lasting.length) return true;
    for (var i = 0; i < a.options.length; i++) {
      if (a.options[i].optionId != b.options[i].optionId) return true;
    }
    return false;
  }

  @override
  void dispose() {
    card.refused?.removeListener(_onRefused);
    _cardNode.dispose();
    _moreNode.dispose();
    for (final node in _rowNodes) {
      node.dispose();
    }
    super.dispose();
  }

  void _onRefused() {
    if (!mounted || !_locked) return;
    setState(() {
      _pending = null;
      _pendingHost = null;
      _busy = false;
      _refusedShown = true;
    });
    _restoreFocus();
  }

  /// Where the person was, when they were in the card, goes to a control that answers nothing: never to an answer.
  void _restoreFocus() {
    if (!_hadFocus) return;
    _hadFocus = false;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      (_moreNode.canRequestFocus && _moreNode.context != null ? _moreNode : _cardNode).requestFocus();
    });
  }

  void _choose(AcpPermissionOption option) {
    if (_locked) return;
    _hadFocus = _cardNode.hasFocus;
    setState(() {
      _pending = option;
      _refusedShown = false;
    });
    try {
      card.onChoose(option);
    } catch (_) {
      setState(() => _pending = null);
      rethrow;
    }
  }

  Future<void> _chooseHost(int index) async {
    if (_locked) return;
    _hadFocus = _cardNode.hasFocus;
    setState(() {
      _busy = true;
      _refusedShown = false;
    });
    var answered = false;
    try {
      answered = await card.lasting[index].onPressed();
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          if (answered) _pendingHost = index;
        });
        if (!answered) _restoreFocus();
      }
    }
  }

  void _toggle() => setState(() => _open = !_open);

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (event is KeyUpEvent || !_open) return KeyEventResult.ignored;
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.escape) {
      if (event is! KeyDownEvent) return KeyEventResult.handled;
      final inside = _moreNode.hasPrimaryFocus || _rowNodes.any((node) => node.hasPrimaryFocus);
      setState(() => _open = false);
      if (inside) _moreNode.requestFocus();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowDown || key == LogicalKeyboardKey.arrowUp) {
      final order = [..._rowNodes, _moreNode].where((node) => node.canRequestFocus).toList();
      final at = order.indexWhere((node) => node.hasPrimaryFocus);
      if (at < 0) return KeyEventResult.ignored;
      final to = (at + (key == LogicalKeyboardKey.arrowDown ? 1 : -1)).clamp(0, order.length - 1);
      order[to].requestFocus();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  String _name(AcpPermissionOption option, PermissionWords words) =>
      shortLine(option.name) ??
      switch (option.kind) {
        'allow_once' => words.allowOnce,
        'allow_always' => words.allowAlways,
        'reject_once' => words.deny,
        'reject_always' => words.neverAllow,
        _ => shortLine(option.kind) ?? shortLine(option.optionId) ?? words.answer,
      };

  @override
  Widget build(BuildContext context) {
    final words = card.words;
    final look = context.chatLook;
    final theme = Theme.of(context);
    final name = shortLine(card.agent) ?? words.unnamedAgent;
    final options = card.options;
    final deny = options.where((o) => o.kind == 'reject_once').firstOrNull;
    final once = options.where((o) => o.kind == 'allow_once').firstOrNull;
    final rest = [for (final o in options) if (o != deny && o != once) o];
    // The one answer that allows this once says so, whatever the agent calls it ("Yes"), and its own word is the tooltip; where the agent
    // offers several, only its names tell them apart.
    final named = once == null ? '' : _name(once, words);
    final several = options.where((o) => o.kind == 'allow_once').length > 1;
    final onceLabel = several ? named : words.allowOnce;
    // With no allow once, the allowing lasting answers stand as buttons, named as the agent named them.
    final standing = once == null ? [for (final o in rest) if (o.kind == 'allow_always') o] : const <AcpPermissionOption>[];
    final rows = <_Row>[
      for (final o in rest)
        if (!standing.contains(o))
          _Row(
            id: o.optionId,
            label: _name(o, words),
            reach: o.kind == 'allow_once' ? words.onceReach : words.agentKeeps(name, card.host),
            option: o,
          ),
      for (var i = 0; i < card.lasting.length; i++) _Row(id: 'lasting-$i', label: card.lasting[i].label, reach: card.lasting[i].reach, host: i),
    ];
    int rank(_Row row) => row.host != null ? 3 : switch (row.option!.kind) { 'allow_once' => 0, 'allow_always' => 1, 'reject_always' => 4, _ => 2 };
    rows.sort((a, b) => rank(a) - rank(b));
    while (_rowNodes.length < rows.length) {
      _rowNodes.add(FocusNode(debugLabel: 'permission-choice-${_rowNodes.length}'));
    }
    while (_rowNodes.length > rows.length) {
      _rowNodes.removeLast().dispose();
    }
    final open = _open && rows.isNotEmpty;
    final narrowScreen = MediaQuery.sizeOf(context).width < 730;
    final height = narrowScreen ? 44.0 : 40.0;
    final scale = MediaQuery.textScalerOf(context).scale(1);
    final fill = look.accent;
    final onFill = onColor(fill);
    final reduced = MediaQuery.disableAnimationsOf(context);

    Widget progress(Color color) => SizedBox(
      width: 16,
      height: 16,
      child: CircularProgressIndicator(strokeWidth: 2, color: color, value: reduced ? 0.7 : null),
    );

    Widget label(Widget text, {required bool pending, required Color color, String? hint}) => Row(mainAxisSize: MainAxisSize.min, children: [
      if (pending) ...[progress(color), const SizedBox(width: 8)],
      Flexible(child: text),
      if (hint != null) ...[const SizedBox(width: 8), _hint(theme, hint, color)],
    ]);

    return LayoutBuilder(builder: (context, outer) {
      final bound = card.availableHeight ?? (outer.hasBoundedHeight ? outer.maxHeight : MediaQuery.sizeOf(context).height);
      // What is asked takes its share of the height, and no more than leaves room for the answers under it.
      final lineHeight = 14 * 1.43 * scale;
      final buttonCount = (deny == null ? 0 : 1) + (once == null ? 0 : 1) + standing.length;
      final stacked = scale > 1.5;
      final answersHeight = stacked
          ? buttonCount * (math.max(height, 24 + 2 * lineHeight) + 8) + (rows.isEmpty ? 0 : height)
          : (buttonCount > 1 ? 2 : 1) * math.max(height, 24 + lineHeight) + (rows.isEmpty ? 0 : height) + 8;
      final reserve = 20 + 12 + 28 + 12 + answersHeight + 2 * lineHeight;
      final askedMax = math.min(bound * card.askedShare, bound - reserve).clamp(80.0, double.infinity);
      return Padding(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Wrap(spacing: 10, runSpacing: 4, crossAxisAlignment: WrapCrossAlignment.center, children: [
                Container(
                  key: const Key('needs-input'),
                  padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 3),
                  decoration: BoxDecoration(color: look.accent.withValues(alpha: 0.16), borderRadius: BorderRadius.circular(99)),
                  child: Row(mainAxisSize: MainAxisSize.min, children: [
                    Icon(Icons.circle, size: 8, color: look.accent),
                    const SizedBox(width: 6),
                    Flexible(child: Text(words.needsInput, style: theme.textTheme.labelMedium?.copyWith(color: look.text, fontWeight: FontWeight.w600))),
                  ]),
                ),
                if (card.more > 0)
                  Text(
                    words.position(1, card.more + 1),
                    key: const Key('permission-position'),
                    style: theme.textTheme.labelMedium?.copyWith(color: look.muted),
                  ),
              ]),
            ),
            Focus(
              focusNode: _cardNode,
              onKeyEvent: _key,
              child: Card(
                key: const Key('permission-card'),
                margin: EdgeInsets.zero,
                child: Padding(
                  padding: const EdgeInsets.all(14),
                  child: LayoutBuilder(builder: (context, constraints) {
                    final hints = constraints.maxWidth >= PermissionCard.hintsFrom;
                    final together = constraints.maxWidth < (scale > 1.3 ? 800 : PermissionCard.hintsFrom);
                    final small = theme.textTheme.labelSmall;

                    Widget filled() => _withName(onceLabel == named ? null : named, FilledButton(
                      key: const Key('permission-primary'),
                      style: FilledButton.styleFrom(
                        minimumSize: Size(together ? 0 : 88, height),
                        backgroundColor: fill,
                        foregroundColor: onFill,
                        disabledBackgroundColor: _pending == once ? fill : null,
                        disabledForegroundColor: _pending == once ? onFill : null,
                      ),
                      onPressed: _locked ? null : () => _choose(once!),
                      child: label(
                        Text(onceLabel, textAlign: TextAlign.center),
                        pending: _pending == once,
                        color: onFill,
                        hint: hints ? card.answerHints['allow_once'] : null,
                      ),
                    ));
                    Widget denyButton() => OutlinedButton(
                      key: const Key('permission-deny'),
                      style: OutlinedButton.styleFrom(minimumSize: Size(together ? 0 : 88, height)),
                      onPressed: _locked ? null : () => _choose(deny!),
                      child: label(
                        Text(card.denyLabel ?? words.deny, textAlign: TextAlign.center),
                        pending: _pending == deny,
                        color: look.text,
                        hint: hints ? card.answerHints['reject_once'] : null,
                      ),
                    );
                    Widget standingButton(AcpPermissionOption o) => OutlinedButton(
                      key: Key('answer-${o.kind}'),
                      style: OutlinedButton.styleFrom(minimumSize: Size(together ? 0 : 88, height)),
                      onPressed: _locked ? null : () => _choose(o),
                      child: label(
                        Text(_name(o, words), textAlign: TextAlign.center),
                        pending: _pending == o,
                        color: look.text,
                      ),
                    );
                    final more = rows.isEmpty
                        ? null
                        : Semantics(
                            button: true,
                            enabled: !_locked,
                            expanded: open,
                            label: words.moreChoices,
                            onTap: _locked ? null : _toggle,
                            excludeSemantics: true,
                            child: TextButton(
                              key: const Key('permission-more'),
                              focusNode: _moreNode,
                              style: TextButton.styleFrom(minimumSize: Size(0, height)),
                              onPressed: _locked ? null : _toggle,
                              child: Row(mainAxisSize: MainAxisSize.min, children: [
                                Flexible(child: Text(words.moreChoices)),
                                Icon(open ? Icons.arrow_drop_up : Icons.arrow_drop_down),
                              ]),
                            ),
                          );
                    final buttons = <Widget>[
                      if (together) ...card.extraAnswers,
                      if (deny != null) denyButton(),
                      if (once != null) filled(),
                      for (final o in standing) standingButton(o),
                    ];
                    final Widget answers;
                    if (together && stacked) {
                      // Text this large: each answer has the width of the card, allow once first.
                      answers = Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                        for (final button in buttons.reversed) Padding(padding: const EdgeInsets.only(bottom: 8), child: button),
                        if (more != null) Align(alignment: AlignmentDirectional.centerStart, child: more),
                      ]);
                    } else if (together) {
                      answers = Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                        if (buttons.isNotEmpty)
                          IntrinsicHeight(
                            child: Row(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                              for (var i = 0; i < buttons.length; i++) ...[if (i > 0) const SizedBox(width: 8), Expanded(child: buttons[i])],
                            ]),
                          ),
                        if (more != null) Align(alignment: AlignmentDirectional.centerStart, child: more),
                      ]);
                    } else {
                      answers = Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                        ?more,
                        Expanded(
                          child: Wrap(
                            alignment: WrapAlignment.end,
                            crossAxisAlignment: WrapCrossAlignment.center,
                            spacing: 8,
                            runSpacing: 8,
                            children: [...card.extraAnswers, ...buttons],
                          ),
                        ),
                      ]);
                    }

                    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                      ConstrainedBox(
                        constraints: BoxConstraints(maxHeight: askedMax),
                        child: Scrollbar(
                          child: SingleChildScrollView(
                            key: const Key('permission-asked'),
                            child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                              Semantics(
                                liveRegion: true,
                                container: true,
                                child: Text(words.question(name, card.title), style: theme.textTheme.titleMedium),
                              ),
                              if (card.reason?.isNotEmpty ?? false)
                                Padding(padding: const EdgeInsets.only(top: 2), child: Text(card.reason!, style: theme.textTheme.bodySmall?.copyWith(color: look.muted))),
                              if (card.changes.isNotEmpty || card.changesLeftOut > 0 || (card.detail?.isNotEmpty ?? false))
                                Padding(padding: const EdgeInsets.only(top: 10), child: _Asked(card: card, words: words)),
                              for (final note in card.notes) Padding(padding: const EdgeInsets.only(top: 4), child: note),
                              if (card.bypassPassed)
                                Padding(
                                  padding: const EdgeInsets.only(top: 4),
                                  child: Text(card.forPerson ? words.bypassForPerson : words.bypassAllowOnly, style: small?.copyWith(fontWeight: FontWeight.w600)),
                                ),
                              if (options.isEmpty && card.lasting.isEmpty)
                                Padding(padding: const EdgeInsets.only(top: 4), child: Text(words.noAnswer(card.host), style: small)),
                              if (open)
                                Padding(
                                  padding: const EdgeInsets.only(top: 10),
                                  child: Container(
                                    key: const Key('permission-choices'),
                                    decoration: BoxDecoration(border: Border.all(color: look.border), borderRadius: BorderRadius.circular(8)),
                                    clipBehavior: Clip.antiAlias,
                                    child: Column(children: [
                                      for (var i = 0; i < rows.length; i++) ...[
                                        if (i > 0) Divider(height: 1, color: look.border),
                                        _choiceRow(rows[i], i, theme, look, reduced),
                                      ],
                                    ]),
                                  ),
                                ),
                            ]),
                          ),
                        ),
                      ),
                      const SizedBox(height: 12),
                      answers,
                      if (card.options.isEmpty && card.onCancel != null)
                        Align(alignment: AlignmentDirectional.centerEnd, child: TextButton(onPressed: card.onCancel, child: Text(words.cancelRequest))),
                      if (_locked && !_busy)
                        Padding(
                          padding: const EdgeInsets.only(top: 8),
                          child: Semantics(liveRegion: true, child: Text(words.sending, key: const Key('permission-sending'), style: small)),
                        ),
                      if (_refusedShown && !_locked)
                        Padding(
                          padding: const EdgeInsets.only(top: 8),
                          child: Semantics(
                            liveRegion: true,
                            child: Text(words.refused(name), key: const Key('permission-refused'), style: small?.copyWith(fontWeight: FontWeight.w600)),
                          ),
                        ),
                    ]);
                  }),
                ),
              ),
            ),
          ],
        ),
      );
    });
  }

  Widget _choiceRow(_Row row, int index, ThemeData theme, ChatLook look, bool reduced) {
    final pending = row.option != null ? _pending == row.option : _pendingHost == row.host;
    return ConstrainedBox(constraints: const BoxConstraints(minHeight: 56), child: ListTile(
      key: Key('choice-${row.id}'),
      focusNode: _rowNodes[index],
      enabled: !_locked || pending,
      onTap: _locked ? null : () => row.option != null ? _choose(row.option!) : _chooseHost(row.host!),
      title: Text(row.label, style: theme.textTheme.bodyMedium?.copyWith(fontWeight: FontWeight.w600, color: look.text)),
      subtitle: Text(row.reach, style: theme.textTheme.bodySmall?.copyWith(color: look.muted)),
      trailing: pending
          ? SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2, value: reduced ? 0.7 : null))
          : Icon(Icons.chevron_right, color: look.muted),
    ));
  }

  static Widget _withName(String? name, Widget button) => name == null ? button : Tooltip(message: name, child: button);

  static Widget _hint(ThemeData theme, String text, Color color) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
    decoration: BoxDecoration(border: Border.all(color: color.withValues(alpha: 0.6)), borderRadius: BorderRadius.circular(4)),
    child: Text(text, style: theme.textTheme.labelSmall?.copyWith(color: color)),
  );
}

/// What is asked, wrapped at the width of the card.
class _Asked extends StatelessWidget {
  const _Asked({required this.card, required this.words});

  final PermissionCard card;
  final PermissionWords words;

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    final mono = TextStyle(fontFamily: look.codeFont, fontSize: 12.5);
    Widget? body;
    if (card.changes.isNotEmpty) {
      body = PermissionChanges(changes: card.changes, words: words);
    } else if (card.detail?.isNotEmpty ?? false) {
      final gutter = MediaQuery.textScalerOf(context).scale(16);
      body = Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        for (final line in card.detail!.split('\n'))
          Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            SizedBox(width: gutter),
            Expanded(child: SelectableText(line, style: mono)),
          ]),
      ]);
    }
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      ?changeCountLine(context, words, card.changes.length, card.changesLeftOut),
      if (body != null)
        Container(
          key: const Key('permission-detail'),
          width: double.infinity,
          decoration: BoxDecoration(color: look.code, borderRadius: BorderRadius.circular(8), border: Border.all(color: look.border)),
          padding: const EdgeInsets.all(10),
          child: body,
        ),
    ]);
  }
}

/// The changes a request would make, one under the other.
class PermissionChanges extends StatelessWidget {
  const PermissionChanges({super.key, required this.changes, required this.words, this.wrap = true});

  final List<ToolChange> changes;
  final PermissionWords words;
  final bool wrap;

  @override
  Widget build(BuildContext context) => Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
    for (final (index, change) in changes.indexed)
      Padding(
        padding: EdgeInsets.only(top: index == 0 ? 0 : 10),
        child: PermissionPreview(change: change, wrap: wrap, words: words),
      ),
  ]);
}

/// One proposed change in either permission layout, under its path, with the proposed text still available if the comparison
/// exceeds its limits. A change with no patch and no texts is its path alone.
class PermissionPreview extends StatefulWidget {
  const PermissionPreview({super.key, required this.change, this.wrap = true, this.words = const PermissionWords()});

  final ToolChange change;
  final bool wrap;
  final PermissionWords words;

  @override
  State<PermissionPreview> createState() => _PermissionPreviewState();
}

class _PermissionPreviewState extends State<PermissionPreview> {
  (String?, String?, String?)? _texts;
  late TextDiff _diff;
  String? _proposed;

  @override
  void initState() {
    super.initState();
    _read();
  }

  @override
  void didUpdateWidget(PermissionPreview oldWidget) {
    super.didUpdateWidget(oldWidget);
    _read();
  }

  void _read() {
    final texts = switch (widget.change) {
      ToolDiff(:final oldText, :final newText) => (oldText ?? '', newText, null),
      ToolPatch(:final text) => (null, null, text),
    };
    // Caney keeps the opened folds while the comparison object stays the same.
    if (_texts == texts) return;
    _texts = texts;
    final (before, after, patch) = texts;
    _diff = patch == null ? compareTexts(before!, after!, limits: toolDiffLimits) : readDiff(patch, limits: toolDiffLimits);
    _proposed = _diff.limit == DiffLimit.tooLarge ? showHidden(after!) : null;
  }

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    final mono = TextStyle(fontFamily: look.codeFont, fontSize: 12.5);
    final paths = switch (widget.change) {
      ToolDiff(:final path) => [if (path.isNotEmpty) path],
      // A patch with file headers draws its own names.
      ToolPatch(:final paths) => _diff.lines.any((line) => line.kind == DiffKind.file) ? const <String>[] : paths,
    };
    // Nothing was sent to compare, which is not the same as two texts that do not differ.
    final onlyNamed = paths.isNotEmpty &&
        switch (widget.change) {
          ToolDiff(:final oldText, :final newText) => (oldText ?? '').isEmpty && newText.isEmpty,
          ToolPatch(:final text) => text.isEmpty,
        };
    return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      for (final path in paths)
        Padding(padding: const EdgeInsets.only(bottom: 4), child: SelectableText(showHidden(path), style: mono.copyWith(color: look.muted))),
      // Without the counts: a phone's card has room for a few lines, and they are to be the change's.
      if (!onlyNamed)
        DiffView.inline(diff: _diff, path: paths.length == 1 ? paths.single : null, wrap: widget.wrap, counts: false, style: mono),
      if (_proposed case final text?) ...[
        const SizedBox(height: 4),
        Text(text.isEmpty ? widget.words.emptyProposedText : widget.words.proposedText),
        if (text.isNotEmpty) SelectableText(text, style: mono, textDirection: TextDirection.ltr),
      ],
    ]);
  }
}
