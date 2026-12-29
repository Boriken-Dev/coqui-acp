// An answer that grows draws, at every step, what flutter_markdown_plus draws of the whole text, and builds again only what the last
// piece could change.
import 'dart:math';

import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:coqui_acp_chat_ui/src/growing_markdown.dart';
import 'package:coqui_acp_chat_ui/src/selection.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:markdown/markdown.dart' as md;
import 'package:material_ui/material_ui.dart';

import 'fixtures.dart';

/// What makes a block depend on what is written after it, or on what came before.
final _samples = {
  'paragraphs': 'First paragraph,\non two lines.\n\nSecond, with **bold**, `code` and a [link](https://example.org/x).\n\n\n\nThird.',
  'the copied sample': 'First paragraph.\n\nSecond paragraph.\n\n```\ncode a\ncode b\n```\n\n- item one\n- item two\n\n1. step',
  'an image and a link': '![the secret](https://evil.example/?d=secret) [a link](https://example.org/x)\n\nafter',
  'headings': '# One\n\ntext\n## Two\nmore\n\nSetext\n===\n\nAnother\n---\n\nlast\n',
  'a tight list, then loose': 'Before\n\n- one\n- two\n- three\n\n- four\n\nAfter',
  'a loose list with paragraphs': '- one\n\n  still one\n\n- two\n\n      code in two\n\n  end\n\nAfter',
  'numbers across a blank line': '1. one\n2. two\n\n3. three\n\ntext\n\n4. four\n5. five\n\n1) other\n2) marker',
  'numbers around a fence': '1. one\n\n   ```sh\n   run\n\n   it\n   ```\n\n2. two\n\n```\nnot in the list\n```\n\n3. three',
  'tasks': '- [ ] to do\n- [x] done\n\n  more of it\n\ntext',
  'nested lists': '- a\n  - b\n    1. c\n\n       d\n    2. e\n  - f\n- g\n\n* h\n\n+ i\n\n  > quoted\n\nend',
  'a table': 'Before\n\n| a | b |\n|:--|--:|\n| 1 | `2` |\n| 3 |\n\nAfter | it\n\n|---|\n\nend\n\n|---|---|\n\nx',
  'a table a line makes': 'a | b\n\nc | d\n--|--\n1 | 2\ntext\n\nend',
  'a closed fence': 'Before\n\n```dart\nfinal a = 1;\n\nfinal b = 2;\n```\n\nAfter\n\n~~~\n```\n\n~~~\n\nend',
  'an open fence': 'Before\n\n```\n# not a heading\n\n- not a list\n\n[a]: /not-a-reference\n\n[a]',
  'indented code': 'Before\n\n    code\n\n\n    more\n\n  text\n\n\tcode\n\nend',
  'quotes': '> one\n> two\nlazy\n\n> three\n>\n> > nested\n> > - list\n>\n> back\n\nafter\n\n> ```\n> open\n\nout',
  'HTML': '<div>\nin\n\nout **bold**\n\n<!-- a\n\ncomment -->\nnext\n\n<script>\n\nx\n\n</script>\n\ntext <b>inline</b>\n\n<br/>\n\nend',
  'open HTML': 'text\n\n<!-- never\n\nclosed\n\n- one',
  'rules': 'a\n\n---\n\n- b\n\n---\n\n* * *\n\nc\n***\nd',
  'a reference defined later':
      'See [the page][p], [p] and [Other].\n\n- in a list [p]\n\n> in a quote [other]\n\n| a |\n|---|\n| [p] |\n\nnone here\n\n'
      '[p]: https://example.org/page "Its title"\n\nmore [p]\n\n[other]: <https://example.org/o>\n[p]: /second-is-not-used\n\nend [p][other]',
  'a reference defined far below': '[p]\n\n${'x\n\n' * 40}[p]: /far\n\nend',
  'a reference that grows': '[b] first\n\n[a]: /x\n[b]: /a/path/that/goes/on/and/on/for/more/than/a/piece\n\nend [b]',
  'lines that begin as a table or a definition': 'x\n\n[a]: b | c\n|---|\n\n[a]\n---|---\n\nend',
  'a reference that is none in the end': 'a [x] b\n\ntext\n\n[x]: /to this is text\n\nend',
  'a reference defined in a quote': '[q] first\n\n> [q]: /in-a-quote\n\n- [r]: /in-a-list\n\n[r]',
  'footnotes': 'One[^a] and two[^b].\n\nThree[^a].\n\n[^b]: The *second*.\n\n    More of it.\n\n[^a]: The first.\n\nend[^b]',
  'Windows lines': 'one\r\ntwo\r\n\r\n- a\r\n\r\n- b\r\n\r\nend\r\n',
  'old Mac lines': 'one\rtwo\r\r- a\r\r- b\r\rend\r',
  'spaces on blank lines': 'one\n  \n- a\n \t \n  b\n\t\nend',
  'emphasis over lines': '**bold\nstill**\n\n**not\n\nclosed** _a_ ~~gone~~ https://example.org.\n\n\\*plain\\* &amp; &copy;',
};

