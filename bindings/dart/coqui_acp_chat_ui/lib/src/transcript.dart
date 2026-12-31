import 'dart:collection' show HashMap;

import 'package:caney/shell.dart' show CopiedBlock, CopiedList, SelectableTextArea;
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/rendering.dart' show ScrollDirection;

import 'copied.dart';
import 'entry.dart';
import 'fold.dart';
import 'folded.dart';
import 'look.dart';
import 'renderers.dart';
import 'working.dart';

/// A conversation: its entries laid out at the look's [ChatDensity], the agent's plan as a checklist at the end while it has one,
/// one selection over all of it, and the end kept in view as entries arrive until the person scrolls away, with a button back.
///
/// The selection is caney's `SelectableTextArea` and `CopiedList`: a drag, or Ctrl+A, copies the whole range, the entries that
/// are not built too, with who said each message on the line before and a blank line between entries. Inside a selection of
/// the host's it is part of that one.
///
/// It draws nothing of its own that a host cannot replace: [renderers] adds content kinds, a card for a kind of tool, and the
/// lines a burst, a turn and the plan fold into.
class ChatTranscript extends StatefulWidget {
  const ChatTranscript({
    super.key,
    required this.entries,
    this.terminals = const {},
    this.plan = const [],
    this.working = false,
    this.renderers = ChatRenderers.none,
    this.density,
    this.controller,
    this.narrow = false,
    this.turns = const [],
    this.agentName,
    this.starting,
    this.clock = DateTime.now,
  });

  /// In order, oldest first.
  final List<ChatEntryData> entries;

  /// What commands printed, by the terminal id a tool's content names.
  final Map<String, TerminalView> terminals;
  final List<PlanEntry> plan;

  /// Whether a turn is running, which keeps the last from folding.
  final bool working;
  final ChatRenderers renderers;

  /// How much it shows; the look's own when null.
  final ChatDensity? density;
  final ScrollController? controller;

  /// A phone's width: less space at the sides.
  final bool narrow;

  /// When the turns started and ended: a folded turn says how long it ran, and the working row counts from the running one's start.
  final List<TurnSpan> turns;

  /// Who the working row says is starting, as in "Starting Claude…", and who a copy says wrote the agent's messages.
  final String? agentName;

  /// Whether the session itself is still starting; null infers it from whether the conversation has seen any agent output yet.
  final bool? starting;

  /// The time the working row counts to.
  final DateTime Function() clock;

  @override
  State<ChatTranscript> createState() => ChatTranscriptState();
}

class ChatTranscriptState extends State<ChatTranscript> {
  /// How far from the end, in logical pixels, still counts as at the end.
  static const double nearEnd = 24;

  final TranscriptFold _fold = TranscriptFold(trackDropped: true);

  /// The widget of each item that has one, kept while the fold keeps the item: an identical widget is not built again.
  final Map<TranscriptItem, Widget> _views = HashMap.identity();

  /// How the folds went over the entries, for a host that measures or tests.
  TranscriptFold get fold => _fold;

  /// How many items have a widget kept.
  int get keptViews => _views.length;
  ScrollController? _own;
  bool _following = true;

  ScrollController get _scroll => widget.controller ?? (_own ??= ScrollController());

  /// Whether the end is in view and stays in view as entries arrive.
  bool get following => _following;

  bool _onScroll(ScrollNotification notification) {
    // Only the transcript's own scrolling, not a code box's inside an entry.
    if (notification.depth != 0) return false;
    if (notification is UserScrollNotification) {
      if (notification.direction == ScrollDirection.forward && _following) {
        setState(() => _following = false);
      }
      return false;
    }
    if (notification is ScrollUpdateNotification) {
      final delta = notification.scrollDelta ?? 0;
      if (delta < 0) {
        if (_following) setState(() => _following = false);
        return false;
      }
      if (delta > 0 && notification.metrics.extentAfter <= 2 && !_following) {
        setState(() => _following = true);
      }
      return false;
    }
    if (notification is ScrollEndNotification) {
      final atEnd = notification.metrics.extentAfter <= nearEnd;
      if (!atEnd && _following) {
        setState(() => _following = false);
      }
    }
    return false;
  }

