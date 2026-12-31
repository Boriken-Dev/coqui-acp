import 'package:caney/diff.dart';
// The permission card with the answers laid out once first (`PermissionLayout.onceFirst`): its answers, its rows, its presses, its wrapped
// lines, its words and its colours.
import 'dart:math' as math;
import 'dart:ui' show Tristate;

import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fixtures.dart';

AcpPermissionOption option(String id, String kind, [String? name]) => AcpPermissionOption(optionId: id, name: name ?? id, kind: kind);

const diff = ToolDiff(path: 'src/calc.js', oldText: 'return a - b;', newText: 'return a + b;');

final all = [
  option('once', 'allow_once', 'Allow once'),
  option('always', 'allow_always', 'Always allow, remembered by Claude'),
  option('no', 'reject_once', 'No'),
  option('never', 'reject_always', 'Never allow'),
];

Widget app(Widget child, {double scale = 1, Brightness brightness = Brightness.dark, Size size = const Size(1000, 900)}) => MaterialApp(
  theme: theme(brightness: brightness),
  builder: (context, child) => MediaQuery(data: MediaQuery.of(context).copyWith(textScaler: TextScaler.linear(scale)), child: child!),
  home: Scaffold(body: Align(alignment: Alignment.bottomCenter, child: SingleChildScrollView(child: child))),
);

PermissionCard card({
  List<AcpPermissionOption>? options,
  ValueChanged<AcpPermissionOption>? onChoose,
  List<LastingAnswer> lasting = const [],
  Listenable? refused,
  ToolDiff? diff,
  String? detail,
  String title = 'Edit src/calc.js',
  int more = 0,
  PermissionWords words = const PermissionWords(),
  String? denyLabel,
  Map<String, String> hints = const {},
  Object? request,
}) => PermissionCard(
  agent: 'Claude',
  title: title,
  reason: 'Manual mode asks before each change',
  host: 'Canoa',
  options: options ?? all,
  onChoose: onChoose ?? (_) {},
  layout: PermissionLayout.onceFirst,
  request: request,
  lasting: lasting,
  refused: refused,
  changes: [?diff],
  detail: detail,
  more: more,
  words: words,
  denyLabel: denyLabel,
  answerHints: hints,
);

Future<void> size(WidgetTester tester, double w, [double h = 800]) async {
  tester.view.physicalSize = Size(w, h);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
}

const primary = Key('permission-primary');
const deny = Key('permission-deny');
const more = Key('permission-more');

/// Whether the focus is on a control that answers: an answer button or a row of the lasting ones.
bool onAnAnswer() {
  final focus = FocusManager.instance.primaryFocus;
  final context = focus?.context;
  if (context == null) return false;
  var found = false;
  bool test(Element e) {
    final key = e.widget.key;
    if (key is Key && key == primary || key == deny) found = true;
    if (key is ValueKey<String> && (key.value.startsWith('choice-') || key.value.startsWith('answer-'))) found = true;
    return !found;
  }
  if (!test(context as Element)) return true;
  context.visitAncestorElements(test);
  return found;
}

double luminance(Color c) => c.computeLuminance();
double contrast(Color a, Color b) {
  final x = luminance(a), y = luminance(b);
  return (math.max(x, y) + 0.05) / (math.min(x, y) + 0.05);
}