/// The Markdown with a paragraph, a list, a table, a fence and a quote in it, as long as wanted.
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

/// What [widget] draws, read by flutter_markdown_plus from the whole text.
Widget _whole(GrowingMarkdown widget) => MarkdownBody(
  data: widget.data,
  styleSheet: widget.styleSheet,
  builders: widget.builders,
  inlineSyntaxes: widget.inlineSyntaxes,
  bulletBuilder: widget.bulletBuilder,
  imageBuilder: widget.imageBuilder,
  onTapLink: widget.onTapLink,
  softLineBreak: widget.softLineBreak,
);

/// What only holds others in place: the groups of a growing text are such, and so is what flutter_markdown_plus copies by from 1.2 on.
const _holders = {'SelectionBlock', '_MarkdownSelectionContainer', 'SelectionContainer', 'SelectionRegistrarScope', 'RepaintBoundary', 'Column'};

/// Where the last followed link of [_grow]'s own texts led.
String? _followed;

/// The elements under the one [widget], in order, each with what it draws and where: two that draw the same are equal.
List<Object?> _drawn(WidgetTester tester, Type widget) {
  final out = <Object?>[];
  void visit(Element element) {
    final of = element.widget;
    if (_holders.contains('${of.runtimeType}')) return element.visitChildren(visit);
    out.add('${of.runtimeType}');
    if (of is RichText) {
      out.add((of.textAlign, of.strutStyle, of.textScaler, of.softWrap, of.overflow, of.maxLines));
      of.text.visitChildren((span) {
        final text = span as TextSpan;
        _followed = null;
        if (text.recognizer case final TapGestureRecognizer link) link.onTap!();
        out.add((text.text, text.style, _followed, text.semanticsLabel));
        return true;
      });
    }
    if (element is RenderObjectElement) {
      final object = element.renderObject;
      if (object is RenderBox) out.add((object.localToGlobal(Offset.zero), object.size));
      if (object is RenderDecoratedBox) out.add(object.decoration);
    }
    element.visitChildren(visit);
  }

  final element = tester.element(find.byType(widget));
  out.add((element.renderObject! as RenderBox).size);
  element.visitChildren(visit);
  return out;
}

/// What a screen reader is told, node by node in reading order.
List<Object?> _told(WidgetTester tester, Type widget) {
  final out = <Object?>[];
  void visit(SemanticsNode node, int depth) {
    final data = node.getSemanticsData();
    out.add((depth, data.role, data.label, data.tooltip, '${data.flagsCollection}', data.actions, data.linkUrl, data.rect));
    for (final child in node.debugListChildrenInOrder(DebugSemanticsDumpOrder.traversalOrder)) {
      visit(child, depth + 1);
    }
  }

  visit(tester.getSemantics(find.byType(widget)), 0);
  return out;
}

const _grown = Key('grown'), _body = Key('body');

Widget _page(Key key, Widget child) => host(SelectionArea(key: key, child: SingleChildScrollView(child: child)));

/// Feeds [text] in pieces of each of [sizes] and compares what is drawn, and told a screen reader, with the whole text's at every step.
Future<void> _grow(WidgetTester tester, String text, List<int> sizes, {Widget Function(String text)? markdown, bool asOne = false}) async {
  // A list's item, unlike a scroll view, is told a screen reader as one label with all the text under it that is no node of its own.
  Widget page(Key key, Widget child) => _page(key, asOne ? Semantics(container: true, child: child) : child);
  final handle = tester.ensureSemantics();
  final whole = <int, (List<Object?>, List<Object?>)>{};
  for (final size in sizes) {
    final steps = <int, (List<Object?>, List<Object?>)>{};
    final widgets = <int, GrowingMarkdown>{};
    for (var at = size; ; at += size) {
      if (at > text.length) at = text.length;
      final so = text.substring(0, at);
      await tester.pumpWidget(page(_grown, markdown?.call(so) ?? AgentMarkdown(text: so, onTapLink: (href, label) => _followed = '$href $label')));
      steps[at] = (_drawn(tester, GrowingMarkdown), _told(tester, GrowingMarkdown));
      widgets[at] = tester.widget(find.byType(GrowingMarkdown));
      if (at == text.length) break;
    }
    for (final MapEntry(key: at, value: (drawn, told)) in steps.entries) {
      if (whole[at] == null) {
        // A key of its own, so the text is read whole and nothing is left of the one before.
        await tester.pumpWidget(page(_body, SelectionBlock(child: KeyedSubtree(key: ValueKey(at), child: _whole(widgets[at]!)))));
        whole[at] = (_drawn(tester, MarkdownBody), _told(tester, MarkdownBody));
      }
      final after = 'in pieces of $size, after "${text.substring(0, at).replaceAll('\n', r'\n')}"';
      _expectSame(drawn, whole[at]!.$1, 'drawn $after');
      _expectSame(told, whole[at]!.$2, 'told $after');
    }
  }
  handle.dispose();
}

