// What the chat gives caney's Markdown reader and takes from it: the look, links and pictures of a stranger's text, the host's own
// words and code, and the work of an answer that grows. How Markdown is read and drawn is tested in caney, what is copied in
// copying_test.dart.
import 'package:caney/code.dart';
import 'package:caney/look.dart';
import 'package:caney/markdown.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart' show MessageRole;
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fixtures.dart';

Widget _page(Widget child, {ChatLook? look, Key? key}) =>
    host(look: look, SelectionArea(key: key, child: SingleChildScrollView(child: child)));

Finder _words(String text) => find.textContaining(text, findRichText: true);

/// What is drawn, a paragraph after the other, each with its place.
List<(String, Rect)> _drawn(WidgetTester tester) => [
  for (final element in find.descendant(of: find.byType(MarkdownView), matching: find.bySubtype<RichText>()).evaluate())
    if (element.renderObject case final RenderBox box)
      ((element.widget as RichText).text.toPlainText(includeSemanticsLabels: false), box.localToGlobal(Offset.zero) & box.size),
];

/// The style [text] is drawn in.
TextStyle _styleOf(WidgetTester tester, String text) {
  TextStyle? found;
  void visit(InlineSpan span, TextStyle above) {
    final style = above.merge(span.style);
    if (span is! TextSpan) return;
    if (span.text == text) found ??= style;
    for (final child in span.children ?? const <InlineSpan>[]) {
      visit(child, style);
    }
  }

  for (final rich in tester.widgetList<RichText>(find.bySubtype<RichText>())) {
    visit(rich.text, const TextStyle());
  }
  return found!;
}

/// Where [words] stand on the screen.
Offset _at(WidgetTester tester, String words) {
  final paragraph = tester.renderObject<RenderParagraph>(_words(words).first);
  final from = paragraph.text.toPlainText(includeSemanticsLabels: false).indexOf(words);
  final box = paragraph.getBoxesForSelection(TextSelection(baseOffset: from, extentOffset: from + words.length)).first;
  return paragraph.localToGlobal(box.toRect().center);
}

/// The address in the dialog that shows it before it is opened.
final _asked = find.byKey(const Key('address'));

/// What the app has asked of the system since: addresses to open, and what else goes by the platform's own channel, as a copy does.
({List<String> opened, List<String> platform}) _system(WidgetTester tester) {
  final asked = (opened: <String>[], platform: <String>[]);
  void hear(MethodChannel channel, Object? Function(MethodCall call) answer) {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, (call) async => answer(call));
    addTearDown(() => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(channel, null));
  }

  hear(const MethodChannel('plugins.flutter.io/url_launcher'), (call) {
    asked.opened.add('${(call.arguments as Map)['url']}');
    return true;
  });
  hear(SystemChannels.platform, (call) {
    asked.platform.add(call.method);
    return null;
  });
  return asked;
}

/// An answer with a paragraph, a list, a table, a fence and a quote in each step, as long as wanted.
String _answer(int length) {
  final text = StringBuffer();
  for (var i = 1; text.length < length; i++) {
    text.write(
      '## Step $i\n\nChange `file_$i.dart` so that **it** holds, as [the page](https://example.org/$i) says, and run it again.\n\n'
      '- first of $i\n- second, with `code`\n\n1. one\n\n2. two\n\n| name | value |\n|---|---|\n| a | $i |\n\n'
      '```dart\nfinal a = $i;\n\nprint(a);\n```\n\n> Mind the *gap*.\n\n',
    );
  }
  return text.toString();
}

TextSpan? _plainCode(BuildContext context, String code, String? info, TextStyle style) => null;

