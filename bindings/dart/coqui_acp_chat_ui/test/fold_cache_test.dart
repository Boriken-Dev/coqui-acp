// TranscriptFold: what it folds again after a change, what it hands out the same, and how much it keeps.

import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:flutter_test/flutter_test.dart';

import 'fixtures.dart';

List<TranscriptItem> run(TranscriptFold fold, List<ChatEntryData> entries, {ChatDensity density = ChatDensity.normal, bool working = false, List<TurnSpan> turns = const []}) =>
    fold.fold(entries, density: density, working: working, turns: turns);

/// What a fold lays out, as the words of its items, to compare it with [foldTranscript]'s.
String shape(List<TranscriptItem> items) => [
  for (final item in items)
    switch (item) {
      EntryItem(:final entry, :final streaming) => '${entry.role.name}:${entry.text}${streaming ? '~' : ''}',
      BurstItem(:final calls) => 'burst[${calls.map((c) => c.text).join(',')}]',
      WorkItem(:final items, :final duration, :final running) => 'work(${duration.inSeconds}${running ? ' running' : ''})[${shape(items)}]',
    },
].join(' | ');

/// A host's entry that changes in place.
final class Mutable implements ChatEntryData {
  Mutable(this.role, this.text, this.at, {this.tool});

  @override
  final MessageRole role;
  @override
  String text;
  @override
  final DateTime at;
  @override
  final ToolCall? tool;
  @override
  Compaction? get compaction => null;
}

/// A host's entry that tells its key and version, and has fields of its own a renderer of the host reads.
final class Keyed implements ChatEntryData, VersionedEntry {
  Keyed(this.role, this.text, this.at, {this.key, this.version});

  @override
  final MessageRole role;
  @override
  final String text;
  @override
  final DateTime at;
  @override
  final Object? key, version;
  @override
  ToolCall? get tool => null;
  @override
  Compaction? get compaction => null;
}

