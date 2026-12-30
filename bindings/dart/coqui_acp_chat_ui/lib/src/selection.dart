import 'package:material_ui/material_ui.dart';
import 'package:flutter/rendering.dart' show Selectable, SelectedContent;

/// Blocks of a conversation that the selection copies on lines of their own: what a [SelectionArea] copies from the text widgets
/// under it is their text laid end to end, so a paragraph, a code block and the next message would run together.
///
/// The text of the selected children is joined with [join], and [lead] comes first. The area's own copy takes the whole text's
/// ends off, so a lead before the first block or after the last one never reaches the clipboard.
///
/// A child that is a container of its own is one text, unless [nested]: then what it holds is joined with [join] too, where it
/// says no other words than theirs. caney's Markdown reader has a container for each block, and a whole list is one block.
class SelectionBlock extends StatefulWidget {
  const SelectionBlock({super.key, this.lead = '', this.join = '\n', this.nested = false, required this.child});

  /// Written before the block's text.
  final String lead;

  /// Written between one selected child's text and the next one's.
  final String join;

  /// Whether what is in a selected child's own container is joined with [join] as well.
  final bool nested;
  final Widget child;

  @override
  State<SelectionBlock> createState() => _SelectionBlockState();
}

class _SelectionBlockState extends State<SelectionBlock> {
  late final _BlockDelegate _delegate = _BlockDelegate(widget.lead, widget.join, widget.nested);

  @override
  void dispose() {
    _delegate.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SelectionContainer(delegate: _delegate, child: widget.child);
}

class _BlockDelegate extends StaticSelectionContainerDelegate {
  _BlockDelegate(this.lead, this.join, this.nested);

  final String lead;
  final String join;
  final bool nested;

  /// The children not yet put in their place among the others, each with whether it comes after all of them once that is known.
  final Map<Selectable, bool?> _added = Map.identity();

  /// The others, in order.
  List<Selectable> _placed = const [];

  @override
  void add(Selectable selectable) {
    _added[selectable] = null;
    super.add(selectable);
  }

  @override
  void remove(Selectable selectable) {
    _added.remove(selectable);
    super.remove(selectable);
  }

  @override
  void didChangeSelectables() {
    // The class this extends leaves out of the selection a new child that is put right before the selection's last one.
    final edges = [currentSelectionStartIndex, currentSelectionEndIndex]..sort();
    for (var at = edges.first + 1; _added.isNotEmpty && edges.first >= 0 && at < edges.last; at++) {
      if (_added.containsKey(selectables[at])) ensureChildUpdated(selectables[at]);
    }
    _added.clear();
    _placed = selectables;
    super.didChangeSelectables();
  }

  /// A new child is compared with each of the others, which finds where both are on the screen every time, and a growing text can
  /// have a thousand. One that comes after the last comes after them all.
  @override
  Comparator<Selectable> get compareOrder {
    final order = super.compareOrder;
    return (a, b) {
      if (_added.isEmpty || !_added.containsKey(b) || _added.containsKey(a)) return order(a, b);
      return (_added[b] ??= order(_placed.last, b) < 0) ? -1 : order(a, b);
    };
  }

  @override
  SelectedContent? getSelectedContent() {
    final parts = [for (final selectable in selectables) ..._partsOf(selectable)];
    if (parts.isEmpty) return null;
    return SelectedContent(plainText: lead + parts.join(join));
  }

  List<String> _partsOf(Selectable selectable) {
    final text = selectable.getSelectedContent()?.plainText;
    if (text == null) return const [];
    if (nested) {
      if (selectable case State(widget: SelectionContainer(delegate: final MultiSelectableSelectionContainerDelegate inner))) {
        final parts = [for (final each in inner.selectables) ..._partsOf(each)];
        if (parts.join() == text) return parts;
      }
    }
    return [text];
  }
}
