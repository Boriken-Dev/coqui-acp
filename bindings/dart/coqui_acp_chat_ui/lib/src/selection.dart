import 'package:material_ui/material_ui.dart';
import 'package:flutter/rendering.dart' show Selectable, SelectedContent;
import 'package:flutter/scheduler.dart' show SchedulerBinding;

/// Blocks of a conversation that the selection copies on lines of their own: what a [SelectionArea] copies from the text widgets
/// under it is their text laid end to end, so a paragraph, a code block and the next message would run together.
///
/// The text of the selected children is joined with [join], and [lead] comes first. The area's own copy takes the whole text's
/// ends off, so a lead before the first block or after the last one never reaches the clipboard.
class SelectionBlock extends StatefulWidget {
  const SelectionBlock({super.key, this.lead = '', this.join = '\n', required this.child});

  /// Written before the block's text.
  final String lead;

  /// Written between one selected child's text and the next one's.
  final String join;
  final Widget child;

  @override
  State<SelectionBlock> createState() => _SelectionBlockState();
}

class _SelectionBlockState extends State<SelectionBlock> {
  late final _BlockDelegate _delegate = _BlockDelegate(widget.lead, widget.join);

  @override
  void dispose() {
    _delegate.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SelectionContainer(delegate: _delegate, child: widget.child);
}

class _BlockDelegate extends StaticSelectionContainerDelegate {
  _BlockDelegate(this.lead, this.join);

  final String lead;
  final String join;

  /// The children not yet put in their place among the others, each with whether it comes after all of them once that is known.
  final Map<Selectable, bool?> _added = Map.identity();

  /// The others, in order.
  List<Selectable> _placed = const [];

  @override
  void add(Selectable selectable) {
    _added[selectable] = null;
    super.add(selectable);
    _askForFrame();
  }

  /// A container is made known to the one around it a level at a time, and every third level waits for the next frame, which
  /// Flutter does not ask for: on a page that stands still nothing could be selected.
  void _askForFrame() => SchedulerBinding.instance.ensureVisualUpdate();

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
    _askForFrame();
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
    final parts = <String>[
      for (final selectable in selectables)
        if (selectable.getSelectedContent() case final SelectedContent content) content.plainText,
    ];
    if (parts.isEmpty) return null;
    return SelectedContent(plainText: lead + parts.join(join));
  }
}
