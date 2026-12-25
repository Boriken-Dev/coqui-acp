import 'dart:collection' show HashMap;

import 'package:coqui_acp_chat/coqui_acp_chat.dart';

import 'diff.dart';
import 'entry.dart';
import 'look.dart';

/// Whether [call] is done with and went as it should, so that a line can stand for it. A call that failed, or waits or runs, is
/// shown whole: that is what a person looks for.
bool _foldable(ToolCall call) => switch (call.status) {
  ToolStatus.done || ToolStatus.cancelled || ToolStatus.stopped => true,
  ToolStatus.failed || ToolStatus.pending || ToolStatus.running => false,
};

bool _isWork(ChatEntryData entry) => entry.role == MessageRole.tool || entry.role == MessageRole.thought;

/// [entries] as a transcript lays them out at [density]. [working] says whether the last turn is still going. [turns] are the
/// conversation's turns by id, which give a folded turn its true duration; without one the duration is the entries' own span.
///
/// - [ChatDensity.verbose]: every entry as it is.
/// - [ChatDensity.thinking]: a run of finished tool calls becomes a [BurstItem]; a failed one, or one still going, stays an entry.
/// - [ChatDensity.normal]: also, thoughts are left out, and a finished turn's work, from its first tool call or thought to its
///   last, becomes a [WorkItem] unless one of its tool calls failed or is still waiting. What the agent said after its last piece
///   of work, its answer, stays outside. A turn still going folds its work so far into a [WorkItem] with [WorkItem.running] set,
///   thoughts kept, up to the first call that waits, runs or failed, which stays whole after it.
List<TranscriptItem> foldTranscript(
  List<ChatEntryData> entries, {
  required ChatDensity density,
  bool working = false,
  bool showThinking = true,
  List<TurnSpan> turns = const [],
}) {
  if (density == ChatDensity.verbose) {
    return [
      for (var i = 0; i < entries.length; i++)
        EntryItem(entries[i], streaming: working && showThinking && i == entries.length - 1 && entries[i].role == MessageRole.thought),
    ];
  }
  final items = <TranscriptItem>[];
  var start = 0;
  while (start < entries.length) {
    // A turn is a message of the person and what follows it, up to the next one.
    var end = start + 1;
    while (end < entries.length && entries[end].role != MessageRole.user) {
      end++;
    }
    final turn = entries.sublist(start, end);
    final last = end >= entries.length;
    items.addAll(_foldTurn(turn, density, finished: !(last && working), showThinking: showThinking, turns: turns));
    start = end;
  }
  return items;
}

/// The id of the turn [turn]'s entries belong to, when one of them says.
int? _turnIdOf(List<ChatEntryData> turn) {
  for (final entry in turn) {
    final id = switch (entry) {
      ModelEntry(:final message) => message.turn,
      ChatEntry(:final turn) => turn,
      _ => null,
    };
    if (id != null) return id;
  }
  return null;
}

List<TranscriptItem> _foldTurn(
  List<ChatEntryData> turn,
  ChatDensity density, {
  required bool finished,
  required bool showThinking,
  required List<TurnSpan> turns,
}) {
  final normal = density == ChatDensity.normal;
  final hasHead = turn.first.role == MessageRole.user;
  final head = hasHead ? turn.first : null;
  final rest = hasHead ? turn.sublist(1) : turn;
  final out = <TranscriptItem>[?head == null ? null : EntryItem(head)];
  final streamingThought = !finished && showThinking && rest.isNotEmpty && rest.last.role == MessageRole.thought ? rest.last : null;
  final activeRest = streamingThought == null ? rest : rest.sublist(0, rest.length - 1);
  final first = activeRest.indexWhere(_isWork);
  final lastAt = activeRest.lastIndexWhere(_isWork);
  final id = _turnIdOf(turn);
  final span = id == null ? null : turns.where((t) => t.id == id).firstOrNull;
  if (normal && finished && first >= 0) {
    final range = activeRest.sublist(first, lastAt + 1);
    final calls = [for (final entry in range) ?entry.tool];
    if (calls.every(_foldable)) {
      final ended = span?.endedAt;
      final duration = ended == null ? _span(head?.at ?? range.first.at, range.last.at) : _span(span!.startedAt, ended);
      out
        ..addAll(_foldRun(activeRest.sublist(0, first), hideThoughts: true))
        ..add(WorkItem(_foldRun(range, hideThoughts: false), duration, turn: id))
        ..addAll(_foldRun(activeRest.sublist(lastAt + 1), hideThoughts: true));
      return out;
    }
  }
  if (normal && !finished && first >= 0) {
    // Up to the first call that is not done with; what comes after it is drawn as it is.
    var stop = first;
    while (stop < activeRest.length) {
      final tool = activeRest[stop].tool;
      if (activeRest[stop].role == MessageRole.tool && tool != null && !_foldable(tool)) break;
      stop++;
    }
    final range = activeRest.sublist(first, stop).takeWhileEnd(_isWork);
    final end = first + range.length;
    if (range.isNotEmpty) {
      out
        ..addAll(_foldRun(activeRest.sublist(0, first), hideThoughts: true))
        ..add(WorkItem(_foldRun(range, hideThoughts: false), Duration.zero, turn: id, running: true))
        ..addAll(_foldRun(activeRest.sublist(end), hideThoughts: true));
      if (streamingThought != null) out.add(EntryItem(streamingThought, streaming: true));
      return out;
    }
  }
  out.addAll(_foldRun(activeRest, hideThoughts: normal));
  if (streamingThought != null) out.add(EntryItem(streamingThought, streaming: true));
  return out;
}

