// What a conversation says when it is copied: for the entries a selection reaches that are not drawn, and for all of them.
import 'dart:math' as math;

import 'package:caney/diff.dart' show DiffKind, TextDiff, compareTexts, readDiff;
import 'package:caney/markdown.dart' show plainMarkdown;
import 'package:coqui_acp_chat/coqui_acp_chat.dart';

import 'entry.dart';

/// A conversation's text in reading order, as Select all in a verbose [ChatTranscript] copies it, less the plan: each message
/// with who said it on the line before, "You" or [agentName], a blank line between entries, a tool call with what its card
/// shows (its commands' output from [terminals]), a thought and a summary with their words.
String conversationText(Iterable<ChatEntryData> entries, {String? agentName, Map<String, TerminalView> terminals = const {}}) => _apart([
  for (final entry in entries)
    if (copiedEntry(entry, terminals) case final text when text.isNotEmpty) [?copiedSpeaker(entry, agentName), text].join('\n'),
]);

/// Who said [entry]; null for what is no message.
String? copiedSpeaker(ChatEntryData entry, String? agentName) => switch (entry.role) {
  MessageRole.user => 'You',
  MessageRole.agent => agentName ?? 'Agent',
  _ => null,
};

/// The words of [entry] as a copy has them, without who said it.
String copiedEntry(ChatEntryData entry, Map<String, TerminalView> terminals) => switch (entry.role) {
  MessageRole.agent => plainMarkdown(entry.text),
  MessageRole.user || MessageRole.notice => entry.text,
  MessageRole.thought => _lines(['Thinking', entry.text]),
  MessageRole.tool => switch (entry.tool) {
    final tool? => _tool(tool, terminals),
    null => '',
  },
  MessageRole.compaction => switch (entry.compaction) {
    final compaction? => _lines([compactionLabel(compaction), compaction.summary]),
    null => '',
  },
};

/// The line over an item of a transcript. A turn's folded work is the agent's as a whole.
String? copiedHead(TranscriptItem item, String? agentName) => switch (item) {
  EntryItem(:final entry) => copiedSpeaker(entry, agentName),
  WorkItem() => agentName ?? 'Agent',
  BurstItem() => null,
};

/// The words of an item of a transcript: of a folded one, those of everything it opens into.
String copiedItem(TranscriptItem item, Map<String, TerminalView> terminals) => switch (item) {
  EntryItem(:final entry) => copiedEntry(entry, terminals),
  BurstItem(:final calls) => _apart([for (final call in calls) copiedEntry(call, terminals)]),
  WorkItem(:final items) => _apart([for (final each in items) copiedItem(each, terminals)]),
};

String copiedPlan(List<PlanEntry> plan) => _lines([
  'Plan: ${plan.where((entry) => entry.status == PlanStatus.done).length} of ${plan.length}',
  for (final entry in plan) entry.content,
]);

/// What is said of the agent making room in its context.
String compactionLabel(Compaction compaction) => switch (compaction.status) {
  CompactionStatus.running => 'Compacting the context…',
  CompactionStatus.done => 'Context compacted',
  CompactionStatus.failed => 'Compacting the context failed${compaction.error == null ? '' : ': ${compaction.error}'}',
  CompactionStatus.cancelled => 'Compacting the context was stopped',
};

String _apart(List<String> parts) => parts.where((part) => part.isNotEmpty).join('\n\n');

/// [parts] one under the other, each without the line ends it finishes with.
String _lines(Iterable<String> parts) =>
    parts.map((part) => part.replaceFirst(RegExp(r'[\r\n]+$'), '')).where((part) => part.isNotEmpty).join('\n');

/// A tool call as its card says it when open.
String _tool(ToolCall tool, Map<String, TerminalView> terminals) => _lines([
  tool.status == ToolStatus.stopped ? '${tool.title}\tstopped' : tool.title,
  ...tool.locations,
  for (final block in tool.blocks)
    ...switch (block) {
      ToolText(:final text) => [text],
      ToolDiff(:final path, :final oldText, :final newText) => [path, _diff(compareTexts(oldText ?? '', newText, limits: toolDiffLimits))],
      ToolPatch(:final text) => [_diff(readDiff(text, limits: toolDiffLimits))],
      ToolTerminal(:final terminalId) => _terminal(terminals[terminalId]),
    },
]);

List<String> _terminal(TerminalView? view) => [
  if (view?.command case final command?) '\$ $command',
  if (view != null) view.output,
  if (view?.exitCode case final code? when code != 0) 'exit $code',
];

/// The lines of a change as `DiffView` shows them at first: what changed with three unchanged lines at each side, without
/// signs or numbers.
String _diff(TextDiff diff) {
  const context = 3;
  final lines = diff.lines;
  final near = List.filled(lines.length, false);
  for (var at = 0; at < lines.length; at++) {
    if (lines[at].kind != DiffKind.added && lines[at].kind != DiffKind.removed) continue;
    near.fillRange(math.max(0, at - context), math.min(lines.length, at + context + 1), true);
  }
  return [
    for (var at = 0; at < lines.length; at++)
      if (lines[at].kind == DiffKind.file || near[at] && lines[at].kind != DiffKind.gap) lines[at].text,
  ].join('\n');
}