  /// The transcript grew or shrank: while following, its end comes into view.
  bool _onMetrics(ScrollMetricsNotification notification) {
    if (notification.depth == 0 && _following && notification.metrics.extentAfter > 0) _toEnd();
    return false;
  }

  Widget _workingRow() {
    final running = widget.turns.where((turn) => turn.endedAt == null).lastOrNull;
    // The running turn's entries are those after the person's last message.
    final at = widget.entries.lastIndexWhere((entry) => entry.role == MessageRole.user);
    final turn = at < 0 ? widget.entries : widget.entries.sublist(at + 1);
    final since = at < 0 ? null : widget.entries[at].at;
    final initialStart = widget.starting ??
        !widget.entries.any(
          (entry) => entry.role == MessageRole.agent || entry.role == MessageRole.thought || entry.role == MessageRole.tool,
        );
    final look = context.chatLook;
    return look.column(
      Padding(
        padding: EdgeInsets.only(bottom: look.gap, top: 2),
        child: WorkingRow(
          headline: workingHeadline(turn, agent: widget.agentName, starting: initialStart),
          startedAt: running?.startedAt ?? since,
          clock: widget.clock,
        ),
      ),
    );
  }

  void _toEnd() {
    if (_scroll.hasClients) _scroll.jumpTo(_scroll.position.maxScrollExtent);
  }

  /// Follows the end again and brings it into view: what sending a message does.
  void jumpToLatest() {
    setState(() => _following = true);
    _toEnd();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _toEnd();
    });
  }

  @override
  void dispose() {
    _own?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final look = context.chatLook;
    final density = widget.density ?? look.density;
    final items = _fold.fold(
      widget.entries,
      density: density,
      working: widget.working,
      showThinking: look.showThinking,
      turns: widget.turns,
    );
    for (final gone in _fold.takeDropped()) {
      _views.remove(gone);
    }
    final plan = widget.plan, terminals = widget.terminals, agentName = widget.agentName;
    final planAt = plan.isEmpty ? -1 : items.length;
    // What a copy can reach; the working row after them is none of it.
    final messages = items.length + (plan.isEmpty ? 0 : 1);
    final count = messages + (widget.working ? 1 : 0);
    return ChatScope(
      renderers: widget.renderers,
      terminals: widget.terminals,
      child: Stack(children: [
        NotificationListener<ScrollMetricsNotification>(
          onNotification: _onMetrics,
          child: NotificationListener<ScrollNotification>(
            onNotification: _onScroll,
            child: SelectableTextArea(
              child: CopiedList(
                count: messages,
                textOf: (at) => at == planAt ? copiedPlan(plan) : copiedItem(items[at], terminals),
                headOf: (at) => at == planAt ? null : copiedHead(items[at], agentName),
                child: ListView.builder(
                  controller: _scroll,
                  padding: EdgeInsets.symmetric(horizontal: widget.narrow ? 12 : 40, vertical: look.padding + 10),
                  itemCount: count,
                  itemBuilder: (context, index) {
                    // The list is built oldest first, so its index is an entry's place in reading order.
                    if (index < items.length) {
                      final item = items[index];
                      return CopiedBlock.at(index, child: _views[item] ??= TranscriptItemView(item: item));
                    }
                    if (index != planAt) return SelectionContainer.disabled(child: _workingRow());
                    return CopiedBlock.at(
                      index,
                      child: look.column(Padding(padding: EdgeInsets.only(bottom: look.gap), child: PlanChecklist(entries: plan))),
                    );
                  },
                ),
              ),
            ),
          ),
        ),
        if (!_following)
          Positioned(
            left: 0,
            right: 0,
            bottom: 12,
            child: Center(
              child: IconButton.filledTonal(
                tooltip: 'Jump to latest',
                onPressed: jumpToLatest,
                icon: const Icon(Icons.arrow_downward_rounded),
              ),
            ),
          ),
      ]),
    );
  }
}
