// What is copied of an agent's Markdown: a line for each paragraph, item and row, a tab between cells, code as it is, no list markers. The tests go by
// the clipboard alone, whatever draws the text and whatever joins it.
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fixtures.dart';

void main() {
  late String? copied;
  setUp(() {
    copied = null;
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') copied = (call.arguments as Map)['text'] as String;
      return null;
    });
  });
  tearDown(() => TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, null));

  /// Drags with a mouse from the start of [from] to the end of [to].
  Future<void> drag(WidgetTester tester, String from, String to) async {
    Finder words(String text) => find.textContaining(text, findRichText: true).first;
    final gesture = await tester.startGesture(tester.getTopLeft(words(from)) + const Offset(1, 4), kind: PointerDeviceKind.mouse);
    await tester.pump();
    await gesture.moveTo(tester.getBottomRight(words(to)) - const Offset(1, 4));
    await tester.pump();
    await gesture.up();
    await tester.pump();
    await gesture.removePointer();
  }

  Future<void> copy(WidgetTester tester) async {
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
  }

  group('a selection over a message of the agent copies', () {
    for (final (name, text, expected) in [
      ('a list, an item to a line', '- one\n- two\n\n1. three\n2. four', 'one\ntwo\nthree\nfour'),
      ('a loose list and a task', '- one\n\n  more\n\n- [x] two', 'one\nmore\ntwo'),
      ('a nested list', '- one\n  - two\n    - three\n- four', 'one\ntwo\nthree\nfour'),
      ('a quote of two paragraphs', '> one\n>\n> two', 'one\ntwo'),
      ('a table, a row to a line and a tab between its cells', '| a | b |\n|---|---|\n| c | d |', 'a\tb\nc\td'),
      ('code as it is', '```\n  a\n\tb\n\nc\n```', '  a\n\tb\n\nc'),
      ('code in a list', '- one\n\n  ```\n  a\n    b\n  ```\n\n- two', 'one\na\n  b\ntwo'),
      ('words, code and a link of one paragraph on its line', '- a **b** `c` [d](https://example.org/x) e\n- f', 'a b c d e\nf'),
    ]) {
      testWidgets(name, (tester) async {
        tester.view.physicalSize = const Size(900, 1200);
        tester.view.devicePixelRatio = 1;
        addTearDown(tester.view.reset);
        await tester.pumpWidget(host(ChatTranscript(entries: [user('START', 0), agent(text, 1), user('END', 2)])));
        await tester.pumpAndSettle();
        await drag(tester, 'START', 'END');
        await copy(tester);
        expect(copied, 'You\nSTART\n\nAgent\n$expected\n\nYou\nEND');
      });
    }

    testWidgets('two messages at once, a blank line between them', (tester) async {
      tester.view.physicalSize = const Size(900, 1200);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(host(ChatTranscript(
        entries: [agent('First\n\n- one\n- two', 0), agent('> three\n>\n> four\n\nLast', 1)],
        density: ChatDensity.verbose,
      )));
      await tester.pumpAndSettle();
      await drag(tester, 'First', 'Last');
      await copy(tester);
      expect(copied, 'Agent\nFirst\none\ntwo\n\nAgent\nthree\nfour\nLast');
    });
  });

  testWidgets('a selection within one message copies indented code as it is', (tester) async {
    await tester.pumpWidget(host(ChatTranscript(entries: [agent('```\n  a\n\tb\n```\n\nafter', 0)])));
    await tester.pumpAndSettle();
    await drag(tester, '  a', 'after');
    await copy(tester);
    expect(copied, '  a\n\tb\nafter');
  });

  for (final (name, middle, more) in [
    ('as the text grows', '- item', ' grows.\n\nAnd on'),
    ('when a definition reads one of them again', '[item][a]', '\n\n[a]: https://example.org/x\n'),
  ]) {
    testWidgets('what is selected in closed blocks stays selected $name', (tester) async {
      Widget page(String text) => host(SelectionArea(child: SingleChildScrollView(child: AgentMarkdown(text: text))));
      final text = 'First one.\n\n$middle\n\nSecond one.\n\nThird one.\n\nFourth';
      await tester.pumpWidget(page(text));
      // Draws only the frames that were asked for: a page that stands still can be selected.
      await tester.pumpAndSettle();
      await drag(tester, 'First one.', 'Second one.');
      await tester.pumpWidget(page('$text$more'));
      await tester.pump(const Duration(seconds: 1));
      await tester.pump();
      await copy(tester);
      expect(copied, 'First one.\nitem\nSecond one.');
    });
  }
}
