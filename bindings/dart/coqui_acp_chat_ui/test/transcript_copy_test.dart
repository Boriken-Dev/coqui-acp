// What a selection over a whole transcript copies: the entries that are not built too, with who said each and a blank line
// between them. The tests go by the mouse, the keys, the menu and the clipboard alone.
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

  Future<void> chord(WidgetTester tester, LogicalKeyboardKey key) async {
    await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
    await tester.sendKeyEvent(key);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
    await tester.pump();
  }

  /// A click on [words], which puts the keys in the conversation, then Ctrl+A and Ctrl+C.
  Future<void> copyAll(WidgetTester tester, String words) async {
    await tester.tap(find.text(words, findRichText: true), kind: PointerDeviceKind.mouse);
    // Past the time of a double click.
    await tester.pump(const Duration(milliseconds: 500));
    await chord(tester, LogicalKeyboardKey.keyA);
    await chord(tester, LogicalKeyboardKey.keyC);
  }

  /// [count] messages of the agent, `name 0` and on.
  List<ChatEntry> lines(String name, int count) => [for (var i = 0; i < count; i++) agent('$name $i', i)];

  String said(String name, int from, int to) => [for (var i = from; i < to; i++) 'Claude\n$name $i'].join('\n\n');

  testWidgets('a drag that scrolls the list copies the entries it went past, with who said each', (tester) async {
    final entries = [
      ...lines('early', 30),
      user('middle question', 40),
      thought('pondering', 41),
      toolEntry(tool('t', kind: 'edit', title: 'Edit a.js', content: [diff('a.js', 'x\n', 'y\n')]), 42),
      agent('middle answer', 43),
      ...lines('late', 30),
    ];
    final scroll = ScrollController();
    addTearDown(scroll.dispose);
    await tester.pumpWidget(host(ChatTranscript(entries: entries, controller: scroll, agentName: 'Claude')));
    await tester.pumpAndSettle();
    scroll.jumpTo(0);
    await tester.pumpAndSettle();
    expect(find.text('middle question'), findsNothing);
    final gesture = await tester.startGesture(tester.getTopLeft(find.text('early 0', findRichText: true)) + const Offset(1, 5), kind: PointerDeviceKind.mouse);
    await tester.pump();
    await gesture.moveBy(const Offset(40, 0));
    await tester.pump();
    // Held at the foot of the list, which scrolls on under the pointer until the end.
    await gesture.moveTo(const Offset(400, 620));
    for (var frame = 0; frame < 2000 && scroll.position.pixels < scroll.position.maxScrollExtent; frame++) {
      await tester.pump(const Duration(milliseconds: 16));
    }
    await tester.pumpAndSettle();
    await gesture.moveTo(tester.getBottomRight(find.text('late 29', findRichText: true)) - const Offset(1, 5));
    await tester.pump();
    await gesture.up();
    await tester.pump();
    expect(find.text('middle question'), findsNothing, reason: 'it scrolled by and was let go of');
    await chord(tester, LogicalKeyboardKey.keyC);
    expect(copied, [
      said('early', 0, 30),
      'You\nmiddle question',
      // The turn's work, folded into one line on the screen.
      'Claude\nThinking\npondering\n\nEdit a.js\na.js\nx\ny',
      'Claude\nmiddle answer',
      said('late', 0, 30),
    ].join('\n\n'));
  });

  testWidgets('Select all copies the whole conversation, built or not', (tester) async {
    await tester.pumpWidget(host(ChatTranscript(entries: lines('line', 60), agentName: 'Claude')));
    await tester.pumpAndSettle();
    expect(find.text('line 0', findRichText: true), findsNothing);
    await copyAll(tester, 'line 59');
    expect(copied, said('line', 0, 60));
  });

  testWidgets('Select all in an area of the app\'s own around it copies the whole conversation too', (tester) async {
    await tester.pumpWidget(host(SelectionArea(child: ChatTranscript(entries: lines('line', 60), agentName: 'Claude'))));
    await tester.pumpAndSettle();
    await copyAll(tester, 'line 59');
    expect(copied, said('line', 0, 60));
  });

  testWidgets('an entry that grows after Select all is copied as it is then', (tester) async {
    Widget page(String last) => host(ChatTranscript(entries: [...lines('line', 30), agent(last, 40)], working: true, agentName: 'Claude'));
    await tester.pumpWidget(page('Grow'));
    for (var frame = 0; frame < 10; frame++) {
      await tester.pump();
    }
    await copyAll(tester, 'Grow');
    expect(copied, endsWith('\n\nClaude\nGrow'));
    await tester.pumpWidget(page('Growing, and more'));
    for (var frame = 0; frame < 10; frame++) {
      await tester.pump();
    }
    await chord(tester, LogicalKeyboardKey.keyC);
    expect(copied, '${said('line', 0, 30)}\n\nClaude\nGrowing, and more');
  });

  testWidgets('the menu of a right press selects all and copies it', (tester) async {
    await tester.pumpWidget(host(ChatTranscript(entries: lines('line', 60), agentName: 'Claude')));
    await tester.pumpAndSettle();
    Future<void> choose(String item) async {
      await tester.tap(find.text('line 59', findRichText: true), buttons: kSecondaryMouseButton, kind: PointerDeviceKind.mouse);
      await tester.pumpAndSettle();
      await tester.tap(find.text(item));
      await tester.pumpAndSettle();
    }

    await choose('Select all');
    // Selecting all leaves its own menu open, on some platforms.
    if (find.text('Copy').evaluate().isEmpty) {
      await tester.tap(find.text('line 59', findRichText: true), buttons: kSecondaryMouseButton, kind: PointerDeviceKind.mouse);
      await tester.pumpAndSettle();
    }
    await tester.tap(find.text('Copy'));
    await tester.pumpAndSettle();
    expect(copied, said('line', 0, 60));
  });
}