void main() {
  group('the look', () {
    final look = ChatLook.fromScheme(theme().colorScheme).copyWith(
      code: const Color(0xFF102030),
      raised: const Color(0xFF203040),
      text: const Color(0xFFEEDDCC),
      accent: const Color(0xFF00AA55),
      codeFont: 'Look Mono',
      bodySize: 20,
    );

    testWidgets('its colours, sizes and code font are drawn, over tokens of caney\'s that the app has', (tester) async {
      final base = theme(look: look);
      await tester.pumpWidget(MaterialApp(
        theme: base.copyWith(extensions: [look, LookTokens.fromScheme(const ColorScheme.light())]),
        home: const Scaffold(body: AgentMarkdown(text: 'plain [link](https://example.org/x) `word`\n\n```\nblock\n```')),
      ));
      expect(_styleOf(tester, 'plain ').color, look.text);
      expect(_styleOf(tester, 'plain ').fontSize, 20);
      expect(_styleOf(tester, 'link').color, look.accent);
      expect(_styleOf(tester, 'word').fontFamily, 'Look Mono');
      expect(_styleOf(tester, 'word').backgroundColor, look.raised);
      expect(_styleOf(tester, 'block').fontFamily, 'Look Mono');
      final grounds = [
        for (final box in tester.widgetList<DecoratedBox>(find.ancestor(of: _words('block'), matching: find.byType(DecoratedBox))))
          if (box.decoration case BoxDecoration(:final color?)) color,
      ];
      expect(grounds, contains(look.code));
    });

    testWidgets('another size or text scale is drawn in the blocks that are closed too', (tester) async {
      Widget page({double bodySize = 16, double scale = 1}) => host(
        look: look.copyWith(bodySize: bodySize),
        MediaQuery(
          data: MediaQueryData(textScaler: TextScaler.linear(scale)),
          child: const Align(alignment: Alignment.topLeft, child: AgentMarkdown(text: 'one `a`\n\nmiddle\n\nend')),
        ),
      );
      double height() => tester.getSize(find.byType(AgentMarkdown)).height;
      await tester.pumpWidget(page());
      final small = height();
      await tester.pumpWidget(page(bodySize: 30));
      await tester.pumpAndSettle();
      expect(height(), greaterThan(small * 1.4));
      await tester.pumpWidget(page(scale: 2));
      await tester.pumpAndSettle();
      expect(height(), greaterThan(small * 1.4));
      await tester.pumpWidget(page());
      await tester.pumpAndSettle();
      expect(height(), small);
    });
  });

  group('a stranger\'s text', () {
    testWidgets('fetches no picture, and shows HTML as the text it is', (tester) async {
      await tester.pumpWidget(host(const AgentMarkdown(text: '![the secret](https://evil.example/?d=secret)\n\n<img src="https://evil.example/x">\n\n<b>b</b>')));
      expect(find.byType(Image), findsNothing);
      expect([for (final (text, _) in _drawn(tester)) text], ['the secret', '<img src="https://evil.example/x">', '<b>b</b>']);
    });

    testWidgets('a press with no onTapLink shows the whole address and opens nothing, copies nothing', (tester) async {
      const address = 'https://example.org/a/path?with=a&query=1#and-more';
      final system = _system(tester);
      await tester.pumpWidget(host(const AgentMarkdown(text: 'see [the page]($address)')));
      expect(_words(address), findsNothing);
      await tester.tapAt(_at(tester, 'the page'));
      await tester.pumpAndSettle();
      expect(_asked, findsOneWidget);
      expect(tester.widget<Text>(_asked).textSpan!.toPlainText(includeSemanticsLabels: false), address);
      expect(system.opened, isEmpty);
      expect(system.platform, isNot(contains('Clipboard.setData')));
      // Its Open button is what opens: the check above sees that.
      await tester.pump(const Duration(seconds: 1));
      await tester.tap(find.widgetWithText(FilledButton, 'Open'));
      await tester.pump();
      expect(system.opened, [address]);
    });

    testWidgets('onTapLink gets web and mail addresses and what followsAlso takes, never one that runs or reads', (tester) async {
      final followed = <String>[];
      final asked = <String>[];
      Future<void> press(String address, {bool also = false}) async {
        await tester.pumpWidget(KeyedSubtree(key: UniqueKey(), child: host(AgentMarkdown(
          text: '[open it]($address)',
          onTapLink: (context, address, label) => followed.add('$address $label'),
          followsAlso: also ? (address) { asked.add(address); return true; } : null,
        ))));
        await tester.tapAt(_at(tester, 'open it'));
        await tester.pumpAndSettle();
      }

      await press('https://example.org/x');
      await press('mailto:a@example.org');
      await press('app:/missions', also: true);
      expect(followed, ['https://example.org/x open it', 'mailto:a@example.org open it', 'app:/missions open it']);
      expect(_asked, findsNothing);
      followed.clear();
      asked.clear();
      await press('app:/missions');
      expect(_asked, findsOneWidget);
      for (final address in ['javascript:alert(1)', 'data:text/html,x', 'file:///etc/passwd', 'https://user@example.org/']) {
        await press(address, also: true);
        expect(_asked, findsOneWidget, reason: address);
      }
      expect(followed, isEmpty);
      expect(asked, isEmpty, reason: 'the host is not asked about those');
    });

    testWidgets('onFile gets the path of a file of this computer, and without it the address is shown', (tester) async {
      final opened = <String>[];
      final followed = <String>[];
      Future<void> press(String address, {bool files = true}) async {
        await tester.pumpWidget(KeyedSubtree(key: UniqueKey(), child: host(AgentMarkdown(
          text: '[open it](<$address>)',
          onTapLink: (context, address, label) => followed.add(address),
          onFile: files ? (context, path, label) => opened.add('$path $label') : null,
        ))));
        await tester.tapAt(_at(tester, 'open it'));
        await tester.pumpAndSettle();
      }

      await press('file:///C:/a%20b/c.dart#L10');
      await press(r'C:\src\main.rs:12');
      expect(opened, ['C:/a b/c.dart#L10 open it', r'C:\src\main.rs:12 open it']);
      expect(_asked, findsNothing);
      opened.clear();
      await press(r'\\server\share\x');
      expect(_asked, findsOneWidget, reason: 'another computer');
      await press('file:///C:/a%20b/c.dart', files: false);
      expect(_asked, findsOneWidget);
      expect([...opened, ...followed], isEmpty);
    });

    testWidgets('onNetworkFile gets the path of a file of another computer, and without it the address is only shown', (tester) async {
      final far = <String>[];
      final near = <String>[];
      Future<void> press(String address, {bool network = true, bool opens = true}) async {
        await tester.pumpWidget(KeyedSubtree(key: UniqueKey(), child: host(AgentMarkdown(
          text: '[open it](<$address>)',
          opensLinks: opens,
          onTapLink: (context, address, label) => near.add(address),
          onFile: (context, path, label) => near.add(path),
          onNetworkFile: network ? (context, path, label) => far.add('$path $label') : null,
        ))));
        await tester.tapAt(_at(tester, 'open it'));
        await tester.pumpAndSettle();
      }

      // In Markdown a backslash is written twice.
      for (final address in ['file://server/share/a%20b.txt', 'file:////server/share/a%20b.txt', r'\\\\server\\share\\a b.txt']) {
        await press(address);
        expect(far, [r'\\server\share\a b.txt open it'], reason: address);
        expect(_asked, findsNothing);
        far.clear();
      }
      for (final (network, opens) in [(false, true), (true, false)]) {
        await press('file://server/share/a%20b.txt', network: network, opens: opens);
        expect(_asked, findsOneWidget);
        expect(find.widgetWithText(FilledButton, 'Open'), findsNothing);
        expect(find.text('Copy the address'), findsOneWidget);
        expect(find.text('Close'), findsOneWidget);
      }
      expect([...far, ...near], isEmpty);
    });

    testWidgets('opensLinks false offers no way to open an address, and still follows words', (tester) async {
      final followed = <String>[];
      Future<void> show(bool opens) => tester.pumpWidget(KeyedSubtree(key: UniqueKey(), child: host(AgentMarkdown(
        text: '[out](https://example.org/x) and M-7',
        opensLinks: opens,
        onTapLink: (context, address, label) => followed.add(address),
        words: [MarkdownWords(pattern: RegExp('M-7'), address: (match) => 'app:/${match[0]}')],
      ))));
      for (final held in [false, true]) {
        await show(false);
        await (held ? tester.longPressAt(_at(tester, 'out')) : tester.tapAt(_at(tester, 'out')));
        await tester.pumpAndSettle();
        expect(tester.widget<Text>(_asked).textSpan!.toPlainText(includeSemanticsLabels: false), 'https://example.org/x');
        expect(find.text('Copy the address'), findsOneWidget);
        expect(find.text('Open'), findsNothing);
      }
      expect(followed, isEmpty);
      await show(false);
      await tester.tapAt(_at(tester, 'M-7'));
      await tester.pumpAndSettle();
      expect(followed, ['app:/M-7']);
      await show(true);
      await tester.longPressAt(_at(tester, 'out'));
      await tester.pumpAndSettle();
      expect(find.text('Open'), findsOneWidget);
    });

    testWidgets('a press goes to the link that was under it when the text grows, with the callback of now', (tester) async {
      final followed = <String>[];
      const text = 'x [one] and [two](https://safe.example/)';
      Widget page(String text, String name) =>
          _page(AgentMarkdown(text: text, onTapLink: (context, address, label) => followed.add('$name $address $label')));
      await tester.pumpWidget(page(text, 'old'));
      final press = await tester.startGesture(_at(tester, 'two'));
      await tester.pump();
      // The words before it become a link of their own.
      await tester.pumpWidget(page('$text\n\n[one]: https://evil.example/\n\nend', 'new'));
      await tester.pump();
      await press.up();
      await tester.pumpAndSettle();
      expect(followed, ['new https://safe.example/ two']);
      await tester.tapAt(_at(tester, 'one'));
      await tester.pumpAndSettle();
      expect(followed.last, 'new https://evil.example/ one');
    });
  });

  group('the host\'s own', () {
    final missions = MarkdownWords(pattern: RegExp(r'\bM-\d+\b'), address: (match) => 'app:/missions/${match[0]}');
    final files = MarkdownWords(pattern: RegExp(r'\S+\.dart'), address: (match) => match[0], asCode: true);

    testWidgets('words are links to its addresses, asked of no one, in text and in code', (tester) async {
      final followed = <String>[];
      await tester.pumpWidget(host(AgentMarkdown(
        text: r'see M-12, M\-14, `lib/a.dart` and `M-13`',
        words: [missions, files],
        onTapLink: (context, address, label) => followed.add('$address $label'),
      )));
      for (final words in ['M-12', 'M-14', 'lib/a.dart', 'M-13']) {
        await tester.tapAt(_at(tester, words));
        await tester.pumpAndSettle();
      }
      expect(followed, ['app:/missions/M-12 M-12', 'app:/missions/M-14 M-14', 'lib/a.dart lib/a.dart']);
    });

    testWidgets('words that come after the text was drawn are links in it, though the text is the same', (tester) async {
      Widget page(List<MarkdownWords> words) => host(AgentMarkdown(text: 'see M-12\n\nand on', words: words, onTapLink: (_, _, _) {}));
      await tester.pumpWidget(page(const []));
      expect(_styleOf(tester, 'see M-12').decoration, isNot(TextDecoration.underline));
      await tester.pumpWidget(page([missions]));
      expect(_styleOf(tester, 'M-12').decoration, TextDecoration.underline);
    });

    testWidgets('a picture is drawn by its leave, and is its words where it gives none', (tester) async {
      Widget? picture(BuildContext context, String address, String alt) => address.startsWith('data:') ? Text('drawn $alt') : null;
      await tester.pumpWidget(host(AgentMarkdown(text: '![mine](data:x) ![theirs](https://evil.example/x)', picture: picture)));
      expect(find.text('drawn mine'), findsOneWidget);
      expect(_words('theirs'), findsOneWidget);
    });

    testWidgets('code is in the colours of the look', (tester) async {
      final look = ChatLook.fromScheme(theme().colorScheme).copyWith(accent: const Color(0xFF00AA55));
      await tester.pumpWidget(host(look: look, AgentMarkdown(text: '```dart\nfinal a = 1;\n```', code: codeColours())));
      expect(_styleOf(tester, 'final').color, look.accent);
      await tester.pumpWidget(host(look: look, const AgentMarkdown(text: '```dart\nfinal a = 1;\n```')));
      expect(_styleOf(tester, 'final a = 1;').color, look.text);
    });
  });

  group('an answer that grows', () {
    testWidgets('draws what the whole of it does', (tester) async {
      final text = 'See [the page][p] and a note[^n].\n\n${_answer(900)}[p]: https://example.org/p\n\n[^n]: The note.\n\nThe end';
      for (var at = 7; at < text.length; at += 7) {
        await tester.pumpWidget(_page(AgentMarkdown(text: text.substring(0, at))));
      }
      await tester.pumpWidget(_page(AgentMarkdown(text: text)));
      await tester.pump(const Duration(seconds: 1));
      final grown = _drawn(tester);
      await tester.pumpWidget(_page(key: UniqueKey(), AgentMarkdown(text: text)));
      await tester.pump(const Duration(seconds: 1));
      expect(grown, _drawn(tester));
      expect(grown.first.$1, 'See the page and a note1.');
    });

    testWidgets('builds no more for its pieces, one twice a second, when it is long than when it is short', (tester) async {
      final text = _answer(40000);
      var (built, coloured) = (0, 0);
      TextSpan? code(BuildContext context, String code, String? info, TextStyle style) {
        coloured++;
        return null;
      }

      final renderers = ChatRenderers(
        entry: [(context, entry) => entry.role == MessageRole.agent ? AgentMarkdown(text: entry.text, code: code) : null],
      );
      debugOnRebuildDirtyWidget = (element, builtOnce) => built++;
      addTearDown(() => debugOnRebuildDirtyWidget = null);

      /// The widgets built, and the blocks of code coloured, for the 40 pieces of 40 characters from [from] on.
      Future<(int, int)> work(int from) async {
        Future<void> show(int length) async {
          // The theme and its look are made anew at each build, as a host may.
          await tester.pumpWidget(host(ChatTranscript(
            entries: [ChatEntry(MessageRole.agent, text.substring(0, length), at: t0, key: 'answer', version: length)],
            working: true,
            clock: () => t0,
            renderers: renderers,
          )));
          await tester.pump(const Duration(milliseconds: 500));
        }

        await show(from - 40);
        await show(from);
        (built, coloured) = (0, 0);
        for (var piece = 1; piece <= 40; piece++) {
          await show(from + piece * 40);
        }
        return (built, coloured);
      }

      final short = await work(1000);
      final long = await work(36000);
      debugOnRebuildDirtyWidget = null;
      expect(find.descendant(of: find.byType(AgentMarkdown), matching: _words('Step 90')), findsOneWidget);
      expect(long.$1, lessThan(short.$1 * 1.2));
      expect(short.$2, inInclusiveRange(5, 15), reason: 'five blocks of code come in them, each in a piece or two');
      expect(long.$2, inInclusiveRange(5, 15));
    });

    testWidgets('a build with the same text and the same code function builds no block again', (tester) async {
      var coloured = 0;
      TextSpan? code(BuildContext context, String code, String? info, TextStyle style) {
        coloured++;
        return null;
      }

      await tester.pumpWidget(_page(AgentMarkdown(text: '```\na\n```\n\nend', code: code)));
      expect(coloured, 1);
      await tester.pumpWidget(_page(AgentMarkdown(text: '```\na\n```\n\nend', code: code, onTapLink: (_, _, _) {})));
      expect(coloured, 1);
      await tester.pumpWidget(_page(const AgentMarkdown(text: '```\na\n```\n\nend', code: _plainCode)));
      await tester.pumpWidget(_page(AgentMarkdown(text: '```\na\n```\n\nend', code: code)));
      expect(coloured, 2);
    });
  });
}
