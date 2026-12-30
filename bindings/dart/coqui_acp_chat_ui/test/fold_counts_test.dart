// What a streamed message costs a long conversation: 500 entries and 100 updates of the last message, with the host's entries kept,
// made again with a key and a version, and made again with neither, there also with four times the entries.

import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:flutter/widgets.dart' show SizedBox;
import 'package:flutter_test/flutter_test.dart';

import 'fixtures.dart';
import 'transcript_test.dart' show transcript;

/// An entry of a host that keeps its entries and grows the last one in place.
final class _Kept implements ChatEntryData {
  _Kept(this.text, this.at);

  @override
  String text;
  @override
  final DateTime at;
  @override
  MessageRole get role => MessageRole.agent;
  @override
  ToolCall? get tool => null;
  @override
  Compaction? get compaction => null;
}

/// [turns] turns of a question, a thought, two tool calls and an answer.
List<ChatEntry> history({required bool keyed, int turns = 100}) {
  ChatEntry entry(MessageRole role, String text, DateTime at, String key, {ToolCall? tool}) =>
      ChatEntry(role, text, at: at, tool: tool, key: keyed ? key : null, version: keyed ? 0 : null);
  return [
    for (var i = 0; i < turns; i++) ...[
      entry(MessageRole.user, 'question $i', t0.add(Duration(seconds: 10 * i)), 'u$i'),
      entry(MessageRole.thought, 'thinking $i', t0.add(Duration(seconds: 10 * i + 1)), 't$i'),
      entry(MessageRole.tool, 'a$i', t0.add(Duration(seconds: 10 * i + 2)), 'a$i', tool: tool('a$i', kind: 'read', title: 'read $i')),
      entry(MessageRole.tool, 'b$i', t0.add(Duration(seconds: 10 * i + 3)), 'b$i', tool: tool('b$i', kind: 'edit', title: 'edit $i')),
      entry(MessageRole.agent, 'answer $i', t0.add(Duration(seconds: 10 * i + 4)), 'r$i'),
    ],
  ];
}

void main() {
  final last = t0.add(const Duration(days: 1));

  Future<({int draws, int visited, int folded, int kept, int held})> stream(WidgetTester tester, List<ChatEntryData> Function(int update) entries) async {
    var draws = 0;
    final renderers = ChatRenderers(
      entry: [
        (context, entry) {
          draws++;
          return null;
        },
      ],
    );
    await tester.pumpWidget(transcript(entries(0), renderers: renderers, working: true));
    final fold = tester.state<ChatTranscriptState>(find.byType(ChatTranscript)).fold;
    // The list opens at a guess of where its end is and moves to it over some frames; what is counted is what comes after.
    for (var update = 1; update <= 5; update++) {
      await tester.pumpWidget(transcript(entries(update), renderers: renderers, working: true));
      await tester.pump(const Duration(seconds: 1));
    }
    expect(find.textContaining('streaming', findRichText: true).hitTestable(), findsOneWidget, reason: 'the end of the conversation is on the screen');
    final (drawn, visited, folded, kept) = (draws, fold.visited, fold.foldedTurns, fold.keptTurns);
    for (var update = 6; update <= 105; update++) {
      await tester.pumpWidget(transcript(entries(update), renderers: renderers, working: true));
    }
    return (
      draws: draws - drawn,
      visited: fold.visited - visited,
      folded: fold.foldedTurns - folded,
      kept: fold.keptTurns - kept,
      held: fold.heldEntries,
    );
  }

  testWidgets('with entries kept: one turn is folded and one entry drawn at each update', (tester) async {
    final past = history(keyed: false);
    final said = _Kept('streaming', last);
    final ask = ChatEntry(MessageRole.user, 'ask', at: last.subtract(const Duration(seconds: 1)));
    final result = await stream(tester, (update) {
      said.text = '${said.text} word$update';
      return [...past, ask, said];
    });
    expect(result.draws, 100);
    expect(result.visited, 200, reason: 'the last turn, 2 entries, 100 times');
    expect((result.folded, result.kept), (100, 100 * 100));
    expect(result.held, 502);
  });

  testWidgets('with new entries that carry a key and a version: the same', (tester) async {
    final result = await stream(tester, (update) => [
      ...history(keyed: true),
      ChatEntry(MessageRole.user, 'ask', at: last.subtract(const Duration(seconds: 1)), key: 'ask', version: 0),
      ChatEntry(MessageRole.agent, 'streaming ${List.generate(update, (i) => 'word$i').join(' ')}', at: last, key: 'last', version: update),
    ]);
    expect(result.draws, 100);
    expect(result.visited, 200);
    expect((result.folded, result.kept), (100, 100 * 100));
    expect(result.held, 502);
  });

  testWidgets('with new entries that carry neither: everything is folded again, and drawn as little however long the history', (tester) async {
    Future<({int draws, int visited, int folded, int kept, int held})> after(int turns) => stream(tester, (update) => [
      ...history(keyed: false, turns: turns),
      ChatEntry(MessageRole.user, 'ask', at: last.subtract(const Duration(seconds: 1))),
      ChatEntry(MessageRole.agent, 'streaming ${List.generate(update, (i) => 'word$i').join(' ')}', at: last),
    ]);
    final result = await after(100);
    expect(result.visited, 100 * 502);
    expect((result.folded, result.kept), (100 * 101, 0));
    expect(result.held, 502, reason: 'and what is kept does not grow');

    await tester.pumpWidget(const SizedBox());
    final longer = await after(400);
    expect(longer.visited, 100 * 2002);
    // How many that is depends on how far off the screen Flutter's lists build, which its versions differ in.
    expect(longer.draws, result.draws, reason: 'only the end of the list is built, and so drawn');
  });
}