void _expectSame(List<Object?> grown, List<Object?> whole, String reason) {
  if (listEquals(grown, whole)) return;
  final length = min(grown.length, whole.length);
  var at = 0;
  while (at < length && grown[at] == whole[at]) {
    at++;
  }
  String around(List<Object?> all) => all.sublist(max(0, at - 6), min(all.length, at + 3)).join('\n');
  fail('$reason\n--- grown, from its element $at:\n${around(grown)}\n--- whole:\n${around(whole)}');
}

GrowingMarkdownState _state(WidgetTester tester) => tester.state(find.byType(GrowingMarkdown));

/// `M-12`, a host's own word, drawn by its builder.
class _Reference extends md.InlineSyntax {
  _Reference() : super(r'M-(\d+)');
  @override
  bool onMatch(md.InlineParser parser, Match match) {
    parser.addNode(md.Element.text('ref', match[1]!));
    return true;
  }
}

class _RefBuilder extends MarkdownElementBuilder {
  @override
  Widget? visitElementAfterWithContext(BuildContext context, md.Element element, TextStyle? preferredStyle, TextStyle? parentStyle) =>
      Text('mission ${element.textContent}');
}

void main() {
  group('a growing text draws what the whole text does:', () {
    for (final MapEntry(key: name, value: text) in _samples.entries) {
      testWidgets(name, (tester) async {
        await _grow(tester, text, [1, 7, 40]);
      });
    }

    testWidgets('every sample in one text', (tester) async {
      // An open block and the footnotes, which are drawn at the end of all of it, stay out.
      final text = [
        for (final MapEntry(:key, :value) in _samples.entries)
          if (!key.startsWith('an open') && !key.startsWith('open') && key != 'footnotes') value,
      ].join('\n\n');
      for (final asOne in [false, true]) {
        await _grow(tester, text, [97], asOne: asOne);
      }
    });

    testWidgets('a host\'s own words and its line breaks', (tester) async {
      final syntaxes = [_Reference()];
      final builders = {'ref': _RefBuilder()};
      await _grow(
        tester,
        'see M-1\nand M-2\n\n- M-3\n\n- M-4\n\nlast M-5',
        [1, 5],
        markdown: (text) => AgentMarkdown(text: text, inlineSyntaxes: syntaxes, builders: builders, softLineBreak: true),
      );
    });
  });

  testWidgets('a text that is replaced or shortened starts over', (tester) async {
    for (final (before, after) in [
      ('one\n\n[a]\n\n[a]: /x\n\nend', 'two\n\n[a]\n\nend'),
      ('one\n\ntwo\n\nthree', 'one\n\nt'),
      ('one\n\ntwo', ''),
      ('', 'one\n\ntwo'),
    ]) {
      await tester.pumpWidget(_page(_grown, AgentMarkdown(text: before)));
      await tester.pumpWidget(_page(_grown, AgentMarkdown(text: after)));
      final grown = _drawn(tester, GrowingMarkdown);
      await tester.pumpWidget(_page(_body, _whole(tester.widget(find.byType(GrowingMarkdown)))));
      _expectSame(grown, _drawn(tester, MarkdownBody), 'from "$before" to "$after"');
    }
  });

  testWidgets('another look, text scale or builder is drawn in the blocks that are closed too', (tester) async {
    const text = 'one M-1 `a`\n\nmiddle\n\nend';
    Widget page(String text, {double bodySize = 16, double scale = 1, List<md.InlineSyntax> syntaxes = const []}) => host(
      look: ChatLook.fromScheme(theme().colorScheme).copyWith(bodySize: bodySize),
      MediaQuery(
        data: MediaQueryData(textScaler: TextScaler.linear(scale)),
        child: AgentMarkdown(text: text, inlineSyntaxes: syntaxes, builders: {'ref': _RefBuilder()}),
      ),
    );
    double height() => tester.getSize(find.byType(GrowingMarkdown)).height;
    await tester.pumpWidget(page(text));
    final small = height();
    await tester.pumpWidget(page(text, bodySize: 30));
    await tester.pumpAndSettle();
    expect(height(), greaterThan(small * 1.4));
    await tester.pumpWidget(page(text, scale: 2));
    await tester.pumpAndSettle();
    expect(height(), greaterThan(small * 1.4));
    await tester.pumpWidget(page(text));
    await tester.pumpAndSettle();
    expect(height(), small);
    await tester.pumpWidget(page('$text of it', syntaxes: [_Reference()]));
    expect(find.text('mission 1'), findsOneWidget);
  });

  testWidgets('a link in a closed block is followed with the callback of now', (tester) async {
    final followed = <String>[];
    await tester.pumpWidget(host(AgentMarkdown(text: '[open it](/x)\n\nmiddle\n\nand', onTapLink: (_, _) => followed.add('old'))));
    await tester.pumpWidget(host(AgentMarkdown(text: '[open it](/x)\n\nmiddle\n\nand more', onTapLink: (href, label) => followed.add('$href $label'))));
    await tester.tap(find.text('open it'));
    expect(followed, ['/x open it']);
  });

  for (final (name, middle, more, copy) in [
    ('as the text grows', '- item', ' grows.\n\nAnd on', 'item'),
    ('when a definition reads one of them again', '[item][a]', '\n\n[a]: /x\n', 'item'),
  ]) {
    testWidgets('what is selected in closed blocks stays selected $name, and is copied a block to a line', (tester) async {
      String? copied;
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
        if (call.method == 'Clipboard.setData') copied = (call.arguments as Map)['text'] as String;
        return null;
      });
      addTearDown(() => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, null));
      final text = 'First one.\n\n$middle\n\nSecond one.\n\nThird one.\n\nFourth';
      await tester.pumpWidget(_page(_grown, AgentMarkdown(text: text)));
      final gesture = await tester.startGesture(tester.getTopLeft(find.text('First one.')) + const Offset(1, 4), kind: PointerDeviceKind.mouse);
      addTearDown(gesture.removePointer);
      await tester.pump();
      await gesture.moveTo(tester.getBottomRight(find.text('Second one.')) - const Offset(1, 4));
      await tester.pump();
      await gesture.up();
      await tester.pump();
      await tester.pumpWidget(_page(_grown, AgentMarkdown(text: '$text$more')));
      await tester.pump();
      await tester.sendKeyDownEvent(LogicalKeyboardKey.controlLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.controlLeft);
      await tester.pump();
      expect(copied, 'First one.\n$copy\nSecond one.');
    });
  }

  group('work', () {
    testWidgets('a piece reads one block again, or two when it closes one, however long the text is', (tester) async {
      final text = _answer(6000);
      await tester.pumpWidget(_page(_grown, const AgentMarkdown(text: '')));
      var before = _state(tester).partsRead;
      for (var at = 40; at < text.length; at += 40) {
        await tester.pumpWidget(_page(_grown, AgentMarkdown(text: text.substring(0, at))));
        final now = _state(tester).partsRead;
        // A piece of 40 characters holds the start of at most a few blocks.
        expect(now - before, inInclusiveRange(1, 5), reason: 'at $at');
        before = now;
      }
    });

    testWidgets('a closed block keeps its widgets, and a definition reads again only the blocks that name it', (tester) async {
      const text = 'names [a]\n\nnames nothing\n\nnames [b]\n\nend\n';
      await tester.pumpWidget(_page(_grown, const AgentMarkdown(text: text)));
      final plain = tester.widget(find.text('names nothing'));
      final other = tester.widget(find.text('names [b]'));
      final before = _state(tester).partsRead;
      await tester.pumpWidget(_page(_grown, const AgentMarkdown(text: '$text\n[a]: /x\n')));
      expect(find.text('names [a]'), findsNothing);
      expect(tester.widget(find.text('names nothing')), same(plain));
      expect(tester.widget(find.text('names [b]')), same(other));
      expect(_state(tester).partsRead - before, 3, reason: 'the block that names it, the one that was open and the new one');
    });

    testWidgets('a build with the same text reads nothing', (tester) async {
      await tester.pumpWidget(_page(_grown, const AgentMarkdown(text: 'one\n\ntwo')));
      final before = _state(tester).partsRead;
      await tester.pumpWidget(_page(_grown, AgentMarkdown(text: 'one\n\ntwo', builders: {'ref': _RefBuilder()})));
      expect(_state(tester).partsRead, before);
    });
  });
}