void main() {
  group('a turn that did not change', () {
    test('is not folded again, and its items are the ones handed out before', () {
      final fold = TranscriptFold(trackDropped: true);
      final entries = worked();
      final first = run(fold, entries);
      expect((fold.foldedTurns, fold.keptTurns), (1, 0));
      final second = run(fold, entries);
      expect((fold.foldedTurns, fold.keptTurns), (1, 1));
      expect(second.length, first.length);
      for (var i = 0; i < first.length; i++) {
        expect(identical(first[i], second[i]), isTrue, reason: 'item $i');
      }
      expect(fold.takeDropped(), isEmpty);
    });

    test('gives what foldTranscript gives, at every density and as it works', () {
      for (final density in ChatDensity.values) {
        for (final working in [false, true]) {
          final entries = [...worked(), user('more', 100), thought('hm', 101), toolEntry(tool('t3', kind: 'read', status: 'in_progress'), 102)];
          final fold = TranscriptFold(trackDropped: true);
          expect(shape(run(fold, entries, density: density, working: working)), shape(foldTranscript(entries, density: density, working: working)), reason: '$density $working');
          expect(shape(run(fold, entries, density: density, working: working)), shape(foldTranscript(entries, density: density, working: working)));
        }
      }
    });
  });

  group('after a change', () {
    List<ChatEntry> turns() => [user('one', 0), agent('a', 1), user('two', 2), agent('b', 3), user('three', 4), agent('c', 5)];

    test('only the turns from the first one that changed are folded again, and those before it are kept', () {
      final fold = TranscriptFold(trackDropped: true);
      final entries = turns();
      final first = run(fold, entries);
      final grown = [...entries.sublist(0, 5), agent('c!', 5)];
      final second = run(fold, grown);
      expect(fold.foldedTurns, 3 + 1);
      expect(fold.keptTurns, 2);
      expect(fold.visited, 6 + 2);
      expect(identical(first[0], second[0]), isTrue);
      expect(identical(first[3], second[3]), isTrue);
      expect(identical(first[5], second[5]), isFalse);
      expect(shape(second), shape(foldTranscript(grown, density: ChatDensity.normal)));
    });

    test('inside a turn, the entries before the one that changed keep their items', () {
      final fold = TranscriptFold(trackDropped: true);
      final entries = [user('a long message', 0), agent('first', 1), agent('second', 2)];
      final first = run(fold, entries);
      final second = run(fold, [...entries.sublist(0, 2), agent('second one', 2)]);
      expect(identical(first[0], second[0]), isTrue);
      expect(identical(first[1], second[1]), isTrue);
      expect(identical(first[2], second[2]), isFalse);
      expect(fold.takeDropped(), [first[2]]);
    });

    test('a burst of tool calls before the entry that changed keeps its item, and so does a finished turn\'s work', () {
      final fold = TranscriptFold(trackDropped: true);
      final calls = [user('go', 0), toolEntry(tool('a', kind: 'read'), 1), toolEntry(tool('b', kind: 'edit'), 2)];
      final first = run(fold, [...calls, agent('one', 3)], density: ChatDensity.thinking);
      final second = run(fold, [...calls, agent('one two', 3)], density: ChatDensity.thinking);
      expect(first.map((i) => i.runtimeType), [EntryItem, BurstItem, EntryItem]);
      expect(identical(first[1], second[1]), isTrue);
      expect(identical(first[2], second[2]), isFalse);

      final worked = [...calls, agent('done', 3)];
      final before = run(fold, worked);
      final after = run(fold, [...calls, agent('done!', 3)]);
      expect(before[1], isA<WorkItem>());
      expect(identical(before[1], after[1]), isTrue, reason: 'the work is what it was');
      expect(identical(before[2], after[2]), isFalse);
    });

    test('at verbose each entry is its own, and only the one that changed is folded again', () {
      final fold = TranscriptFold(trackDropped: true);
      final entries = [user('a', 0), agent('b', 1), thought('c', 2)];
      run(fold, entries, density: ChatDensity.verbose, working: true);
      expect(fold.foldedTurns, 3);
      run(fold, [...entries.sublist(0, 2), thought('c!', 2)], density: ChatDensity.verbose, working: true);
      expect(fold.foldedTurns, 4);
      expect(shape(run(fold, entries, density: ChatDensity.verbose, working: true)), 'user:a | agent:b | thought:c~');
    });

    test('a turn is folded again when it stops being the one running, and when the density changes', () {
      final fold = TranscriptFold(trackDropped: true);
      final entries = [user('go', 0), toolEntry(tool('t', kind: 'read'), 1), agent('done', 2)];
      run(fold, entries, working: true);
      run(fold, entries, working: true);
      expect(fold.foldedTurns, 1);
      run(fold, entries);
      expect(fold.foldedTurns, 2);
      run(fold, entries, density: ChatDensity.thinking);
      expect(fold.foldedTurns, 3);
      run(fold, entries, density: ChatDensity.verbose);
      expect(fold.foldedTurns, 6, reason: 'each entry is a unit of its own');
    });

    test('a turn is folded again when its span changes, and not when another turn\'s does', () {
      final fold = TranscriptFold(trackDropped: true);
      final entries = [
        ChatEntry(MessageRole.user, 'one', at: t0, turn: 1),
        toolEntry(tool('t', kind: 'read'), 1),
        ChatEntry(MessageRole.agent, 'done', at: t0.add(const Duration(seconds: 2)), turn: 1),
        ChatEntry(MessageRole.user, 'two', at: t0.add(const Duration(seconds: 3)), turn: 2),
      ];
      List<TurnSpan> spans(int seconds) => [
        TurnSpan(id: 1, startedAt: t0, endedAt: t0.add(Duration(seconds: seconds))),
        TurnSpan(id: 2, startedAt: t0.add(const Duration(seconds: 3))),
      ];
      run(fold, entries, turns: spans(9));
      run(fold, entries, turns: spans(9));
      expect(fold.foldedTurns, 2);
      final items = run(fold, entries, turns: spans(30));
      expect(fold.foldedTurns, 3, reason: 'the first turn alone');
      expect(shape(items), contains('work(30)'));
    });

    test('an entry changed in place is seen: its text, its tool call and its status', () {
      final fold = TranscriptFold(trackDropped: true);
      final call = tool('t', kind: 'execute', title: 'cargo test', status: 'in_progress');
      final said = Mutable(MessageRole.agent, 'one', t0.add(const Duration(seconds: 2)));
      final entries = <ChatEntryData>[user('go', 0), toolEntry(call, 1), said];
      run(fold, entries, working: true);
      expect(fold.foldedTurns, 1);
      run(fold, entries, working: true);
      expect(fold.foldedTurns, 1);
      said.text = 'one two';
      run(fold, entries, working: true);
      expect(fold.foldedTurns, 2, reason: 'the text grew');
      call.apply({'sessionUpdate': 'tool_call_update', 'toolCallId': 't', 'status': 'completed'}, limits);
      run(fold, entries, working: true);
      expect(fold.foldedTurns, 3, reason: 'the call finished');
      call.apply({'sessionUpdate': 'tool_call_content_chunk', 'toolCallId': 't', 'content': {'type': 'content', 'content': {'type': 'text', 'text': 'ok'}}}, limits);
      run(fold, entries, working: true);
      expect(fold.foldedTurns, 4, reason: 'the call has a block more');
      call.apply({'sessionUpdate': 'tool_call_update', 'toolCallId': 't', 'title': 'cargo test --all'}, limits);
      run(fold, entries, working: true);
      expect(fold.foldedTurns, 5, reason: 'the call has another title');
      run(fold, entries, working: true);
      expect(fold.foldedTurns, 5);
    });
  });

  group('entries of a session', () {
    ChatMessage? said;
    ChatSession session() {
      final session = ChatSession(id: 'one', sessionId: 's1');
      session.addMessage(MessageRole.user, 'ask');
      session.apply(AcpSessionUpdate('s1', {'sessionUpdate': 'agent_message_chunk', 'messageId': 'a', 'content': {'type': 'text', 'text': 'Hel'}}));
      said = session.messages.last;
      return session;
    }

    List<ChatEntryData> wrapped(ChatSession session) => [for (final message in session.messages) ModelEntry(message)];

    test('made again over the same messages are the same entries, until a message grows', () {
      final fold = TranscriptFold(trackDropped: true);
      final chat = session();
      final first = run(fold, wrapped(chat));
      final again = run(fold, wrapped(chat));
      expect((fold.foldedTurns, fold.keptTurns), (1, 1), reason: 'new ModelEntry objects, the same messages');
      expect(identical(first[1], again[1]), isTrue);

      chat.apply(AcpSessionUpdate('s1', {'sessionUpdate': 'agent_message_chunk', 'messageId': 'a', 'content': {'type': 'text', 'text': 'lo'}}));
      final grown = run(fold, wrapped(chat));
      expect(said!.text, 'Hello');
      expect(fold.foldedTurns, 2);
      expect(shape(grown), 'user:ask | agent:Hello');
      expect(identical(first[0], grown[0]), isTrue, reason: 'the person\'s message, before it, is kept');
    });
  });

  group('entries with a key and a version', () {
    List<ChatEntryData> make(int version, {String text = 'a'}) => [
      Keyed(MessageRole.user, 'q', t0, key: 'q', version: 0),
      Keyed(MessageRole.agent, text, t0, key: 'a', version: version),
    ];

    test('are the same entries whatever objects they are, and different when the version is', () {
      final fold = TranscriptFold(trackDropped: true);
      final first = run(fold, make(1));
      final again = run(fold, make(1, text: 'the text of an entry whose version did not move is not read'));
      expect(fold.foldedTurns, 1);
      expect(identical(first[1], again[1]), isTrue);
      final next = run(fold, make(2, text: 'now'));
      expect(fold.foldedTurns, 2);
      expect(shape(next), contains('agent:now'));
    });

    test('with a key alone, or a version alone, are compared as entries without either', () {
      final fold = TranscriptFold(trackDropped: true);
      List<ChatEntryData> half(Object? key, Object? version) => [user('q', 0), Keyed(MessageRole.agent, 'a', t0, key: key, version: version)];
      run(fold, half('k', null));
      run(fold, half('k', null));
      expect(fold.foldedTurns, 2, reason: 'a new object each time, and no version to say it is the same');
      run(fold, half(null, 1));
      run(fold, half(null, 1));
      expect(fold.foldedTurns, 4);
    });

    test('that give one key twice are told apart by their places', () {
      final fold = TranscriptFold(trackDropped: true);
      List<ChatEntryData> pair(int first, int second) => [
        Keyed(MessageRole.user, 'q', t0, key: 'x', version: first),
        Keyed(MessageRole.agent, 'v$first', t0, key: 'x', version: first),
        Keyed(MessageRole.user, 'q', t0, key: 'x', version: second),
        Keyed(MessageRole.agent, 'v$second', t0, key: 'x', version: second),
      ];
      run(fold, pair(1, 2));
      run(fold, pair(1, 2));
      expect((fold.foldedTurns, fold.keptTurns), (2, 2));
      run(fold, pair(1, 3));
      expect((fold.foldedTurns, fold.keptTurns), (3, 3), reason: 'the second turn alone');
      final swapped = run(fold, pair(3, 1));
      expect(shape(swapped), 'user:q | agent:v3 | user:q | agent:v1');
    });

    test('that moved are folded where they are now', () {
      final fold = TranscriptFold(trackDropped: true);
      Keyed one(String key) => Keyed(MessageRole.user, key, t0, key: key, version: 0);
      Keyed said(String key) => Keyed(MessageRole.agent, 'a$key', t0, key: 'a$key', version: 0);
      run(fold, [one('a'), said('a'), one('b'), said('b'), one('c'), said('c')]);
      final moved = run(fold, [one('a'), said('a'), one('x'), said('x'), one('b'), said('b'), one('c'), said('c')]);
      expect(shape(moved), 'user:a | agent:aa | user:x | agent:ax | user:b | agent:ab | user:c | agent:ac');
      final removed = run(fold, [one('a'), said('a'), one('c'), said('c')]);
      expect(shape(removed), 'user:a | agent:aa | user:c | agent:ac');
      expect(fold.heldTurns, 2);
    });

    test('can leave a plain one at the same place, and the other way', () {
      final fold = TranscriptFold(trackDropped: true);
      final asked = user('q', 0), plain = agent('a', 1);
      run(fold, [asked, plain]);
      run(fold, [asked, Keyed(MessageRole.agent, 'a', t0, key: 'a', version: 1)]);
      expect(fold.foldedTurns, 2);
      run(fold, [asked, plain]);
      expect(fold.foldedTurns, 3);
    });
  });

  group('what it keeps', () {
    test('is bounded by the conversation, however many times it is built with new objects', () {
      for (final versioned in [false, true]) {
        final fold = TranscriptFold(trackDropped: true);
        var dropped = 0;
        for (var build = 0; build < 1000; build++) {
          final entries = [
            for (var i = 0; i < 40; i++)
              if (i.isEven)
                ChatEntry(MessageRole.user, 'q$i', at: t0, key: versioned ? 'q$i' : null, version: versioned ? 0 : null)
              else
                ChatEntry(MessageRole.agent, 'a$i${build ~/ 10}', at: t0, key: versioned ? 'a$i' : null, version: versioned ? build ~/ 10 : null),
          ];
          run(fold, entries);
          dropped += fold.takeDropped().length;
          expect(fold.heldEntries, 40);
          expect(fold.heldTurns, 20);
        }
        // Without keys every turn is folded again at each build, and the two items it replaced are handed back to be dropped; with
        // them, the answers change each tenth build and the person's messages, kept, are not.
        expect(dropped, versioned ? 99 * 20 : 999 * 40);
        expect(fold.foldedTurns, versioned ? 100 * 20 : 1000 * 20);
      }
    });

    test('leaves nothing to drop when it is not asked to list it, however many times it is built', () {
      final fold = TranscriptFold();
      for (var build = 0; build < 100; build++) {
        run(fold, [user('q', 0), agent('a$build', 1)]);
      }
      expect(fold.takeDropped(), isEmpty);
    });

    test('shrinks with the conversation', () {
      final fold = TranscriptFold(trackDropped: true);
      final entries = [for (var i = 0; i < 10; i++) i.isEven ? user('q$i', i) : agent('a$i', i)];
      run(fold, entries);
      expect((fold.heldTurns, fold.heldEntries), (5, 10));
      run(fold, entries.sublist(4));
      expect((fold.heldTurns, fold.heldEntries), (3, 6));
      run(fold, const []);
      expect((fold.heldTurns, fold.heldEntries), (0, 0));
    });
  });
}