extension on List<ChatEntryData> {
  /// This list without the trailing entries that are not [keep]: what the agent said after its last piece of work is not work.
  List<ChatEntryData> takeWhileEnd(bool Function(ChatEntryData) keep) {
    var end = length;
    while (end > 0 && !keep(this[end - 1])) {
      end--;
    }
    return sublist(0, end);
  }
}

Duration _span(DateTime from, DateTime to) {
  final span = to.difference(from);
  return span.isNegative ? Duration.zero : span;
}

/// A run of entries with consecutive foldable tool calls made into bursts.
List<TranscriptItem> _foldRun(List<ChatEntryData> entries, {required bool hideThoughts}) {
  final out = <TranscriptItem>[];
  final burst = <ChatEntryData>[];
  void flush() {
    if (burst.isEmpty) return;
    out.add(BurstItem(List.of(burst)));
    burst.clear();
  }

  for (final entry in entries) {
    final tool = entry.tool;
    if (entry.role == MessageRole.tool && tool != null && _foldable(tool)) {
      burst.add(entry);
      continue;
    }
    if (entry.role == MessageRole.thought && hideThoughts) continue;
    flush();
    out.add(EntryItem(entry));
  }
  flush();
  return out;
}

/// What a line says of a burst of tool calls, and what they added and removed.
typedef BurstSummary = ({String text, int added, int removed});

final Expando<({int added, int removed})> _counted = Expando('lines changed');

({int added, int removed}) _countsOf(ToolBlock block) {
  if (_counted[block] case final known?) return known;
  var added = 0, removed = 0;
  void count(Iterable<DiffLine?> lines) {
    for (final line in lines) {
      if (line?.kind == DiffKind.added) added++;
      if (line?.kind == DiffKind.removed) removed++;
    }
  }

  switch (block) {
    case ToolDiff(:final oldText, :final newText):
      // A final line break ends a line, it does not start an empty one.
      String whole(String? text) => text != null && text.endsWith('\n') ? text.substring(0, text.length - 1) : text ?? '';
      count(diffLines(oldText == null ? null : whole(oldText), whole(newText)));
    case ToolPatch(:final text):
      count(patchLines(text));
    case ToolText() || ToolTerminal():
      break;
  }
  return _counted[block] = (added: added, removed: removed);
}

String _base(String path) {
  final cut = path.split(RegExp(r'[\\/]')).where((part) => part.isNotEmpty).lastOrNull ?? path;
  // A location may carry a line: `calc.js:2`.
  return cut.replaceFirst(RegExp(r':\d+$'), '');
}

String _count(int n, String one, String many) => n == 1 ? one : '$n $many';

