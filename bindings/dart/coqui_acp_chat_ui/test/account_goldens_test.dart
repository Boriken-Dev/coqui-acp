// The account screens drawn with the test font (every glyph a square), so the pictures show layout and colour, not words.
// Regenerate with `flutter test --update-goldens test/account_goldens_test.dart` and look at them before committing.
import 'package:coqui_acp/secret.dart';
import 'package:coqui_acp_chat_ui/accounts.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'account_fixtures.dart';
import 'secret_fixtures.dart';

final _options = AccountOptions(
  providerIcon: (context, provider) => const Icon(Icons.circle, size: 18),
  methodIcon: (context, provider, method) => const Icon(Icons.circle_outlined, size: 24),
  more: (context, draft) => const Text('The app\'s own part'),
);

void main() {
  for (final (width, size) in widths) {
    Future<void> looks(String state) => expectLater(find.byType(MaterialApp), matchesGoldenFile('goldens/account_${state}_$width.png'));

    testWidgets('choosing, away from the computer, $width', (tester) async {
      await openDialog(tester, FakeHost(), size: size, away: true, options: _options);
      await looks('choose');
    });

    testWidgets('a page and its code, $width', (tester) async {
      final host = FakeHost();
      final signIn = host.running('work');
      await openDialog(tester, host, size: size, signIn: signIn, options: _options);
      signIn.say('Waiting for you to confirm the code.');
      signIn.showPage(SignInPage(url: 'https://example.test/device', userCode: 'WXYZ-1234', expiresAt: DateTime(2030, 1, 1, 12, 10)));
      await frames(tester);
      await looks('page');
    });

    testWidgets('a sealed form, $width', (tester) async {
      final host = FakeHost();
      final signIn = host.running('work');
      await openDialog(tester, host, size: size, signIn: signIn, options: _options);
      final (params, _) = await tester.runAsync(asked) as (AcpSecretRequestParams, AcpSecretReceiver);
      signIn.ask(SealedSignInAsk(params, appEnvironment()));
      await settle(tester);
      await frames(tester);
      await type(tester, 'question-user', 'ana');
      await type(tester, 'secret-password', password);
      await frames(tester);
      await looks('sealed');
    });

    testWidgets('an unsealed form, $width', (tester) async {
      final host = FakeHost();
      final signIn = host.running('work');
      await openDialog(tester, host, size: size, signIn: signIn, options: _options);
      signIn.ask(unsealed);
      await frames(tester);
      await tester.enterText(find.byKey(const ValueKey('secret-code')), 'WXYZ-1234');
      await frames(tester);
      await looks('unsealed');
    });

    testWidgets('a sign-in that failed, $width', (tester) async {
      final host = FakeHost();
      final signIn = host.running('work');
      await openDialog(tester, host, size: size, signIn: signIn, options: _options, brightness: Brightness.light);
      signIn.say('Waiting for you to confirm the code.');
      signIn.fail('the code ran out');
      await frames(tester);
      await looks('failed');
    });
  }
}