void main() {
  testWidgets('two requests alike in a row: the second has its answers on', (tester) async {
    await size(tester, 1000);
    final given = <String>[];
    await tester.pumpWidget(app(card(request: 1, onChoose: (o) => given.add(o.optionId))));
    await tester.tap(find.byKey(primary));
    await tester.pump();
    expect(tester.widget<ButtonStyleButton>(find.byKey(primary)).onPressed, isNull, reason: 'the first is on its way');
    await tester.pumpWidget(app(card(request: 1, onChoose: (o) => given.add(o.optionId))));
    expect(tester.widget<ButtonStyleButton>(find.byKey(primary)).onPressed, isNull, reason: 'drawn again, it still is');
    await tester.pumpWidget(app(card(request: 2, onChoose: (o) => given.add(o.optionId))));
    await tester.tap(find.byKey(primary));
    await tester.pump();
    expect(given, ['once', 'once']);
  });

  testWidgets('without a name for the request, one fewer waiting is another request', (tester) async {
    await size(tester, 1000);
    await tester.pumpWidget(app(card(more: 1)));
    await tester.tap(find.byKey(primary));
    await tester.pump();
    await tester.pumpWidget(app(card()));
    expect(tester.widget<ButtonStyleButton>(find.byKey(primary)).onPressed, isNotNull);
  });

  testWidgets('the answer that allows once says so, whatever the agent calls it; several keep their names', (tester) async {
    await size(tester, 1000);
    await tester.pumpWidget(app(card(options: [option('y', 'allow_once', 'Yes'), option('n', 'reject_once', 'No')])));
    expect(find.descendant(of: find.byKey(primary), matching: find.text('Allow once')), findsOneWidget);
    expect(find.byTooltip('Yes'), findsOneWidget);
    await tester.pumpWidget(app(card(options: [option('a', 'allow_once', 'Run it'), option('b', 'allow_once', 'Run it in a sandbox'), option('n', 'reject_once', 'No')])));
    expect(find.descendant(of: find.byKey(primary), matching: find.text('Run it')), findsOneWidget);
    expect(find.text('Allow once'), findsNothing);
  });

  group('the layout', () {
    testWidgets('allow once is the filled button, Deny stands beside it, and More choices is at the start', (tester) async {
      await size(tester, 1000);
      await tester.pumpWidget(app(card(hints: const {'reject_once': 'Ctrl+Shift+R', 'allow_once': 'Ctrl+Shift+A'})));
      expect(find.descendant(of: find.byKey(primary), matching: find.text('Allow once')), findsOneWidget);
      expect(find.byType(FilledButton), findsOneWidget);
      expect(find.byKey(deny), findsOneWidget);
      expect(find.text('Deny'), findsOneWidget);
      expect(tester.getTopLeft(find.byKey(more)).dx, lessThan(tester.getTopLeft(find.byKey(deny)).dx));
      expect(tester.getTopLeft(find.byKey(deny)).dx, lessThan(tester.getTopLeft(find.byKey(primary)).dx));
      expect(find.text('Ctrl+Shift+A'), findsOneWidget);
    });

    testWidgets('the host words Deny', (tester) async {
      await tester.pumpWidget(app(card(denyLabel: 'Deny and stop')));
      expect(find.descendant(of: find.byKey(deny), matching: find.text('Deny and stop')), findsOneWidget);
    });

    testWidgets('where the agent offers no allow once and its answers allow for good, none is filled and they stand as named', (tester) async {
      final chosen = <String>[];
      await tester.pumpWidget(app(card(
        options: [option('always', 'allow_always', 'Always allow here'), option('no', 'reject_once', 'No')],
        onChoose: (o) => chosen.add(o.optionId),
      )));
      expect(find.byKey(primary), findsNothing);
      expect(find.byType(FilledButton), findsNothing);
      expect(find.descendant(of: find.byKey(const Key('answer-allow_always')), matching: find.text('Always allow here')), findsOneWidget);
      expect(find.byKey(more), findsNothing, reason: 'nothing else to show');
      await tester.tap(find.byKey(const Key('answer-allow_always')));
      expect(chosen, ['always']);
    });

    testWidgets('a lasting answer that is not allow once is never the filled one', (tester) async {
      await tester.pumpWidget(app(card(options: [option('a', 'allow_always', 'Always'), option('n', 'reject_always', 'Never')])));
      expect(find.byType(FilledButton), findsNothing);
    });

    testWidgets('the layout is the card\'s own words and look unless the host asks: the default has no new part', (tester) async {
      await tester.pumpWidget(app(PermissionCard(agent: 'Claude', title: 'Edit calc.js', options: all, onChoose: (_) {}, lasting: [LastingAnswer(label: 'x', reach: 'y', onPressed: () => true)])));
      expect(find.byKey(const Key('permission-choices')), findsNothing);
      expect(find.text('x'), findsNothing);
      expect(find.byKey(const Key('permission-primary')), findsOneWidget);
      expect(find.descendant(of: find.byKey(primary), matching: find.text('Always allow, remembered by Claude')), findsOneWidget);
    });

    testWidgets('several requests say "1 of 3", in the host\'s words', (tester) async {
      await tester.pumpWidget(app(card(more: 2)));
      expect(find.text('1 of 3'), findsOneWidget);
      await tester.pumpWidget(app(card(more: 2, words: PermissionWords(position: (n, t) => '$n / $t'))));
      expect(find.text('1 / 3'), findsOneWidget);
      await tester.pumpWidget(app(card()));
      expect(find.byKey(const Key('permission-position')), findsNothing);
    });
  });

  group('More choices', () {
    final unknown = option('x', 'allow_with_edits', 'Allow with my edits');
    Future<void> opened(WidgetTester tester, {List<LastingAnswer> lasting = const []}) async {
      await tester.pumpWidget(app(card(options: [...all, unknown], lasting: lasting)));
      await tester.tap(find.byKey(more));
      await tester.pump();
    }

    testWidgets('a row for each lasting answer, each of an unknown kind and each of the host, between what is asked and the answers', (tester) async {
      await size(tester, 1000);
      await opened(tester, lasting: [LastingAnswer(label: 'Always allow edits in ledger', reach: 'You read the rule before it is saved.', onPressed: () => true)]);
      for (final id in ['always', 'never', 'x', 'lasting-0']) {
        expect(find.byKey(Key('choice-$id')), findsOneWidget, reason: id);
      }
      expect(find.byKey(const Key('choice-once')), findsNothing);
      final panel = tester.getRect(find.byKey(const Key('permission-choices')));
      expect(panel.top, greaterThan(tester.getBottomLeft(find.byKey(const Key('permission-detail')).evaluate().isEmpty ? find.text('Manual mode asks before each change') : find.byKey(const Key('permission-detail'))).dy));
      expect(panel.bottom, lessThan(tester.getTopLeft(find.byKey(primary)).dy));
      expect(tester.getSize(find.byKey(const Key('choice-always'))).height, greaterThanOrEqualTo(56));
    });

    testWidgets('each row says how far it reaches, and a screen reader hears it with the row', (tester) async {
      final handle = tester.ensureSemantics();
      await opened(tester, lasting: [LastingAnswer(label: 'Always allow edits in ledger', reach: 'You read the rule before it is saved.', onPressed: () => true)]);
      expect(find.text('Canoa cannot see or undo what Claude keeps.'), findsNWidgets(3));
      expect(find.text('You read the rule before it is saved.'), findsOneWidget);
      final agentRow = tester.getSemantics(find.byKey(const Key('choice-always')));
      expect(agentRow.label, contains('Always allow, remembered by Claude'));
      expect(agentRow.label, contains('Canoa cannot see or undo what Claude keeps.'));
      expect(agentRow.label.indexOf('Always allow'), lessThan(agentRow.label.indexOf('cannot see')));
      final hostRow = tester.getSemantics(find.byKey(const Key('choice-lasting-0')));
      expect(hostRow.label, contains('Always allow edits in ledger'));
      expect(hostRow.label, contains('You read the rule before it is saved.'));
      handle.dispose();
    });

    testWidgets('with no lasting answer it is not drawn', (tester) async {
      await tester.pumpWidget(app(card(options: [option('once', 'allow_once'), option('no', 'reject_once')])));
      expect(find.byKey(more), findsNothing);
    });

    testWidgets('expanded or collapsed is announced', (tester) async {
      final handle = tester.ensureSemantics();
      await tester.pumpWidget(app(card()));
      final closed = find.semantics.byLabel('More choices').evaluate().single;
      expect(closed.label, 'More choices');
      expect(closed.flagsCollection.isExpanded, Tristate.isFalse);
      await tester.tap(find.byKey(more));
      await tester.pump();
      expect(find.semantics.byLabel('More choices').evaluate().single.flagsCollection.isExpanded, Tristate.isTrue);
      handle.dispose();
    });

    testWidgets('arrows move between the rows and the button; Escape closes the rows alone', (tester) async {
      var escapes = 0;
      final focus = FocusNode();
      addTearDown(focus.dispose);
      await tester.pumpWidget(app(Focus(
        focusNode: focus,
        onKeyEvent: (_, event) {
          if (event is KeyDownEvent && event.logicalKey == LogicalKeyboardKey.escape) escapes++;
          return KeyEventResult.ignored;
        },
        child: card(),
      )));
      // Focus the button directly, as a keyboard user does by tabbing to it.
      tester.widget<TextButton>(find.byKey(more)).focusNode!.requestFocus();
      await tester.pump();
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      expect(find.byKey(const Key('permission-choices')), findsOneWidget);
      expect(tester.widget<TextButton>(find.byKey(more)).focusNode!.hasPrimaryFocus, isTrue, reason: 'opening does not move the focus to an answer');
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
      expect(FocusManager.instance.primaryFocus?.debugLabel, 'permission-choice-1');
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
      expect(FocusManager.instance.primaryFocus?.debugLabel, 'permission-choice-0');
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
      expect(FocusManager.instance.primaryFocus?.debugLabel, 'permission-choice-1');
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
      expect(tester.widget<TextButton>(find.byKey(more)).focusNode!.hasPrimaryFocus, isTrue);
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      await tester.pump();
      expect(find.byKey(const Key('permission-choices')), findsNothing);
      expect(tester.widget<TextButton>(find.byKey(more)).focusNode!.hasPrimaryFocus, isTrue);
      expect(escapes, 0, reason: 'the host never saw the Escape that closed it');
      await tester.sendKeyEvent(LogicalKeyboardKey.escape);
      expect(escapes, 1, reason: 'a closed card leaves Escape to the host');
    });

    testWidgets('a row of the agent answers once, and a host row of a dialog that is closed answers nothing', (tester) async {
      final chosen = <String>[];
      var presses = 0;
      await tester.pumpWidget(app(card(
        onChoose: (o) => chosen.add(o.optionId),
        lasting: [LastingAnswer(label: 'Rule', reach: 'A rule.', onPressed: () => presses++ > 0)],
      )));
      await tester.tap(find.byKey(more));
      await tester.pump();
      await tester.tap(find.byKey(const Key('choice-lasting-0')));
      await tester.pump();
      expect(presses, 1);
      expect(find.byType(CircularProgressIndicator), findsNothing, reason: 'nothing was answered');
      expect(tester.widget<FilledButton>(find.byKey(primary)).onPressed, isNotNull);
      await tester.tap(find.byKey(const Key('choice-lasting-0')));
      await tester.pump();
      expect(find.byType(CircularProgressIndicator), findsOneWidget);
      expect(tester.widget<FilledButton>(find.byKey(primary)).onPressed, isNull);
      expect(chosen, isEmpty);
    });
  });

  group('presses', () {
    testWidgets('the first press switches every answer off and the pressed one shows progress; the host taking the card away ends it', (tester) async {
      final chosen = <String>[];
      await tester.pumpWidget(app(card(onChoose: (o) => chosen.add(o.optionId))));
      await tester.tap(find.byKey(more));
      await tester.pump();
      await tester.tap(find.byKey(primary));
      await tester.pump();
      expect(chosen, ['once']);
      expect(tester.widget<FilledButton>(find.byKey(primary)).onPressed, isNull);
      expect(tester.widget<OutlinedButton>(find.byKey(deny)).onPressed, isNull);
      expect(tester.widget<TextButton>(find.byKey(more)).onPressed, isNull);
      expect(find.descendant(of: find.byKey(primary), matching: find.byType(CircularProgressIndicator)), findsOneWidget);
      expect(find.descendant(of: find.byKey(deny), matching: find.byType(CircularProgressIndicator)), findsNothing);
      expect(find.text('Sending your answer…'), findsOneWidget);
      // A row of the open list is off too.
      await tester.tap(find.byKey(const Key('choice-always')), warnIfMissed: false);
      expect(chosen, ['once']);
    });

    testWidgets('two quick presses send one answer', (tester) async {
      final chosen = <String>[];
      await tester.pumpWidget(app(card(onChoose: (o) => chosen.add(o.optionId))));
      await tester.tap(find.byKey(primary));
      await tester.tap(find.byKey(primary)); // no frame between them
      await tester.tap(find.byKey(deny), warnIfMissed: false);
      await tester.pump();
      await tester.tap(find.byKey(primary));
      expect(chosen, ['once']);
    });

    testWidgets('a refusal brings the answers back, says so, and a second try may be pressed', (tester) async {
      final chosen = <String>[];
      final refused = ChangeNotifier();
      addTearDown(refused.dispose);
      await tester.pumpWidget(app(card(onChoose: (o) => chosen.add(o.optionId), refused: refused)));
      await tester.tap(find.byKey(deny));
      await tester.pump();
      expect(find.byKey(const Key('permission-refused')), findsNothing);
      // ignore: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
      refused.notifyListeners();
      await tester.pump();
      expect(find.text('Claude did not take the answer. Try again.'), findsOneWidget);
      expect(find.byType(CircularProgressIndicator), findsNothing);
      await tester.tap(find.byKey(primary));
      expect(chosen, ['no', 'once']);
    });

    testWidgets('a different request starts clean', (tester) async {
      await tester.pumpWidget(app(card()));
      await tester.tap(find.byKey(primary));
      await tester.pump();
      await tester.pumpWidget(app(card(title: 'Run ls', options: [option('o2', 'allow_once', 'Yes'), option('n2', 'reject_once', 'No')])));
      expect(tester.widget<FilledButton>(find.byKey(primary)).onPressed, isNotNull);
    });
  });

  group('the focus', () {
    final onlyLasting = [option('always', 'allow_always', 'Always allow here'), option('never', 'reject_always', 'Never'), option('no', 'reject_once', 'No')];

    testWidgets('the card takes no focus when it appears, with no allow once among its answers', (tester) async {
      await tester.pumpWidget(app(card(options: onlyLasting)));
      expect(FocusManager.instance.primaryFocus?.debugLabel, isNot(startsWith('permission')));
      expect(onAnAnswer(), isFalse);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pump();
      expect(find.byType(CircularProgressIndicator), findsNothing, reason: 'Enter and Space with nothing focused answer nothing');
    });

    testWidgets('with an allow once among its answers nothing is focused either, and Enter answers nothing', (tester) async {
      final chosen = <String>[];
      await tester.pumpWidget(app(card(onChoose: (o) => chosen.add(o.optionId))));
      expect(FocusManager.instance.primaryFocus?.debugLabel, isNot(startsWith('permission')));
      expect(onAnAnswer(), isFalse);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      expect(chosen, isEmpty);
    });

    testWidgets('it does not land on an answer when the card changes either', (tester) async {
      await tester.pumpWidget(app(card(options: onlyLasting)));
      await tester.tap(find.byKey(more));
      await tester.pump();
      tester.widget<TextButton>(find.byKey(more)).focusNode!.requestFocus();
      await tester.pump();
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp); // into the last row
      expect(onAnAnswer(), isTrue, reason: 'the person moved there');
      await tester.pumpWidget(app(card(title: 'Run ls', options: [option('b', 'allow_always', 'Always allow Bash'), option('c', 'reject_always', 'Never'), option('d', 'reject_once', 'No')])));
      await tester.pump();
      expect(onAnAnswer(), isFalse);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      expect(find.byType(CircularProgressIndicator), findsNothing);
    });

    testWidgets('by keyboard alone: a pressed lasting answer that was refused leaves the focus on nothing that answers', (tester) async {
      final chosen = <String>[];
      final refused = ChangeNotifier();
      addTearDown(refused.dispose);
      await tester.pumpWidget(app(card(options: onlyLasting, refused: refused, onChoose: (o) => chosen.add(o.optionId))));
      // Tab walks the buttons; stop on the lasting answer and give it, deliberately.
      for (var i = 0; i < 6 && !_onKey('answer-allow_always'); i++) {
        await tester.sendKeyEvent(LogicalKeyboardKey.tab);
        await tester.pump();
      }
      expect(_onKey('answer-allow_always'), isTrue);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      expect(chosen, ['always']);
      // ignore: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
      refused.notifyListeners();
      await tester.pump();
      await tester.pump();
      expect(onAnAnswer(), isFalse);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pump();
      expect(chosen, ['always'], reason: 'Enter and Space after the refusal answered nothing');
    });

    testWidgets('a refused row of More choices sends the focus back to the button', (tester) async {
      final refused = ChangeNotifier();
      addTearDown(refused.dispose);
      await tester.pumpWidget(app(card(refused: refused)));
      tester.widget<TextButton>(find.byKey(more)).focusNode!.requestFocus();
      await tester.pump();
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowUp);
      expect(_onKey('choice-never') || _onKey('choice-always'), isTrue);
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pump();
      // ignore: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
      refused.notifyListeners();
      await tester.pump();
      await tester.pump();
      expect(tester.widget<TextButton>(find.byKey(more)).focusNode!.hasPrimaryFocus, isTrue);
    });

    testWidgets('the focus of a person typing elsewhere is not taken by a refusal', (tester) async {
      final refused = ChangeNotifier();
      addTearDown(refused.dispose);
      final field = FocusNode();
      addTearDown(field.dispose);
      await tester.pumpWidget(app(Column(children: [TextField(focusNode: field), card(refused: refused)])));
      await tester.tap(find.byKey(primary));
      field.requestFocus();
      await tester.pump();
      // ignore: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
      refused.notifyListeners();
      await tester.pump();
      await tester.pump();
      expect(field.hasPrimaryFocus, isTrue);
    });
  });

  group('wrapped lines', () {
    const longLine = 'const total = rows.reduce((sum, row) => sum + row.quantity * row.unitPrice + row.taxAmount - row.discountAmount, 0);';
    final long = ToolDiff(path: 'src/export/totals.js', oldText: 'return a;\n', newText: '$longLine\nreturn b;\n');

    testWidgets('a changed line wraps with its sign in a column of its own, not cut and not scrolled sideways', (tester) async {
      await size(tester, 360);
      await tester.pumpWidget(app(card(diff: long)));
      expect(tester.takeException(), isNull);
      final view = find.byType(DiffView);
      expect(find.descendant(of: view, matching: find.byType(SingleChildScrollView)), findsNothing);
      final texts = find.descendant(of: view, matching: find.textContaining('const total', findRichText: true));
      expect(texts, findsOneWidget);
      final line = tester.getSize(texts);
      expect(line.height, greaterThan(24), reason: 'more than one line of text');
      expect(tester.getRect(texts).right, lessThanOrEqualTo(tester.getRect(view).right));
      final sign = tester.getRect(find.descendant(of: view, matching: find.text('+', findRichText: true)).first);
      expect(sign.right, lessThanOrEqualTo(tester.getRect(texts).left), reason: 'the sign has a column of its own, and the text hangs past it');
      expect(sign.left, lessThan(tester.getRect(texts).left));
    });

    testWidgets('the classic layout still scrolls its lines sideways', (tester) async {
      await tester.pumpWidget(app(PermissionCard(agent: 'Claude', title: 'Edit a', changes: [long], options: all, onChoose: (_) {})));
      expect(find.descendant(of: find.byType(DiffView), matching: find.byType(SingleChildScrollView)), findsWidgets);
    });

    testWidgets('a screen reader reads the change and its line number', (tester) async {
      final handle = tester.ensureSemantics();
      await tester.pumpWidget(app(card(diff: diff)));
      expect(find.bySemanticsLabel('Added, line 1: return a + b;'), findsOneWidget);
      expect(find.bySemanticsLabel('Removed, line 1: return a - b;'), findsOneWidget);
      handle.dispose();
    });

    testWidgets('a long command and a tool\'s arguments with no diff wrap too', (tester) async {
      await size(tester, 360);
      final command = 'flutter test --concurrency 1 --reporter expanded --dart-define=SOME_LONG_SETTING=${'x' * 90} test/permission_layout_test.dart';
      await tester.pumpWidget(app(card(title: 'Run flutter', detail: command)));
      expect(tester.takeException(), isNull);
      final text = find.descendant(of: find.byKey(const Key('permission-detail')), matching: find.byType(SelectableText));
      expect(tester.getSize(text).height, greaterThan(40));
      expect(tester.getRect(text).right, lessThanOrEqualTo(tester.getRect(find.byKey(const Key('permission-detail'))).right));
      await tester.pumpWidget(app(card(title: 'Call search', detail: '{\n  "query": "${'a long query ' * 12}",\n  "limit": 20\n}')));
      expect(tester.takeException(), isNull);
      expect(find.byType(SelectableText), findsNWidgets(4));
    });
  });

  group('the height', () {
    final tall = ToolDiff(path: 'a.js', oldText: List.generate(60, (i) => 'old $i').join('\n'), newText: List.generate(60, (i) => 'new $i').join('\n'));

    for (final (width, scale) in [(360.0, 1.0), (360.0, 2.0), (390.0, 2.0)]) {
      testWidgets('what is asked scrolls inside the card past its share, and the answers stay in view at $width wide and text at $scale', (tester) async {
        await size(tester, width, 640);
        await tester.pumpWidget(app(card(diff: tall, more: 1, hints: const {}), scale: scale));
        expect(tester.takeException(), isNull);
        final asked = find.byKey(const Key('permission-asked'));
        final scroll = tester.state<ScrollableState>(find.descendant(of: asked, matching: find.byType(Scrollable)).first);
        expect(scroll.position.maxScrollExtent, greaterThan(0));
        expect(tester.getSize(asked).height, lessThanOrEqualTo(640 * 0.6 + 0.5));
        for (final key in [primary, deny]) {
          final rect = tester.getRect(find.byKey(key));
          expect(rect.top, greaterThanOrEqualTo(0), reason: '$key');
          expect(rect.bottom, lessThanOrEqualTo(640), reason: '$key');
          expect(rect.right, lessThanOrEqualTo(width));
        }
        expect(tester.getRect(find.byKey(more)).bottom, lessThanOrEqualTo(640));
      });
    }

    for (final layout in PermissionLayout.values) {
      testWidgets('on a phone the first lines of the comparison in view are the change\'s, not the counts, in ${layout.name}', (tester) async {
        await size(tester, 360, 640);
        await tester.pumpWidget(app(PermissionCard(agent: 'Claude', title: 'Edit a', changes: [diff], options: all, onChoose: (_) {}, layout: layout)));
        final view = find.byType(DiffView);
        final removed = find.descendant(of: view, matching: find.textContaining('return a - b;', findRichText: true));
        expect(tester.getRect(removed).top - tester.getRect(view).top, lessThan(8), reason: 'nothing is drawn above the change\'s lines');
        expect(find.descendant(of: view, matching: find.textContaining('added')), findsNothing);
      });
    }

    testWidgets('the share and the height are the host\'s', (tester) async {
      await size(tester, 600, 900);
      await tester.pumpWidget(app(PermissionCard(
        agent: 'Claude', title: 'Edit a', changes: [tall], options: all, onChoose: (_) {}, layout: PermissionLayout.onceFirst, askedShare: 0.5, availableHeight: 400,
      )));
      expect(tester.getSize(find.byKey(const Key('permission-asked'))).height, lessThanOrEqualTo(200.5));
    });
  });

  group('many files on a phone', () {
    final changes = [
      for (var i = 0; i < 20; i++) ToolDiff(path: 'src/file$i.js', oldText: 'return a - b;', newText: 'return a + b;'),
    ];

    for (final layout in PermissionLayout.values) {
      testWidgets('the changes scroll and the answers stay in reach in ${layout.name}', (tester) async {
        await size(tester, 360, 640);
        final given = <String>[];
        await tester.pumpWidget(app(PermissionCard(
          agent: 'Claude', title: 'Edit twenty files', changes: changes, options: all, layout: layout, onChoose: (o) => given.add(o.optionId),
        )));
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull);
        final box = find.byKey(Key(layout == PermissionLayout.split ? 'permission-detail' : 'permission-asked'));
        final scroll = tester.state<ScrollableState>(find.descendant(of: box, matching: find.byType(Scrollable)).first);
        final last = find.text('src/file19.js');
        expect(tester.getRect(last).top, greaterThan(tester.getRect(box).bottom), reason: 'below what is in view');
        scroll.position.jumpTo(scroll.position.maxScrollExtent);
        await tester.pump();
        expect(tester.getRect(last).bottom, lessThanOrEqualTo(tester.getRect(box).bottom));
        for (final key in [primary, deny]) {
          final rect = tester.getRect(find.byKey(key));
          expect(rect.top, greaterThanOrEqualTo(tester.getRect(box).bottom), reason: '$key');
          expect(rect.bottom, lessThanOrEqualTo(640), reason: '$key');
        }
        await tester.tap(find.byKey(deny));
        expect(given, ['no']);
      });
    }
  });

  group('words', () {
    testWidgets('every word of the card can be the host\'s', (tester) async {
      final handle = tester.ensureSemantics();
      final words = PermissionWords(
        needsInput: 'N1', question: (a, t) => 'Q $a $t', unnamedAgent: 'U1', allowOnce: 'A1', allowAlways: 'A2', deny: 'D1', neverAllow: 'N2', answer: 'X1',
        moreChoices: 'M1', agentKeeps: (a, h) => 'K $a $h', onceReach: 'O1', sending: 'S1', refused: (a) => 'R $a', position: (n, t) => 'P $n $t',
        noAnswer: (h) => 'NA $h', cancelRequest: 'C1', bypassForPerson: 'B1', bypassAllowOnly: 'B2',
      );
      final refused = ChangeNotifier();
      addTearDown(refused.dispose);
      await tester.pumpWidget(app(PermissionCard(
        agent: '', title: 'Edit a.js', changes: const [diff], more: 1, host: 'H', bypassPassed: true, onChoose: (_) {}, layout: PermissionLayout.onceFirst, words: words, refused: refused,
        options: [AcpPermissionOption(optionId: 'o', name: '', kind: 'allow_once'), AcpPermissionOption(optionId: 'o2', name: '', kind: 'allow_once'), AcpPermissionOption(optionId: 'al', name: '', kind: 'allow_always'), AcpPermissionOption(optionId: 'r', name: '', kind: 'reject_once'), AcpPermissionOption(optionId: 'ra', name: '', kind: 'reject_always'), AcpPermissionOption(optionId: 'u', name: '', kind: ' ')],
      )));
      await tester.tap(find.byKey(more));
      await tester.pump();
      for (final text in ['N1', 'Q U1 Edit a.js', 'A1', 'D1', 'M1', 'P 1 2', 'B2', 'K U1 H', 'O1', 'A2', 'N2']) {
        expect(find.textContaining(text), findsWidgets, reason: text);
      }
      await tester.tap(find.byKey(primary));
      await tester.pump();
      expect(find.text('S1'), findsOneWidget);
      // ignore: invalid_use_of_protected_member, invalid_use_of_visible_for_testing_member
      refused.notifyListeners();
      await tester.pump();
      expect(find.text('R U1'), findsOneWidget);
      await tester.pumpWidget(app(PermissionCard(agent: 'Claude', title: 't', options: const [], onChoose: (_) {}, onCancel: () {}, host: 'H', layout: PermissionLayout.onceFirst, words: words)));
      expect(find.text('NA H'), findsOneWidget);
      expect(find.text('C1'), findsOneWidget);
      // Nothing of the English default is left.
      for (final english in ['Needs your input', 'Allow once', 'Deny', 'More choices', 'Cancel the request', 'The agent offered']) {
        expect(find.textContaining(english), findsNothing, reason: english);
      }
      handle.dispose();
    });
  });

  group('contrast', () {
    for (final brightness in Brightness.values) {
      testWidgets('text and the filled button read at 4.5 to 1 or more in the ${brightness.name} theme', (tester) async {
        await size(tester, 1000);
        await tester.pumpWidget(app(card(
          diff: diff,
          more: 1,
          lasting: [LastingAnswer(label: 'Always allow edits in ledger', reach: 'You read the rule before it is saved.', onPressed: () => true)],
        ), brightness: brightness));
        await tester.tap(find.byKey(more));
        await tester.pump();
        final look = ChatLook.fromScheme(theme(brightness: brightness).colorScheme);
        final cardColor = tester.widget<Material>(find.descendant(of: find.byKey(const Key('permission-card')), matching: find.byType(Material)).first).color ??
            Theme.of(tester.element(find.byKey(const Key('permission-card')))).cardTheme.color ??
            Theme.of(tester.element(find.byKey(const Key('permission-card')))).colorScheme.surface;
        Color colorOf(Finder f) => tester.widget<RichText>(find.descendant(of: f, matching: find.byType(RichText)).first).text.style!.color!;
        void check(String what, Color fg, Color bg) => expect(contrast(Color.alphaBlend(fg, bg), bg), greaterThanOrEqualTo(4.5), reason: '$what $fg on $bg');

        check('question', colorOf(find.text('Allow Claude to edit src/calc.js?')), cardColor);
        check('reason', colorOf(find.text('Manual mode asks before each change')), cardColor);
        check('reach', colorOf(find.text('You read the rule before it is saved.')), cardColor);
        check('row', colorOf(find.text('Always allow edits in ledger')), cardColor);
        check('position', colorOf(find.text('1 of 2')), Theme.of(tester.element(find.byKey(const Key('permission-card')))).scaffoldBackgroundColor);
        check('more', colorOf(find.text('More choices')), cardColor);
        check('deny', colorOf(find.text('Deny')), cardColor);
        final fill = tester.widget<Material>(find.descendant(of: find.byKey(primary), matching: find.byType(Material)).first).color!;
        check('filled', colorOf(find.text('Allow once')), fill);
        expect(contrast(look.accent, fill), 1.0, reason: 'the fill is the look\'s accent');
        check('needs input', colorOf(find.text('Needs your input')), Color.alphaBlend(look.accent.withValues(alpha: 0.16), theme(brightness: brightness).scaffoldBackgroundColor));
      });
    }
  });
}

bool _onKey(String key) {
  final context = FocusManager.instance.primaryFocus?.context;
  if (context == null) return false;
  var found = false;
  bool test(Element e) {
    final k = e.widget.key;
    if (k is ValueKey<String> && k.value == key) found = true;
    return !found;
  }
  if (!test(context as Element)) return true;
  context.visitAncestorElements(test);
  return found;
}