/// "Edited calc.js, ran a command" and its line counts, for [calls]: each kind of work once, in the order it first came, with the
/// files named when there are few. Calls a stopped turn never ran are counted at the end, "(1 stopped)".
BurstSummary summarizeBurst(List<ToolCall> calls) {
  final order = <String>[];
  final paths = <String, Set<String>>{};
  final counts = <String, int>{};
  var added = 0, removed = 0, stopped = 0;
  for (final call in calls) {
    final kind = switch (call.kind) {
      'edit' || 'delete' || 'move' || 'read' || 'search' || 'execute' || 'fetch' => call.kind!,
      _ => 'other',
    };
    if (!counts.containsKey(kind)) order.add(kind);
    counts[kind] = (counts[kind] ?? 0) + 1;
    final named = kind == 'edit' || kind == 'delete' || kind == 'move' ? call.changedPaths : (kind == 'read' ? call.locations : const <String>[]);
    (paths[kind] ??= {}).addAll([for (final path in named) _base(path)]);
    if (call.status != ToolStatus.done) stopped++;
    for (final block in call.blocks) {
      final seen = _countsOf(block);
      added += seen.added;
      removed += seen.removed;
    }
  }
  String files(String verb, String kind) {
    final names = paths[kind] ?? const {};
    if (names.isEmpty) return '$verb ${_count(counts[kind]!, 'a file', 'files')}';
    if (names.length <= 2) return '$verb ${names.join(', ')}';
    return '$verb ${names.length} files';
  }

  final phrases = [
    for (final kind in order)
      switch (kind) {
        'edit' => files('edited', kind),
        'delete' => files('deleted', kind),
        'move' => files('moved', kind),
        'read' => files('read', kind),
        'search' => 'searched${counts[kind]! > 1 ? ' ${counts[kind]} times' : ''}',
        'execute' => 'ran ${_count(counts[kind]!, 'a command', 'commands')}',
        'fetch' => 'fetched ${_count(counts[kind]!, 'a page', 'pages')}',
        _ => 'used ${_count(counts[kind]!, 'a tool', 'tools')}',
      },
  ];
  var text = phrases.join(', ');
  text = text.isEmpty ? text : '${text[0].toUpperCase()}${text.substring(1)}';
  if (stopped > 0) text = '$text ($stopped stopped)';
  return (text: text, added: added, removed: removed);
}

/// A span as "1m 29s", "42s" or "1h 5m".
String spanLabel(Duration span) {
  final seconds = span.inSeconds;
  if (seconds < 1) return 'under a second';
  if (seconds < 60) return '${seconds}s';
  if (seconds < 3600) return '${seconds ~/ 60}m ${seconds % 60}s';
  return '${seconds ~/ 3600}h ${(seconds % 3600) ~/ 60}m';
}

/// [foldTranscript] that keeps what it folded between calls: only the turns from the first change on are folded again, and an
/// unchanged turn's items are the very objects handed out the time before, which is what lets a transcript keep their widgets.
///
/// A turn (a message of the person and what follows it; one entry at a time at [ChatDensity.verbose]) is kept when each of its
/// entries is what it was, and the density, whether it is the running turn, [showThinking] and its [TurnSpan] are too. An entry is
/// what it was when it is a [VersionedEntry] with the same key and version, or else the same object (a [ModelEntry] over the same
/// message is the same) that reads the same: its
/// role, text, time, turn id, and its tool call's title, kind, status, content and locations or its compaction's status, summary
/// and error. What a host's own renderer reads beyond these is the host's to say, with a [VersionedEntry].
///
/// What it keeps is the stamps and items of the turns of the last conversation it folded, so it is as large as that
/// conversation and no larger, however many times it is called.
final class TranscriptFold {
  /// With [trackDropped], the items a fold leaves out are listed for [takeDropped]; a caller that never reads them leaves it off,
  /// and the list does not grow.
  TranscriptFold({this.trackDropped = false});

  final bool trackDropped;
  final _kept = <_Folded>[];
  final _dropped = <TranscriptItem>[];

  /// How many entries the folds went over to fold them, and how many turns they kept and folded, in all.
  int visited = 0, keptTurns = 0, foldedTurns = 0;

  /// How many turns and entries the last fold holds.
  int get heldTurns => _kept.length;
  int get heldEntries => _kept.fold(0, (sum, turn) => sum + turn.seen.length);

  /// The items [fold] has left out since this was last read, which an earlier fold handed out and are of no use now: a cache of
  /// their widgets drops them. Always empty without [trackDropped].
  List<TranscriptItem> takeDropped() {
    final out = List.of(_dropped);
    _dropped.clear();
    return out;
  }

