import 'dart:collection';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_markdown_plus/flutter_markdown_plus.dart';
import 'package:markdown/markdown.dart' as md;

/// Draws [data] as a [MarkdownBody] given the same draws it, for a text that grows: the blocks that nothing written after them can
/// change are read once and keep their widgets, and each build reads again only from the last block on.
///
/// A text that does not start with the one before it, or another [styleSheet], is read from its start.
class GrowingMarkdown extends StatefulWidget {
  const GrowingMarkdown({
    super.key,
    required this.data,
    required this.styleSheet,
    required this.builders,
    required this.inlineSyntaxes,
    required this.bulletBuilder,
    required this.imageBuilder,
    required this.onTapLink,
    required this.softLineBreak,
  });

  final String data;

  /// Every style, as nothing is taken from a theme for one left unset; the text scale is the surroundings'.
  final MarkdownStyleSheet styleSheet;

  /// Like [inlineSyntaxes] and [softLineBreak], a change of it is seen when [data] changes, and then everything is read again. Equal
  /// ones are unchanged.
  final Map<String, MarkdownElementBuilder> builders;
  final List<md.InlineSyntax> inlineSyntaxes;
  final MarkdownBulletBuilder bulletBuilder;
  final MarkdownImageBuilder imageBuilder;
  final MarkdownTapLinkCallback onTapLink;
  final bool softLineBreak;

  @override
  State<GrowingMarkdown> createState() => GrowingMarkdownState();
}

/// Blocks of the text, from one that starts after a blank line up to the next such one.
class _Part {
  _Part(this.start, this.end, this.asked, this.links, this.children);

  /// Where it is in the text.
  final int start, end;

  /// The labels its text looked for among the link references, found or not.
  final Set<String> asked;
  final List<GestureRecognizer> links;
  final List<Widget> children;

  void dispose() {
    for (final link in links) {
      link.dispose();
    }
  }
}

class GrowingMarkdownState extends State<GrowingMarkdown> implements MarkdownBuilderDelegate {
  /// All but the last are closed: what is written after them changes nothing in them but where a link reference leads.
  final List<_Part> _parts = [];

  /// The widget of each [_together] parts by their place, for those that did not change since it was made; null for parts that draw
  /// nothing.
  final Map<int, Widget?> _groups = {};

  /// A group is painted apart from the others, as a change in one block paints all that are painted with it. A part stays in the
  /// group it was first in, so its widgets keep their state.
  static const _together = 32;

  /// The link references the closed parts define, and all there are.
  Map<String, md.LinkReference> _closedReferences = {}, _references = {};

  /// What the parts were read with.
  late GrowingMarkdown _read;
  late MarkdownStyleSheet _style;
  late Widget _gap;

  List<GestureRecognizer> _links = [];

