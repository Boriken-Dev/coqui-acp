import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';

import 'changes_test.dart' show edits;
import 'fixtures.dart';

/// Records each call and marks its line, so a test sees which lines went through the hook and with what.
class _Marker {
  final calls = <(String, String?)>[];
  static const mark = Color(0xFF00AA00);

  TextSpan call(String line, String? path, TextStyle style) {
    calls.add((line, path));
    return TextSpan(text: line, style: const TextStyle(color: mark));
  }
}

ChatLook withSpans(CodeSpans? spans) {
  final base = theme().extension<ChatLook>()!;
  return base.copyWith(codeSpans: spans);
}

/// The colours of the text spans under [of].
Iterable<Color?> colours(WidgetTester tester, Finder of) => tester
    .widgetList<RichText>(find.descendant(of: of, matching: find.byType(RichText)))
    .expand((rich) => _leaves(rich.text))
    .map((span) => span.style?.color);

Iterable<TextSpan> _leaves(InlineSpan span) sync* {
  if (span is TextSpan) {
    if (span.text != null) yield span;
    for (final child in span.children ?? const <InlineSpan>[]) {
      yield* _leaves(child);
    }
  }
}

void main() {
  testWidgets('ChangesPane draws each shown line through the hook with its file path', (tester) async {
    final marker = _Marker();
    await tester.pumpWidget(host(
      ChangesPane(files: changesOf(edits()), isViewed: (_) => false, onViewed: (_, _) {}, onComment: (_) {}, onClose: () {}),
      look: withSpans(marker.call),
    ));
    expect(marker.calls.where((call) => call.$2 == 'src/calc.js').map((call) => call.$1).toList(), containsAll(['one', 'two', '2', 'three']));
    expect(marker.calls.where((call) => call.$2 == 'src/new.js').map((call) => call.$1), containsAll(['fresh']));
    expect(colours(tester, find.byKey(const ValueKey('line src/new.js new 1'))), contains(_Marker.mark));
    expect(find.textContaining('+ fresh'), findsOneWidget);
  });

  test('copyWith keeps the hook and lerp keeps the nearer one', () {
    final marker = _Marker();
    final look = withSpans(marker.call);
    expect(look.copyWith(radius: 3).codeSpans, same(look.codeSpans));
    expect(look.lerp(withSpans(null), 0.2).codeSpans, isNotNull);
    expect(look.lerp(withSpans(null), 0.8).codeSpans, isNull);
  });
}