  /// [foldTranscript]'s items for [entries]. See there for the parameters.
  List<TranscriptItem> fold(
    List<ChatEntryData> entries, {
    required ChatDensity density,
    bool working = false,
    bool showThinking = true,
    List<TurnSpan> turns = const [],
  }) {
    final verbose = density == ChatDensity.verbose;
    final spans = <int, TurnSpan>{};
    for (final span in turns) {
      spans.putIfAbsent(span.id, () => span);
    }
    final items = <TranscriptItem>[];
    var start = 0, at = 0;
    while (start < entries.length) {
      var end = start + 1;
      while (!verbose && end < entries.length && entries[end].role != MessageRole.user) {
        end++;
      }
      final last = end >= entries.length;
      final finished = verbose ? !(working && showThinking && last && entries[start].role == MessageRole.thought) : !(last && working);
      final id = verbose ? null : _turnIdIn(entries, start, end);
      final span = id == null ? null : spans[id];
      final held = at < _kept.length ? _kept[at] : null;
      if (held != null && held.same(entries, start, end, density, finished, showThinking, span)) {
        keptTurns++;
        items.addAll(held.items);
      } else {
        visited += end - start;
        foldedTurns++;
        final turn = entries.sublist(start, end);
        final fresh = verbose
            ? <TranscriptItem>[EntryItem(entries[start], streaming: !finished)]
            : _foldTurn(turn, density, finished: finished, showThinking: showThinking, turns: turns);
        final (folded, covers) = _keepItems(held, turn, fresh);
        if (held != null && trackDropped) {
          for (final gone in held.items) {
            if (!folded.any((item) => identical(item, gone))) _dropped.add(gone);
          }
        }
        final made = _Folded([for (final entry in turn) _Seen.of(entry)], density, finished, showThinking, span, folded, covers);
        if (at < _kept.length) {
          _kept[at] = made;
        } else {
          _kept.add(made);
        }
        items.addAll(folded);
      }
      at++;
      start = end;
    }
    if (trackDropped) {
      for (var i = at; i < _kept.length; i++) {
        _dropped.addAll(_kept[i].items);
      }
    }
    if (_kept.length > at) _kept.removeRange(at, _kept.length);
    return items;
  }
}

/// The entries an item draws, in order.
Iterable<ChatEntryData> _entriesOf(TranscriptItem item) => switch (item) {
  EntryItem(:final entry) => [entry],
  BurstItem(:final calls) => calls,
  WorkItem(:final items) => items.expand(_entriesOf),
};

/// [fresh], the items of a turn folded again, with the items of [held], the turn as it was, wherever one of the old draws the
/// same entries, each as it was: the entries before the one that changed keep their items, and so their widgets. Gives the items to
/// use and, for each, the places in the turn of the entries it draws.
(List<TranscriptItem>, HashMap<TranscriptItem, List<int>>) _keepItems(_Folded? held, List<ChatEntryData> turn, List<TranscriptItem> fresh) {
  final places = HashMap<ChatEntryData, int>.identity();
  for (var i = 0; i < turn.length; i++) {
    places[turn[i]] = i;
  }
  final covers = HashMap<TranscriptItem, List<int>>.identity();
  // An entry given twice cannot be told by its place.
  final told = places.length == turn.length;
  List<int> coverOf(TranscriptItem item) => [for (final entry in _entriesOf(item)) told ? places[entry] ?? -1 : -1];
  if (held == null || !told) {
    for (final item in fresh) {
      covers[item] = coverOf(item);
    }
    return (fresh, covers);
  }
  final unchanged = [for (var i = 0; i < turn.length; i++) i < held.seen.length && held.seen[i].matches(turn[i])];
  bool same(TranscriptItem was, TranscriptItem now, List<int> cover) {
    final before = held.covers[was];
    if (before == null || before.length != cover.length) return false;
    for (var i = 0; i < cover.length; i++) {
      if (cover[i] < 0 || cover[i] != before[i] || !unchanged[cover[i]]) return false;
    }
    return switch ((was, now)) {
      (EntryItem a, EntryItem b) => a.streaming == b.streaming,
      (BurstItem(), BurstItem()) => true,
      (WorkItem a, WorkItem b) => a.duration == b.duration && a.turn == b.turn && a.running == b.running && a.items.length == b.items.length,
      _ => false,
    };
  }

  final out = <TranscriptItem>[];
  for (var i = 0; i < fresh.length; i++) {
    final cover = coverOf(fresh[i]);
    final kept = i < held.items.length && same(held.items[i], fresh[i], cover) ? held.items[i] : fresh[i];
    out.add(kept);
    covers[kept] = cover;
  }
  return (out, covers);
}

int? _turnIdIn(List<ChatEntryData> entries, int start, int end) {
  for (var i = start; i < end; i++) {
    if (_turnOfEntry(entries[i]) case final id?) return id;
  }
  return null;
}

int? _turnOfEntry(ChatEntryData entry) => switch (entry) {
  ModelEntry(:final message) => message.turn,
  ChatEntry(:final turn) => turn,
  _ => null,
};

/// One turn as the last fold left it.
final class _Folded {
  _Folded(this.seen, this.density, this.finished, this.showThinking, this.span, this.items, this.covers);