  /// How many parts were read since the state was made.
  @visibleForTesting
  int partsRead = 0;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _startOver();
  }

  @override
  void didUpdateWidget(GrowingMarkdown oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.styleSheet != oldWidget.styleSheet) return _startOver();
    if (widget.data == oldWidget.data) return;
    final grew =
        widget.data.startsWith(oldWidget.data) &&
        widget.softLineBreak == _read.softLineBreak &&
        listEquals(widget.inlineSyntaxes, _read.inlineSyntaxes) &&
        mapEquals(widget.builders, _read.builders);
    grew ? _readOn() : _startOver();
  }

  @override
  void dispose() {
    _clear();
    super.dispose();
  }

  void _clear() {
    for (final part in _parts) {
      part.dispose();
    }
    _parts.clear();
    _groups.clear();
    _closedReferences = {};
    _references = {};
  }

  void _startOver() {
    _clear();
    _read = widget;
    _style = widget.styleSheet.copyWith(textScaler: MediaQuery.textScalerOf(context));
    _gap = SizedBox(height: _style.blockSpacing);
    _readOn();
  }

  /// Reads the text from the start of the last part, which is open.
  void _readOn() {
    final text = widget.data;
    var start = 0;
    if (_parts.isNotEmpty) {
      start = (_parts.removeLast()..dispose()).start;
      _groups.remove(_parts.length ~/ _together);
    }

    final document = _Document(widget.inlineSyntaxes, _closedReferences);
    final read = <(int, List<md.Node>)>[];
    var closed = _closedReferences.length;
    for (List<_Line>? lines = _linesOf(text, start); lines != null; ) {
      final blocks = document.readPart(lines, text.length);
      final next = document.next;
      read.add((next?.start ?? text.length, blocks));
      if (next != null) closed = document.linkReferences.length;
      lines = next == null ? null : lines.sublist(next.index - lines.first.index);
    }
    if (document.footnoteReferences.isNotEmpty) return _readWhole();

    final before = _references;
    _references = document.linkReferences.all;
    _closedReferences = Map.fromEntries(_references.entries.take(closed));
    final changed = {
      for (final label in {...before.keys, ..._references.keys})
        if (!_same(before[label], _references[label])) label,
    };
    if (changed.isNotEmpty) {
      for (final (index, part) in _parts.indexed) {
        if (!part.asked.any(changed.contains)) continue;
        part.dispose();
        final again = _Document(widget.inlineSyntaxes, _references);
        _parts[index] = _partOf(part.start, part.end, again.readAll(_linesOf(text.substring(0, part.end), part.start)), again);
        _groups.remove(index ~/ _together);
      }
    }

    for (final (end, blocks) in read) {
      _parts.add(_partOf(start, end, blocks, document));
      start = end;
    }
  }

  /// Reads the text as one part: footnotes are numbered through the whole of it and drawn at its end.
  void _readWhole() {
    _clear();
    final text = widget.data;
    final document = _Document(widget.inlineSyntaxes, const {});
    _parts.add(_build(0, text.length, document.parseLineList(_linesOf(text, 0)), document));
  }

  _Part _partOf(int start, int end, List<md.Node> blocks, _Document document) {
    document.linkReferences.asked = {};
    document.readInline(blocks);
    return _build(start, end, blocks, document);
  }

  _Part _build(int start, int end, List<md.Node> nodes, _Document document) {
    partsRead++;
    _links = [];
    final children = MarkdownBuilder(
      delegate: this,
      selectable: false,
      styleSheet: _style,
      imageDirectory: null,
      imageBuilder: widget.imageBuilder,
      checkboxBuilder: null,
      bulletBuilder: widget.bulletBuilder,
      builders: widget.builders,
      paddingBuilders: const {},
      listItemCrossAxisAlignment: MarkdownListItemCrossAxisAlignment.baseline,
      fitContent: true,
      softLineBreak: widget.softLineBreak,
    ).build(nodes);
    return _Part(start, end, document.linkReferences.asked, _links, children);
  }

  @override
  GestureRecognizer createLink(String text, String? href, String title) {
    final link = TapGestureRecognizer()..onTap = () => widget.onTapLink(text, href, title);
    _links.add(link);
    return link;
  }

  @override
  TextSpan formatText(MarkdownStyleSheet styleSheet, String code) =>
      TextSpan(style: styleSheet.code, text: code.replaceAll(RegExp(r'\n$'), ''));

  @override
  Widget build(BuildContext context) => _column([
    for (var at = 0; at < _parts.length; at += _together) [?_groups.putIfAbsent(at ~/ _together, () => _group(_parts.skip(at).take(_together)))],
  ]);

  Widget? _group(Iterable<_Part> parts) => parts.every((part) => part.children.isEmpty)
      ? null
      : RepaintBoundary(child: _column([for (final part in parts) part.children]));

  /// [blocks] under each other, as a [MarkdownBody] lays out its own.
  Widget _column(List<List<Widget>> blocks) {
    final children = <Widget>[];
    for (final some in blocks) {
      if (some.isEmpty) continue;
      if (children.isNotEmpty) children.add(_gap);
      children.addAll(some);
    }
    if (children.length == 1) return children.single;
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: children);
  }
}

bool _same(md.LinkReference? a, md.LinkReference? b) => a?.destination == b?.destination && a?.title == b?.title;

