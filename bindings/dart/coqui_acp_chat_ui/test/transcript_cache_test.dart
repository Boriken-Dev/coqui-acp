// What a streamed update makes a transcript draw again: the entry that changed, and nothing else, unless the host's renderers or
// terminals are other objects than they were.

import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:flutter/widgets.dart' show RepaintBoundary;
import 'package:flutter_test/flutter_test.dart';

import 'fixtures.dart';
import 'transcript_test.dart' show transcript;

/// How many times each entry's text was drawn, by a renderer that draws nothing itself.
final class Drawn {
  final counts = <String, int>{};

  int get total => counts.values.fold(0, (a, b) => a + b);

  List<String> get texts => (counts.keys.toList()..sort());

  void clear() => counts.clear();

  ChatRenderers get renderers => ChatRenderers(
    entry: [
      (context, entry) {
        counts[entry.text] = (counts[entry.text] ?? 0) + 1;
        return null;
      },
    ],
  );
}

/// A conversation of [turns] turns, each a person's message and an answer. [versioned] gives every entry a key and a version.
List<ChatEntry> conversation(int turns, {bool versioned = false, Map<int, int> versions = const {}}) => [
  for (var i = 0; i < turns; i++) ...[
    ChatEntry(MessageRole.user, 'q$i', at: t0.add(Duration(seconds: 2 * i)), key: versioned ? 'q$i' : null, version: versioned ? 0 : null),
    ChatEntry(
      MessageRole.agent,
      'a$i${'+' * (versions[i] ?? 0)}',
      at: t0.add(Duration(seconds: 2 * i + 1)),
      key: versioned ? 'a$i' : null,
      version: versioned ? (versions[i] ?? 0) : null,
    ),
  ],
];

