// The permission card with the answers laid out once first, at the widths of a side panel, a phone and a desktop, dark and light, closed and
// with More choices open. Regenerate with `flutter test --update-goldens test/permission_layout_goldens_test.dart` and look at them.
import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:coqui_acp_chat_ui/coqui_acp_chat_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fixtures.dart';

const _diff = ToolDiff(
  path: 'src/export/totals.js',
  oldText: 'export function invoiceTotal(rows) {\n  return rows.reduce((sum, r) => sum + round2(r.qty * r.price), 0);\n}',
  newText: 'export function invoiceTotal(rows) {\n  const sum = rows.reduce((s, r) => s + r.qty * r.price, 0);\n  return round2(sum);\n}',
);

void main() {
  for (final width in [360.0, 390.0, 1440.0]) {
    for (final brightness in Brightness.values) {
      for (final open in [false, true]) {
        testWidgets('the once-first permission card at ${width.toInt()}, ${brightness.name}${open ? ', More choices open' : ''}', (tester) async {
          tester.view.physicalSize = Size(width, width > 1000 ? 900 : 780);
          tester.view.devicePixelRatio = 1;
          addTearDown(tester.view.reset);
          await tester.pumpWidget(MaterialApp(
            debugShowCheckedModeBanner: false,
            theme: theme(brightness: brightness),
            home: Scaffold(body: Align(alignment: Alignment.bottomCenter, child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 780),
              child: PermissionCard(
                agent: 'Claude',
                title: 'Edit src/export/totals.js',
                reason: 'Manual mode asks before each change',
                host: 'Canoa',
                changes: const [_diff],
                more: 1,
                layout: PermissionLayout.onceFirst,
                denyLabel: 'Deny and stop',
                answerHints: const {'reject_once': 'Ctrl+Shift+R', 'allow_once': 'Ctrl+Shift+A'},
                lasting: [
                  LastingAnswer(label: 'Always allow edits in ledger, a rule in Canoa…', reach: 'You read the rule before it is saved. Undo it in Settings, Permissions.', onPressed: () => true),
                ],
                options: const [
                  AcpPermissionOption(optionId: 'y', name: 'Allow once', kind: 'allow_once'),
                  AcpPermissionOption(optionId: 'a', name: 'Always allow, remembered by Claude', kind: 'allow_always'),
                  AcpPermissionOption(optionId: 'n', name: 'No', kind: 'reject_once'),
                ],
                onChoose: (_) {},
              ),
            ))),
          ));
          if (open) {
            await tester.tap(find.byKey(const Key('permission-more')));
            await tester.pump();
          }
          await expectLater(
            find.byType(MaterialApp),
            matchesGoldenFile('goldens/permission_once_first_${width.toInt()}_${brightness.name}${open ? '_open' : ''}.png'),
          );
        });
      }
    }
  }
}
