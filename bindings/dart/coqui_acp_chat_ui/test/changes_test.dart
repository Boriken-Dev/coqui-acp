import 'package:caney/diff.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';

import 'fixtures.dart';

List<ChatEntry> edits() => [
  user('go', 0),
  toolEntry(tool('a', kind: 'edit', content: [diff('src/calc.js', 'one\ntwo\nthree\n', 'one\n2\nthree\n')]), 1),
  toolEntry(
    tool('b', kind: 'edit', content: [{'type': 'diff', 'path': 'src/new.js', 'newText': 'fresh\n'}]),
    2,
  ),
  toolEntry(tool('c', kind: 'edit', status: 'failed', content: [diff('src/never.js', 'a', 'b')]), 3),
];

void main() {
  group('changesOf', () {
    test('lists the files completed tools changed, in the order first changed, and skips a failed edit', () {
      final files = changesOf(edits());
      expect(files.map((file) => file.path), ['src/calc.js', 'src/new.js']);
      expect((files[0].added, files[0].removed), (1, 1));
      expect(files[1].before, isNull);
    });

    test('keeps the first before and the last after of a file changed twice', () {
      final entries = [
        toolEntry(tool('a', content: [diff('f', 'v1', 'v2')]), 1),
        toolEntry(tool('b', content: [diff('f', 'v2', 'v3')]), 2),
      ];
      final file = changesOf(entries).single;
      expect((file.before, file.after), ('v1', 'v3'));
    });

    test('numbers the lines of a change by their place in the old and the new text', () {
      final entries = [
        toolEntry(tool('p', content: [{'type': 'diff', 'path': 'p.txt', 'oldText': 'a\nb\n', 'newText': 'a\nc\n'}]), 2),
      ];
      final lines = changesOf(entries).single.lines.where((line) => line.kind != DiffKind.kept).toList();
      expect(lines.map((line) => (line.kind, line.oldNumber, line.newNumber)), [(DiffKind.removed, 2, null), (DiffKind.added, null, 2)]);
    });

    test('a patch of a file whose path is longer than what is shown keeps its lines', () {
      final folder = 'src/${'deep/' * 120}';
      String patch(String name) => 'diff --git $folder$name $folder$name\n--- $folder$name\n+++ $folder$name\n@@ -1 +1 @@\n-one\n+two\n';
      Map<String, Object?> update(String text) => {
        'type': 'diff',
        'patch': {'format': 'git_patch', 'text': text},
      };
      final file = changesOf([toolEntry(tool('p', content: [update(patch('a.txt'))]), 1)]).single;
      expect(file.path, endsWith('…'));
      expect((file.added, file.removed), (1, 1));

      // A host's own shorter limit, and two files whose names are cut to the same words: each line once.
      final both = ToolCall('q')
        ..apply({'status': 'completed', 'content': [update('${patch('a.txt')}${patch('b.txt')}')]}, const ChatLimits(shortText: 8));
      final cut = changesOf([toolEntry(both, 1)]).single;
      expect(cut.path, 'src/deep…');
      expect((cut.added, cut.removed), (2, 2));
    });

    test('a changed file has a new version, so a mark of viewed holds only for what was viewed', () {
      final first = changesOf([toolEntry(tool('a', content: [diff('f', 'v1', 'v2')]), 1)]).single;
      final again = changesOf([toolEntry(tool('a', content: [diff('f', 'v1', 'v2')]), 1)]).single;
      final later = changesOf([toolEntry(tool('a', content: [diff('f', 'v1', 'v3')]), 1)]).single;
      expect(first.version, again.version);
      expect(first.version, isNot(later.version));
    });
  });

  group('ChangesPane', () {
    Widget pane({Set<String> viewed = const {}, List<String>? log, ValueChanged<String>? onComment}) => host(ChangesPane(
      files: changesOf(edits()),
      isViewed: (file) => viewed.contains(file.path),
      onViewed: (file, on) => log?.add('${file.path} $on'),
      onComment: onComment ?? (_) {},
      onClose: () => log?.add('close'),
    ));

    testWidgets('counts what was viewed, and a viewed file starts folded', (tester) async {
      await tester.pumpWidget(pane(viewed: {'src/calc.js'}));
      expect(find.text('1 of 2 viewed'), findsOneWidget);
      expect(find.byKey(const ValueKey('line src/calc.js new 2')), findsNothing);
      expect(find.byKey(const ValueKey('line src/new.js new 1')), findsOneWidget);
    });

    testWidgets('the checkbox marks a file viewed and folds it', (tester) async {
      final log = <String>[];
      await tester.pumpWidget(pane(log: log));
      await tester.tap(find.byKey(const ValueKey('viewed src/calc.js')));
      await tester.pump();
      expect(log, ['src/calc.js true']);
      expect(find.byKey(const ValueKey('line src/calc.js new 2')), findsNothing);
    });

    testWidgets('choosing a line comments on it, with its file and line', (tester) async {
      String? comment;
      await tester.pumpWidget(pane(onComment: (text) => comment = text));
      await tester.tap(find.byKey(const ValueKey('line src/calc.js new 2')));
      await tester.pumpAndSettle();
      await tester.enterText(find.byKey(const Key('change-comment')), 'use a name');
      await tester.tap(find.text('Add to message'));
      await tester.pumpAndSettle();
      expect(comment, 'src/calc.js:2: `2`\nuse a name\n');
    });

    testWidgets('a removed line is named by its old number, and an empty comment adds nothing', (tester) async {
      String? comment;
      await tester.pumpWidget(pane(onComment: (text) => comment = text));
      await tester.tap(find.byKey(const ValueKey('line src/calc.js old 2')));
      await tester.pumpAndSettle();
      expect(find.text('Comment on src/calc.js, removed line 2'), findsOneWidget);
      await tester.tap(find.text('Add to message'));
      await tester.pumpAndSettle();
      expect(comment, isNull);
    });

    testWidgets('shows the lines of a patch that no part counts, such as a new file\'s text sent as it is', (tester) async {
      const patch = 'diff --git a.txt a.txt\nnew file mode 100644\n--- /dev/null\n+++ a.txt\nfirst\nsecond\n';
      final entry = toolEntry(tool('a', content: [{'type': 'diff', 'patch': {'format': 'git_patch', 'text': patch}}]), 1);
      await tester.pumpWidget(host(ChangesPane(files: changesOf([entry]), isViewed: (_) => false, onViewed: (_, _) {}, onComment: (_) {})));
      expect(find.textContaining('first', findRichText: true), findsOneWidget);
      expect(find.textContaining('second', findRichText: true), findsOneWidget);
    });

    testWidgets('with no change it says so, and the close button closes', (tester) async {
      final log = <String>[];
      await tester.pumpWidget(host(ChangesPane(files: const [], isViewed: (_) => false, onViewed: (_, _) {}, onComment: (_) {}, onClose: () => log.add('close'))));
      expect(find.text('No file has changed yet.'), findsOneWidget);
      await tester.tap(find.byTooltip('Close changes'));
      expect(log, ['close']);
    });
  });
}
