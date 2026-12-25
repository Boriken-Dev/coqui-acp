import 'package:coqui_acp_chat/coqui_acp_chat.dart';

/// One entry of a conversation as the widgets read it. A [ChatMessage] of `coqui_acp_chat` is one through [ModelEntry]; an app
/// that keeps its own entries implements this.
abstract interface class ChatEntryData {
  MessageRole get role;
  String get text;
  DateTime get at;

  /// The tool call, for [MessageRole.tool].
  ToolCall? get tool;

  /// The compaction, for [MessageRole.compaction].
  Compaction? get compaction;
}

/// An entry that says which one it is and which state it is in, so that a transcript can tell an entry it has drawn from one that
/// changed without comparing what is in it, whatever object the host made it into this time.
///
/// Both are optional: an entry whose [key] or [version] is null is compared by identity and by what the package's own renderers
/// read of it. With both, two entries are the same when their keys are equal and their versions are equal, and the transcript
/// keeps what it drew of the first for the second.
///
/// **Whatever changes how the entry looks changes its [version]**: its text, its tool call's title, status or content, a
/// compaction's summary, and anything else a `ChatRenderers.entry` renderer of the host reads of it. A version that does not
/// change while the entry does shows the old one. A [key] names one entry of the conversation; two entries that share one are
/// told apart by their places and their versions, never merged.
abstract interface class VersionedEntry {
  /// What names this entry across builds (a message id, a record's id); equal for the same entry whatever object holds it.
  Object? get key;

  /// What the entry is now: a count of its changes, its text's length when the text only grows, a revision. Compared with `==`.
  Object? get version;
}

/// A plain [ChatEntryData]. With a [key] and a [version] it is also a [VersionedEntry].
final class ChatEntry implements ChatEntryData, VersionedEntry {
  const ChatEntry(this.role, this.text, {required this.at, this.tool, this.compaction, this.turn, this.key, this.version});

  @override
  final MessageRole role;
  @override
  final String text;
  @override
  final DateTime at;
  @override
  final ToolCall? tool;
  @override
  final Compaction? compaction;

  /// The [TurnSpan.id] of the turn this belongs to, when the host knows it.
  final int? turn;

  @override
  final Object? key;
  @override
  final Object? version;
}

/// A [ChatMessage] of the model, read as an entry.
final class ModelEntry implements ChatEntryData {
  const ModelEntry(this.message);

  final ChatMessage message;

  @override
  MessageRole get role => message.role;
  @override
  String get text => message.text;
  @override
  DateTime get at => message.at;
  @override
  ToolCall? get tool => message.tool;
  @override
  Compaction? get compaction => message.compaction;
}

/// What a transcript lays out: an entry as it is, a burst of finished tool calls folded into one line, or the work of a finished
/// turn folded into one.
sealed class TranscriptItem {
  const TranscriptItem();
}

/// One entry, drawn by what it is.
final class EntryItem extends TranscriptItem {
  const EntryItem(this.entry, {this.streaming = false});
  final ChatEntryData entry;
  final bool streaming;
}

/// Tool calls that finished and went well, one after another, drawn as a single line that opens into their cards.
final class BurstItem extends TranscriptItem {
  const BurstItem(this.calls);

  /// At least one entry, each with a [ChatEntryData.tool].
  final List<ChatEntryData> calls;

  List<ToolCall> get tools => [for (final call in calls) call.tool!];
}

/// The work of a turn that ended: its tool calls, thoughts and what the agent said between them, drawn as one line that opens.
final class WorkItem extends TranscriptItem {
  const WorkItem(this.items, this.duration, {this.turn, this.running = false});

  final List<TranscriptItem> items;

  /// How long the turn ran, from when it started to when it ended; with no turn to say, from the person's message to the last
  /// piece of work. Zero while [running].
  final Duration duration;

  /// The id of the turn, when known; the line keeps its open or closed state across the turn's end by it.
  final int? turn;

  /// Whether the turn is still going, so that this is its work so far.
  final bool running;

  /// The tool calls inside, in order.
  List<ToolCall> get tools => [
    for (final item in items)
      ...switch (item) {
        EntryItem(:final entry) => [?entry.tool],
        BurstItem() => item.tools,
        WorkItem() => item.tools,
      },
  ];
}

/// When a turn of the conversation started and ended, from `ChatTurn`; [ChatTranscript.turns] and [foldTranscript] read it.
final class TurnSpan {
  const TurnSpan({required this.id, required this.startedAt, this.endedAt});

  /// A `ChatTurn` of the model as a span.
  TurnSpan.of(ChatTurn turn) : this(id: turn.id, startedAt: turn.startedAt, endedAt: turn.endedAt);

  final int id;
  final DateTime startedAt;

  /// Null while the turn runs.
  final DateTime? endedAt;
}