  final List<_Seen> seen;

  /// For each item, where in the turn the entries it draws are.
  final HashMap<TranscriptItem, List<int>> covers;
  final ChatDensity density;
  final bool finished, showThinking;
  final TurnSpan? span;
  final List<TranscriptItem> items;

  bool same(List<ChatEntryData> entries, int start, int end, ChatDensity density, bool finished, bool showThinking, TurnSpan? span) {
    if (seen.length != end - start || this.density != density || this.finished != finished || this.showThinking != showThinking) {
      return false;
    }
    final mine = this.span;
    if (mine != null || span != null) {
      if (mine == null || span == null || mine.id != span.id || mine.startedAt != span.startedAt || mine.endedAt != span.endedAt) {
        return false;
      }
    }
    for (var i = 0; i < seen.length; i++) {
      if (!seen[i].matches(entries[start + i])) return false;
    }
    return true;
  }
}

/// Whether [now] is the entry [was] was: the same object, or a [ModelEntry] made again over the same message, which is how a host
/// that draws a `ChatSession` makes its entries at each build.
bool _sameEntry(ChatEntryData? was, ChatEntryData now) =>
    identical(was, now) || (was is ModelEntry && now is ModelEntry && identical(was.message, now.message));

/// What a fold saw of one entry: its key and version when it has both, else the entry itself and what is read of it.
final class _Seen {
  _Seen._(this.entry, this.key, this.version, this.print);

  factory _Seen.of(ChatEntryData entry) {
    if (entry case VersionedEntry(:final key?, :final version?)) return _Seen._(null, key, version, null);
    return _Seen._(entry, null, null, _Print.of(entry));
  }

  final ChatEntryData? entry;
  final Object? key, version;
  final _Print? print;

  bool matches(ChatEntryData now) {
    final print = this.print;
    if (print == null) {
      return switch (now) {
        VersionedEntry(key: final nowKey?, version: final nowVersion?) => nowKey == key && nowVersion == version,
        _ => false,
      };
    }
    return _sameEntry(entry, now) && print.matches(now);
  }
}

/// What the package's own renderers and the fold read of an entry.
final class _Print {
  _Print._(this.role, this.text, this.at, this.turn, this.tool, this.toolRead, this.compaction, this.compactionRead);

  factory _Print.of(ChatEntryData entry) {
    final tool = entry.tool, compaction = entry.compaction;
    return _Print._(
      entry.role,
      entry.text,
      entry.at,
      _turnOfEntry(entry),
      tool,
      tool == null ? null : _ToolRead.of(tool),
      compaction,
      compaction == null ? null : (compaction.status, compaction.summary, compaction.error),
    );
  }

  final MessageRole role;
  final String text;
  final DateTime at;
  final int? turn;
  final ToolCall? tool;
  final _ToolRead? toolRead;
  final Compaction? compaction;
  final (CompactionStatus, String, String?)? compactionRead;

  bool matches(ChatEntryData now) {
    if (now.role != role || now.at != at || _turnOfEntry(now) != turn) return false;
    final text = now.text;
    if (!identical(text, this.text) && text != this.text) return false;
    final tool = now.tool;
    if (!identical(tool, this.tool) || (tool != null && !toolRead!.matches(tool))) return false;
    final compaction = now.compaction;
    if (!identical(compaction, this.compaction)) return false;
    if (compaction != null) {
      final read = compactionRead!;
      if (compaction.status != read.$1 || compaction.summary != read.$2 || compaction.error != read.$3) return false;
    }
    return true;
  }
}

/// A tool call as it was read: it is built up in place from its updates.
final class _ToolRead {
  _ToolRead._(this.title, this.kind, this.status, this.blocks, this.locations);

  factory _ToolRead.of(ToolCall tool) => _ToolRead._(tool.title, tool.kind, tool.status, List.of(tool.blocks), List.of(tool.locations));

  final String title;
  final String? kind;
  final ToolStatus status;
  final List<ToolBlock> blocks;
  final List<String> locations;

  bool matches(ToolCall tool) {
    if (tool.title != title || tool.kind != kind || tool.status != status) return false;
    final nowBlocks = tool.blocks;
    if (nowBlocks.length != blocks.length) return false;
    for (var i = 0; i < blocks.length; i++) {
      if (!identical(nowBlocks[i], blocks[i])) return false;
    }
    final nowLocations = tool.locations;
    if (nowLocations.length != locations.length) return false;
    for (var i = 0; i < locations.length; i++) {
      if (nowLocations[i] != locations[i]) return false;
    }
    return true;
  }
}