void main() {
  group('the same renderers', () {
    testWidgets('draw again only the entry that changed', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      final first = conversation(4);
      await tester.pumpWidget(transcript(first, renderers: renderers));
      expect(drawn.total, 8, reason: 'everything is drawn the first time');
      drawn.clear();

      // The last answer grows into a new entry; the others are the objects they were.
      final grown = [...first.sublist(0, 7), ChatEntry(MessageRole.agent, 'a3+', at: first.last.at)];
      await tester.pumpWidget(transcript(grown, renderers: renderers));
      expect(drawn.texts, ['a3+']);
      expect(drawn.total, 1);
      expect(find.text('a3+', findRichText: true), findsOneWidget);
      expect(find.text('a0', findRichText: true), findsOneWidget);
    });

    testWidgets('draw nothing again when nothing changed', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      final entries = conversation(3);
      await tester.pumpWidget(transcript(entries, renderers: renderers));
      drawn.clear();
      await tester.pumpWidget(transcript(entries, renderers: renderers));
      expect(drawn.total, 0);
    });

    testWidgets('see a message that grows in place', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      final entries = [user('go', 0), _Growing(t0.add(const Duration(seconds: 1)), 'one')];
      await tester.pumpWidget(transcript(entries, renderers: renderers));
      expect(find.text('one', findRichText: true), findsOneWidget);
      drawn.clear();
      (entries.last as _Growing).text = 'one two';
      await tester.pumpWidget(transcript(entries, renderers: renderers));
      expect(find.text('one two', findRichText: true), findsOneWidget);
      expect(drawn.total, 1);
    });

    testWidgets('see a tool call that finishes in place', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      final call = tool('t', kind: 'execute', title: 'cargo test', status: 'in_progress');
      final entries = [user('go', 0), toolEntry(call, 1)];
      await tester.pumpWidget(transcript(entries, renderers: renderers, working: true));
      expect(find.byTooltip('running'), findsOneWidget);
      call.apply({'sessionUpdate': 'tool_call_update', 'toolCallId': 't', 'status': 'failed'}, limits);
      await tester.pumpWidget(transcript(entries, renderers: renderers, working: true));
      expect(find.byTooltip('failed'), findsOneWidget);
      expect(find.byTooltip('running'), findsNothing);
    });
  });

  testWidgets('each item is drawn in a layer of its own', (tester) async {
    await tester.pumpWidget(transcript(conversation(3)));
    final views = find.byType(TranscriptItemView);
    expect(views, findsNWidgets(6));
    for (final view in views.evaluate()) {
      expect(find.ancestor(of: find.byWidget(view.widget), matching: find.byType(RepaintBoundary)), findsWidgets);
    }
  });

  group('new renderers at every build', () {
    testWidgets('have every item drawn again, as before', (tester) async {
      final drawn = Drawn();
      final first = conversation(4);
      await tester.pumpWidget(transcript(first, renderers: drawn.renderers));
      drawn.clear();
      await tester.pumpWidget(transcript(first, renderers: drawn.renderers));
      expect(drawn.total, 8);
    });
  });

  group('entries with a key and a version', () {
    testWidgets('are drawn again only when their version changes, whatever object they are', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      await tester.pumpWidget(transcript(conversation(4, versioned: true), renderers: renderers));
      drawn.clear();

      // Every entry is a new object; the last answer is at its next version.
      await tester.pumpWidget(transcript(conversation(4, versioned: true, versions: {3: 1}), renderers: renderers));
      expect(drawn.texts, ['a3+']);
      expect(find.text('a3+', findRichText: true), findsOneWidget);
      expect(find.text('a3', findRichText: true), findsNothing);
      drawn.clear();

      await tester.pumpWidget(transcript(conversation(4, versioned: true, versions: {3: 1}), renderers: renderers));
      expect(drawn.total, 0);
    });

    testWidgets('without them, new objects are drawn again in full', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      await tester.pumpWidget(transcript(conversation(4), renderers: renderers));
      drawn.clear();
      await tester.pumpWidget(transcript(conversation(4), renderers: renderers));
      expect(drawn.total, 8);
    });

    testWidgets('that share a key are told apart by their places and versions', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      List<ChatEntry> pair(String first, int firstVersion, String second, int secondVersion) => [
        ChatEntry(MessageRole.user, 'q0', at: t0, key: 'q0', version: 0),
        ChatEntry(MessageRole.agent, first, at: t0, key: 'dup', version: firstVersion),
        ChatEntry(MessageRole.user, 'q1', at: t0, key: 'q1', version: 0),
        ChatEntry(MessageRole.agent, second, at: t0, key: 'dup', version: secondVersion),
      ];
      await tester.pumpWidget(transcript(pair('one', 1, 'two', 2), renderers: renderers));
      expect(find.text('one', findRichText: true), findsOneWidget);
      expect(find.text('two', findRichText: true), findsOneWidget);
      drawn.clear();

      // The second moves up in version only: the first keeps what it drew.
      await tester.pumpWidget(transcript(pair('one', 1, 'two!', 3), renderers: renderers));
      expect(drawn.texts, ['two!']);
      expect(find.text('one', findRichText: true), findsOneWidget);
      expect(find.text('two!', findRichText: true), findsOneWidget);
      expect(find.text('two', findRichText: true), findsNothing);
    });

    testWidgets('that moved are drawn where they are now', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      ChatEntry user0(String text) => ChatEntry(MessageRole.user, text, at: t0, key: text, version: 0);
      ChatEntry answer(String text) => ChatEntry(MessageRole.agent, 'answer $text', at: t0, key: 'answer $text', version: 0);
      await tester.pumpWidget(transcript([user0('a'), answer('a'), user0('b'), answer('b'), user0('c'), answer('c')], renderers: renderers));
      drawn.clear();

      // A turn is put in before b and c, which keep their keys and versions at other places.
      await tester.pumpWidget(transcript([user0('a'), answer('a'), user0('x'), answer('x'), user0('b'), answer('b')], renderers: renderers));
      final order = [for (final text in ['answer a', 'answer x', 'answer b']) tester.getTopLeft(find.text(text, findRichText: true)).dy];
      expect([...order]..sort(), order, reason: 'in the order they are given');
      expect(find.text('answer c', findRichText: true), findsNothing);
      expect(drawn.counts.keys, containsAll(['x', 'answer x']));
    });
  });

  group('what a transcript keeps', () {
    testWidgets('is the size of the conversation, however many times it is built', (tester) async {
      final drawn = Drawn();
      final renderers = drawn.renderers;
      for (final versioned in [false, true]) {
        var size = -1;
        for (var build = 0; build < 1000; build++) {
          await tester.pumpWidget(transcript(conversation(5, versioned: versioned, versions: {4: build ~/ 100}), renderers: renderers));
          final state = tester.state<ChatTranscriptState>(find.byType(ChatTranscript));
          if (build == 20) size = state.fold.heldEntries + state.keptViews;
          if (build > 20) expect(state.fold.heldEntries + state.keptViews, size, reason: 'build $build, versioned $versioned');
        }
        final state = tester.state<ChatTranscriptState>(find.byType(ChatTranscript));
        expect(state.fold.heldEntries, 10);
        expect(state.fold.heldTurns, 5);
        expect(state.keptViews, lessThanOrEqualTo(10));
      }
    });
  });

  group('the terminals', () {
    ChatEntry running() => toolEntry(tool('t', kind: 'execute', title: 'ls', status: 'failed', content: [{'type': 'terminal', 'terminalId': 'term'}]), 1);

    testWidgets('are seen when a host gives a new map for the terminal that joined', (tester) async {
      final renderers = ChatRenderers.none;
      final entries = [user('go', 0), running()];
      await tester.pumpWidget(transcript(entries, renderers: renderers));
      expect(find.text(r'$ ls'), findsNothing);

      final view = TerminalView(limits)..apply({'sessionUpdate': 'terminal_update', 'command': 'ls', 'output': {'data': 'YS50eHQK'}}, limits);
      await tester.pumpWidget(transcript(entries, renderers: renderers, terminals: {'term': view}));
      expect(find.text(r'$ ls'), findsOneWidget);
    });

    testWidgets('that join a map changed in place are not seen until the map is another object', (tester) async {
      final entries = [user('go', 0), running()];
      final map = <String, TerminalView>{};
      await tester.pumpWidget(transcript(entries, terminals: map));
      map['term'] = TerminalView(limits)..apply({'sessionUpdate': 'terminal_update', 'command': 'ls'}, limits);
      await tester.pumpWidget(transcript(entries, terminals: map));
      expect(find.text(r'$ ls'), findsNothing, reason: 'the same map tells nobody');
      await tester.pumpWidget(transcript(entries, terminals: Map.of(map)));
      expect(find.text(r'$ ls'), findsOneWidget);
    });
  });
}

/// An entry of a host that changes its text in place, and says so with nothing else.
final class _Growing implements ChatEntryData {
  _Growing(this.at, this.text);

  @override
  final DateTime at;
  @override
  String text;
  @override
  MessageRole get role => MessageRole.agent;
  @override
  ToolCall? get tool => null;
  @override
  Compaction? get compaction => null;
}