/// A line of the text itself, not one the parser made for what is inside a block.
class _Line extends md.Line {
  _Line(super.content, this.index, this.start);

  final int index;
  final int start;
  int get end => start + content.length;
}

List<_Line> _linesOf(String text, int start) {
  final lines = <_Line>[];
  for (final content in LineSplitter.split(text.substring(start))) {
    final line = _Line(content, lines.length, start);
    lines.add(line);
    start = line.end + (text.startsWith('\r\n', line.end) ? 2 : 1);
  }
  return lines;
}

/// The Markdown a [MarkdownBody] reads, telling where a part of it ends and which link references its text looks for.
class _Document extends md.Document {
  _Document(List<md.InlineSyntax> inlineSyntaxes, Map<String, md.LinkReference> references)
    : this._(inlineSyntaxes, _References({...references}), _PartSyntax());

  _Document._(List<md.InlineSyntax> inlineSyntaxes, this.linkReferences, this._part)
    : super(
        blockSyntaxes: [_part],
        inlineSyntaxes: inlineSyntaxes,
        extensionSet: md.ExtensionSet.gitHubFlavored,
        encodeHtml: false,
      );

  @override
  // ignore: overridden_fields
  final _References linkReferences;
  final _PartSyntax _part;

  /// Where the part after the last one read starts, null at the end of the text.
  _Line? get next => _part.next;

  /// The blocks of the first part of [lines], their text not read yet; [end] is where the text ends.
  List<md.Node> readPart(List<_Line> lines, int end) {
    _part
      ..lines = lines
      ..end = end
      ..next = null;
    return readAll(lines);
  }

  /// The blocks of [lines], their text not read yet.
  List<md.Node> readAll(List<_Line> lines) => md.BlockParser(lines, this).parseLines();

  /// Reads the text in [nodes], which a later definition can be for, so it comes after all the blocks.
  void readInline(List<md.Node> nodes) {
    for (var i = 0; i < nodes.length; i++) {
      final node = nodes[i];
      if (node is md.UnparsedContent) {
        final inline = parseInline(node.textContent);
        nodes.replaceRange(i, i + 1, inline);
        i += inline.length - 1;
      } else if (node is md.Element && node.children != null) {
        readInline(node.children!);
      }
    }
  }
}

class _References extends MapBase<String, md.LinkReference> {
  _References(this.all);

  final Map<String, md.LinkReference> all;
  Set<String> asked = {};

  @override
  md.LinkReference? operator [](Object? key) {
    if (key is String) asked.add(key);
    return all[key];
  }

  @override
  void operator []=(String key, md.LinkReference value) => all[key] = value;
  @override
  Iterable<String> get keys => all.keys;
  @override
  void clear() => all.clear();
  @override
  md.LinkReference? remove(Object? key) => all.remove(key);
}

/// Ends a part before a block of the text itself (not one inside a list or a quote) that follows a blank line, by taking the rest of
/// the lines. The parser asks about a line that follows a blank one only when what came before has ended there: a block that goes on
/// across blank lines (a list, a fence, an HTML block) takes such a line without asking. So what the parser made of the lines before
/// it depends on them and on this line alone.
class _PartSyntax extends md.BlockSyntax {
  List<_Line>? lines;
  int end = 0;
  _Line? next;

  // A footnote asks the patterns alone whether a line ends it.
  static final _never = RegExp(r'(?!)');

  @override
  RegExp get pattern => _never;

  @override
  bool canParse(md.BlockParser parser) {
    final lines = this.lines;
    if (lines == null || !identical(parser.lines, lines)) return false;
    final line = parser.current as _Line;
    final at = line.index - lines.first.index;
    // The last line of the text can still become another, such as an item that goes on with the list before it.
    return at > 0 && !line.isBlankLine && lines[at - 1].isBlankLine && line.end != end;
  }

  @override
  md.Node? parse(md.BlockParser parser) {
    next = parser.current as _Line;
    while (!parser.isDone) {
      parser.advance();
    }
    return null;
  }
}
