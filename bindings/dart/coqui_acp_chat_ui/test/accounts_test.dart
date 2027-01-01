// The account screens, each state at a desktop and at a phone's width: a layout that does not fit fails its test by overflowing.
import 'package:coqui_acp/secret.dart';
import 'package:coqui_acp_chat_ui/accounts.dart';
import 'package:flutter/services.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'account_fixtures.dart';
import 'secret_fixtures.dart';

String? _chosen(WidgetTester tester) => tester.widget<RadioGroup<String>>(find.byType(RadioGroup<String>)).groupValue;

Finder get _dialog => find.byKey(const Key('account-dialog'));

Future<void> _escape(WidgetTester tester) async {
  await tester.sendKeyEvent(LogicalKeyboardKey.escape);
  await frames(tester);
}

Map<String, Object?> _only(Map<String, Object?> inputs) => {
  'provider': 'alpha',
  'logins': [
    {'id': 'browser', 'title': 'In the browser', 'produces': 'subscription', 'remote': true, 'inputs': inputs},
  ],
};

void main() {
  for (final (width, size) in widths) {
    group(width, () {
      testWidgets('chooses the provider, a name and a method, then begins', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size);
        expect(find.text('Add account'), findsOneWidget);
        expect(find.byKey(const Key('account-provider')), findsOneWidget);
        expect(find.text('Sign in with'), findsOneWidget);
        expect(find.text('Supports oauth'), findsNWidgets(2));
        expect(find.text('One session at a time holds it.'), findsNWidgets(2));
        expect(_chosen(tester), 'browser', reason: 'the first is chosen');
        expect(enabled(tester, 'account-start'), isTrue);
        await press(tester, 'login-method browser');
        expect(enabled(tester, 'account-start'), isTrue);
        await press(tester, 'account-start');
        expect(host.began.single, (provider: 'alpha', name: 'alpha', method: 'browser', inputs: const <String, Object?>{}, again: false, key: null));
        expect(find.text('Waiting for the sign-in'), findsOneWidget);
      });

      testWidgets('away from the computer, leaves out what needs it and chooses a code', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size, away: true);
        expect(_chosen(tester), 'device');
        expect(find.text('Works only on the computer the sign-in runs on'), findsOneWidget);
        await press(tester, 'login-method browser');
        expect(_chosen(tester), 'device', reason: 'it cannot be chosen');
        await press(tester, 'account-start');
        expect(host.began.single.method, 'device');
      });

      testWidgets('at the computer, says of no method that it works only there', (tester) async {
        await openDialog(tester, FakeHost(), size: size);
        expect(find.text('Works only on the computer the sign-in runs on'), findsNothing);
      });

      testWidgets('an unavailable method has an action that reloads it in place', (tester) async {
        final host = FakeHost();
        final available = _only(const {});
        host.own['alpha'] = AccountCatalog.fromJson({
          ...available,
          'logins': [
            {...(available['logins']! as List<Map<String, Object?>>).single, 'unavailable': 'Program missing'},
          ],
        });
        await openDialog(tester, host, size: size, options: AccountOptions(
          unavailableAction: (_, provider, method, reload) => TextButton(
            onPressed: () async {
              host.own[provider.id] = AccountCatalog.fromJson(available);
              await reload();
            },
            child: const Text('Install'),
          ),
        ));
        const name = Key('account-name');
        await tester.enterText(find.byKey(name), 'personal name');
        await tester.pump();
        expect(enabled(tester, 'account-start'), isFalse);
        await tester.tap(find.text('Install'));
        await frames(tester);
        expect(find.text('Install'), findsNothing);
        expect(tester.widget<TextField>(find.byKey(name)).controller!.text, 'personal name');
        expect(enabled(tester, 'account-start'), isTrue);
      });

      testWidgets('waits for the catalog, and says when it or the providers cannot be had', (tester) async {
        final host = FakeHost()..hold = Future<void>.delayed(const Duration(seconds: 5));
        await openDialog(tester, host, size: size);
        expect(find.byType(CircularProgressIndicator), findsOneWidget);
        expect(enabled(tester, 'account-start'), isFalse);
        host.catalogFail = StateError('not now');
        await tester.pump(const Duration(seconds: 5));
        await frames(tester);
        expect(find.text('The host could not say how Alpha signs in: not now'), findsOneWidget);
        await press(tester, 'account-cancel');
        expect(_dialog, findsNothing);
        expect(results, [null]);

        await openDialog(tester, FakeHost()..providersFail = StateError('no link'), size: size);
        expect(find.text('The services could not be listed: no link'), findsOneWidget);
        await press(tester, 'account-cancel');
        await openDialog(tester, FakeHost(listed: const []), size: size);
        expect(find.text('There is nothing to add an account of.'), findsOneWidget);
        await press(tester, 'account-cancel');
        await openDialog(tester, FakeHost(listed: const [AccountProviderInfo(id: 'gamma', title: 'Gamma')]), size: size);
        expect(find.text('Gamma offers no way to sign in from here.'), findsOneWidget);
        expect(find.byKey(const Key('account-provider')), findsNothing, reason: 'one provider is not a choice');
        expect(enabled(tester, 'account-start'), isFalse);
      });

      testWidgets('the name is suggested, and must be there and free', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size, options: AccountOptions(taken: const {'work', 'work-2'}.contains, suggestName: (_) => 'work'));
        String name() => tester.widget<TextField>(find.byKey(const Key('account-name'))).controller!.text;
        expect(name(), 'work-3');
        await press(tester, 'login-method key');
        await tester.enterText(find.byKey(const Key('account-name')), ' ');
        await tester.pump();
        expect(find.text('Name the account'), findsOneWidget);
        expect(enabled(tester, 'account-start'), isFalse);
        await tester.enterText(find.byKey(const Key('account-name')), 'work');
        await tester.pump();
        expect(find.text('An account is called that already'), findsOneWidget);
        expect(enabled(tester, 'account-start'), isFalse);
        await tester.enterText(find.byKey(const Key('account-name')), 'home');
        await tester.testTextInput.receiveAction(TextInputAction.done);
        await frames(tester);
        expect(host.began.single.name, 'home', reason: 'Enter in the name begins');
      });

      testWidgets('asks what a method takes before it runs, and goes back', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size, provider: 'beta');
        await press(tester, 'login-method team');
        await press(tester, 'account-start');
        expect(find.text('Team sign-in'), findsOneWidget);
        expect(find.text('Organisation is required.'), findsNothing, reason: 'nothing was typed yet');
        expect(enabled(tester, 'account-start'), isFalse);
        await tester.enterText(find.byKey(const ValueKey('question-org')), 'a');
        await tester.enterText(find.byKey(const ValueKey('question-org')), '');
        await tester.pump();
        expect(find.text('Organisation is required.'), findsOneWidget);
        await press(tester, 'account-back');
        expect(find.text('Sign in with'), findsOneWidget);
        await press(tester, 'account-start');
        await tester.enterText(find.byKey(const ValueKey('question-org')), 'acme');
        await tester.pump();
        await press(tester, 'account-start');
        expect(host.began.single.inputs, {'org': 'acme', 'region': 'eu'});
        expect(host.began.single.method, 'team');
      });

      testWidgets('takes the application\'s own form for them', (tester) async {
        final host = FakeHost();
        await openDialog(
          tester,
          host,
          size: size,
          provider: 'beta',
          options: AccountOptions(
            inputs: (context, method, onChanged) => TextButton(onPressed: () => onChanged({'org': 'own'}), child: const Text('mine')),
          ),
        );
        await press(tester, 'login-method team');
        await press(tester, 'account-start');
        expect(enabled(tester, 'account-start'), isFalse);
        await tester.tap(find.text('mine'));
        await tester.pump();
        await press(tester, 'account-start');
        expect(host.began.single.inputs, {'org': 'own'});
      });

      testWidgets('refuses a method that asks a secret before it runs', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size, provider: 'beta');
        await press(tester, 'login-method vault');
        await press(tester, 'account-start');
        expect(find.text('Vault asks for a secret before it signs in, which cannot be taken sealed here.'), findsOneWidget);
        expect(find.byKey(const ValueKey('question-token')), findsNothing);
        expect(host.began, isEmpty);
      });

      testWidgets('says when the sign-in cannot be started', (tester) async {
        final host = FakeHost()..beginFail = StateError('one is running');
        await openDialog(tester, host, size: size);
        await press(tester, 'login-method device');
        await press(tester, 'account-start');
        expect(find.text('The sign-in could not be started: one is running'), findsOneWidget);
        expect(find.text('Sign in with'), findsOneWidget);
      });

      testWidgets('keeps the application\'s own part under More', (tester) async {
        final drafts = <AccountDraft>[];
        await openDialog(
          tester,
          FakeHost(),
          size: size,
          options: AccountOptions(more: (context, draft) {
            drafts.add(draft);
            return const Text('the app\'s own');
          }),
        );
        expect(find.text('More'), findsOneWidget);
        expect(find.text('the app\'s own'), findsNothing);
        await press(tester, 'login-method device');
        expect((drafts.last.provider.id, drafts.last.name, drafts.last.method!.id), ('alpha', 'alpha', 'device'));
        await tester.ensureVisible(find.text('More'));
        await tester.pump();
        await tester.tap(find.text('More'));
        await frames(tester);
        expect(find.text('the app\'s own'), findsOneWidget);
      });

      testWidgets('shows the lines, the page and the code, and opens only on a press', (tester) async {
        watchClipboard();
        final opened = watchOpened(tester);
        final reader = tester.ensureSemantics();
        final host = FakeHost();
        final signIn = host.running('work', method: 'device');
        await openDialog(tester, host, size: size, signIn: signIn);
        expect(find.byKey(const Key('sign-in-page')), findsNothing);
        signIn.say('Starting the sign-in');
        signIn.showPage(SignInPage(url: 'https://example.test/device?very-long=${'x' * 80}', userCode: 'WXYZ-1234', expiresAt: DateTime(2030, 1, 1, 12, 10)));
        await frames(tester);
        expect(find.text('Starting the sign-in'), findsOneWidget);
        expect(find.text('WXYZ-1234'), findsOneWidget);
        expect(find.text('Good until 12:10 PM'), findsOneWidget);
        expect(find.byKey(const Key('address')), findsNothing, reason: 'nothing opens by itself');
        await press(tester, 'sign-in-copy-code');
        await press(tester, 'sign-in-copy-url');
        expect(clipboard.first, 'WXYZ-1234');
        expect(clipboard.last, startsWith('https://example.test/device'));
        await tester.pump(const Duration(seconds: 3));
        expect(opened, isEmpty);
        await press(tester, 'sign-in-open');
        expect(opened, [startsWith('https://example.test/device?very-long=')]);
        expect(find.byKey(const Key('address')), findsNothing, reason: 'the address is above the button: the press opens it');
        expect(signIn.running, isTrue);
        // What a screen reader calls the two copy buttons.
        expect(find.bySemanticsLabel('Copy the code'), findsOneWidget);
        expect(find.bySemanticsLabel('Copy the link'), findsOneWidget);
        reader.dispose();
      });

      testWidgets('seals what the sign-in asks, and keeps nothing typed', (tester) async {
        final host = FakeHost();
        final signIn = host.running('work', method: 'key');
        await openDialog(tester, host, size: size, signIn: signIn);
        final (params, _) = await tester.runAsync(asked) as (AcpSecretRequestParams, AcpSecretReceiver);
        final ask = SealedSignInAsk(params, appEnvironment());
        final reply = signIn.ask(ask);
        await settle(tester);
        await frames(tester);
        expect(find.text('Notes asks for a secret'), findsOneWidget);
        expect(find.text('Waiting for the sign-in'), findsNothing);
        await type(tester, 'question-user', 'ana');
        await type(tester, 'secret-password', password);
        await tester.ensureVisible(button('Send sealed'));
        await tester.pump();
        await tester.tap(button('Send sealed'));
        for (var i = 0; i < 20 && signIn.asking != null; i++) {
          await settle(tester);
        }
        await frames(tester);
        final answered = await tester.runAsync(() => reply) as AcpSecretAccepted;
        expect(answered.sealed.keys, ['password']);
        expect(answered.plain.contains(password), isFalse);
        final held = [
          '$signIn',
          ...signIn.said,
          for (final each in tester.widgetList<EditableText>(find.byType(EditableText))) each.controller.text,
          for (final each in tester.widgetList<Text>(find.byType(Text))) each.data ?? '',
        ];
        expect(held.any((each) => each.contains(password)), isFalse, reason: 'something still holds what was typed');
        expect(find.text('Waiting for the sign-in'), findsOneWidget);
      });

      testWidgets('draws a form that is not secret, and none that is', (tester) async {
        final host = FakeHost();
        final signIn = host.running('work');
        await openDialog(tester, host, size: size, signIn: signIn);
        final reply = signIn.ask(const SignInFormAsk(title: 'Which workspace', schema: {
          'type': 'object',
          'properties': {
            'workspace': {'type': 'string', 'title': 'Workspace'},
          },
          'required': ['workspace'],
        }));
        await frames(tester);
        expect(find.text('Which workspace'), findsOneWidget);
        expect(find.text('Workspace is required.'), findsNothing, reason: 'nothing was typed or sent yet');
        await press(tester, 'sign-in-form-send');
        expect(find.text('Workspace is required.'), findsOneWidget);
        await tester.enterText(find.byKey(const ValueKey('question-workspace')), 'team');
        await tester.pump();
        await press(tester, 'sign-in-form-send');
        expect(await reply, {'workspace': 'team'});

        for (final mark in ['writeOnly', 'x-sensitive']) {
          signIn.ask(SignInFormAsk(title: 'Token', schema: {
            'type': 'object',
            'properties': {
              'token': {'type': 'string', mark: true},
            },
          }));
          await frames(tester);
          expect(find.byKey(const Key('sign-in-ask-refused')), findsOneWidget);
          expect(find.byType(EditableText), findsNothing);
        }
      });

      testWidgets('draws the application\'s own form, and says when it has none', (tester) async {
        final host = FakeHost();
        final signIn = host.running('work');
        await openDialog(
          tester,
          host,
          size: size,
          signIn: signIn,
          options: AccountOptions(
            ask: (context, signIn, ask) =>
                ask is SignInFormAsk ? TextButton(onPressed: () => signIn.answer(ask, {'mine': true}), child: const Text('mine')) : null,
          ),
        );
        final reply = signIn.ask(const SignInFormAsk(title: 'x', schema: {}));
        await frames(tester);
        await tester.tap(find.text('mine'));
        await frames(tester);
        expect(await reply, {'mine': true});
        signIn.ask(const _Unknown());
        await frames(tester);
        expect(find.byKey(const Key('sign-in-ask-unknown')), findsOneWidget);
      });

      testWidgets('shows a dropped connection, and what it finds when it returns', (tester) async {
        final host = FakeHost();
        final signIn = host.running('work');
        await openDialog(tester, host, size: size, signIn: signIn);
        signIn.showPage(const SignInPage(url: 'https://example.test/a', userCode: 'AAAA'));
        signIn.ask(const SignInFormAsk(title: 'Which', schema: {}));
        await frames(tester);
        signIn.lost();
        await frames(tester);
        expect(find.text('The connection dropped. Waiting for it to come back.'), findsOneWidget);
        expect(find.text('Waiting for the sign-in'), findsNothing);
        expect(find.text('Which'), findsNothing, reason: 'a form that cannot be answered is not left to fill');
        expect(find.text('AAAA'), findsOneWidget);
        signIn.restore(said: const ['Still here'], page: const SignInPage(url: 'https://example.test/b', userCode: 'BBBB'));
        await frames(tester);
        expect(find.byKey(const Key('sign-in-disconnected')), findsNothing);
        expect((find.text('Still here').evaluate().length, find.text('BBBB').evaluate().length, find.text('AAAA').evaluate().length), (1, 1, 0));
      });

      testWidgets('says how it ended, and answers with the account', (tester) async {
        final host = FakeHost();
        final signIn = host.running('work');
        await openDialog(tester, host, size: size, signIn: signIn);
        signIn.showPage(const SignInPage(url: 'https://example.test/a'));
        signIn.done();
        await frames(tester);
        expect(find.text('Added work.'), findsOneWidget);
        expect(find.byKey(const Key('sign-in-page')), findsNothing);
        expect(find.byKey(const Key('account-cancel')), findsNothing);
        expect(find.text('Done'), findsOneWidget);
        await press(tester, 'account-done');
        expect(results, ['work']);

        final other = host.running('home');
        await openDialog(tester, host, size: size, signIn: other);
        other.fail('the code ran out');
        await frames(tester);
        expect(find.text('It did not sign in: the code ran out'), findsOneWidget);
        expect(find.text('Close'), findsOneWidget);
        await press(tester, 'account-done');
        expect(results, [null]);

        final third = host.running('third');
        await openDialog(tester, host, size: size, signIn: third);
        third.cancel();
        await frames(tester);
        expect(find.text('The sign-in was cancelled.'), findsOneWidget);
      });

      testWidgets('one that succeeded is answered with its account however it is left', (tester) async {
        final host = FakeHost(keepsSignIns: false);
        final signIn = host.running('work');
        await openDialog(tester, host, size: size, signIn: signIn);
        signIn.done();
        await frames(tester);
        await _escape(tester);
        expect(_dialog, findsNothing);
        expect(results, ['work']);
      });

      testWidgets('Cancel ends the sign-in', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size);
        await press(tester, 'login-method device');
        await press(tester, 'account-start');
        await press(tester, 'account-cancel');
        expect(_dialog, findsNothing);
        expect(host.signIns.single.phase, SignInPhase.cancelled);
        expect(host.cancelled, ['alpha']);
      });

      testWidgets('a host that keeps sign-ins lets one be left and picked up', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size);
        await press(tester, 'login-method device');
        await press(tester, 'account-start');
        host.signIns.single.showPage(const SignInPage(url: 'https://example.test/a', userCode: 'KEEP-1'));
        await press(tester, 'account-later');
        expect(_dialog, findsNothing);
        expect(host.signIns.single.running, isTrue);

        await openDialog(tester, host, size: size);
        expect(find.text('Under way'), findsOneWidget);
        expect(find.text('Signing in: alpha'), findsOneWidget);
        expect(tester.widget<TextField>(find.byKey(const Key('account-name'))).controller!.text, 'alpha-2', reason: 'the name is in use');
        await tester.tap(find.text('Show'));
        await frames(tester);
        expect(find.text('KEEP-1'), findsOneWidget);
        await _escape(tester);
        expect(_dialog, findsNothing);
        expect(host.signIns.single.running, isTrue);
        expect(host.cancelled, isEmpty);
      });

      testWidgets('a host that does not keep them holds the dialog, and ends one whose screen goes', (tester) async {
        final host = FakeHost(keepsSignIns: false);
        await openDialog(tester, host, size: size);
        await press(tester, 'login-method device');
        await press(tester, 'account-start');
        expect(find.byKey(const Key('account-later')), findsNothing);
        await _escape(tester);
        await tester.tapAt(const Offset(2, 2));
        await frames(tester);
        expect(_dialog, findsOneWidget);
        expect(host.signIns.single.running, isTrue);
        await tester.pumpWidget(const SizedBox());
        await tester.pump();
        expect(host.signIns.single.phase, SignInPhase.cancelled);
        expect(host.cancelled, ['alpha']);
      });

      testWidgets('leaving what was written asks first', (tester) async {
        await openDialog(tester, FakeHost(), size: size);
        await tester.enterText(find.byKey(const Key('account-name')), 'mine');
        await tester.pump();
        await _escape(tester);
        expect(find.text('Discard what you wrote?'), findsOneWidget);
        await tester.tap(find.text('Keep writing'));
        await frames(tester);
        expect(find.text('mine'), findsOneWidget);
        await _escape(tester);
        await tester.pump(const Duration(seconds: 1));
        await tester.tap(find.text('Discard'));
        await frames(tester);
        expect(_dialog, findsNothing);
        expect(results, [null]);

        await openDialog(tester, FakeHost(), size: size);
        await _escape(tester);
        expect(_dialog, findsNothing, reason: 'nothing written, nothing to ask');
      });

      testWidgets('signs in again by the method named, at once', (tester) async {
        final host = FakeHost();
        const again = AccountAgain(provider: 'alpha', name: 'work', kind: 'subscription');
        await openDialog(tester, host, size: size, again: again, method: 'device');
        expect(host.began.single, (provider: 'alpha', name: 'work', method: 'device', inputs: const <String, Object?>{}, again: true, key: null));
        expect(find.text('Sign in to work'), findsOneWidget);
        host.signIns.single.done();
        await frames(tester);
        expect(find.text('Signed in to work.'), findsOneWidget);
        await press(tester, 'account-done');
        expect(results, ['work']);
      });

      testWidgets('signs in again by a method of the account\'s kind, chosen first', (tester) async {
        final host = FakeHost();
        const again = AccountAgain(provider: 'alpha', name: 'work', kind: 'subscription');
        await openDialog(tester, host, size: size, again: again);
        expect(find.text('Sign in to work'), findsOneWidget);
        expect(find.byKey(const Key('account-name')), findsNothing);
        expect(find.byKey(const Key('account-provider')), findsNothing);
        expect(find.byKey(const Key('login-method key')), findsNothing, reason: 'it makes another kind');
        expect(_chosen(tester), 'browser');
        expect(host.began, isEmpty);
        await press(tester, 'account-start');
        expect(host.began.single.again, isTrue);
      });

      testWidgets('signing in again away does not begin what needs the computer', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size, away: true, again: const AccountAgain(provider: 'alpha', name: 'work', kind: 'subscription'), method: 'browser');
        expect(host.began, isEmpty);
        expect(_chosen(tester), 'device');
      });

      testWidgets('signing in again shows the one already under way', (tester) async {
        final host = FakeHost();
        host.running('work', again: true).say('Already going');
        await openDialog(tester, host, size: size, again: const AccountAgain(provider: 'alpha', name: 'work'), method: 'device');
        expect(find.text('Already going'), findsOneWidget);
        expect(host.began, isEmpty);
      });

      testWidgets('speaks Spanish, and takes an application\'s words', (tester) async {
        final host = FakeHost();
        await openDialog(tester, host, size: size, away: true, options: const AccountOptions(words: SpanishAccountWords()));
        expect(find.text('Añadir cuenta'), findsOneWidget);
        expect(find.text('Solo funciona en el equipo donde se inicia la sesión'), findsOneWidget);
        await press(tester, 'account-start');
        expect(find.text('Esperando el inicio de sesión'), findsOneWidget);
        final (params, _) = await tester.runAsync(asked) as (AcpSecretRequestParams, AcpSecretReceiver);
        host.signIns.single.ask(SealedSignInAsk(params, appEnvironment()));
        await settle(tester);
        await frames(tester);
        expect(find.text('Notes pide un secreto'), findsOneWidget);
        expect(find.text('Sellado: solo el servidor puede leerlo'), findsNWidgets(2));
        expect(button('Enviar sellado'), findsOneWidget);
        await press(tester, 'account-cancel');

        await openDialog(tester, FakeHost(), size: size, options: const AccountOptions(words: _Renamed()));
        expect(find.text('Connect a service'), findsOneWidget);
        expect(find.text('Sign in with'), findsOneWidget);
      });
    });
  }

  testWidgets('the words follow the app\'s locale', (tester) async {
    for (final (locale, title) in [('es', 'Añadir cuenta'), ('en', 'Add account'), ('fr', 'Add account')]) {
      await tester.pumpWidget(Localizations(
        locale: Locale(locale),
        delegates: const [DefaultWidgetsLocalizations.delegate],
        child: Builder(builder: (context) => Text(AccountWords.of(context).addAccount)),
      ));
      await tester.pumpAndSettle();
      expect(find.text(title), findsOneWidget, reason: locale);
    }
  });

  for (final (width, size) in widths) {
    testWidgets('one way to sign in is chosen and has no button, at the $width width', (tester) async {
      final host = FakeHost(listed: const [alpha])..own['alpha'] = AccountCatalog.fromJson(_only({}));
      await openDialog(tester, host, size: size);
      expect(find.byType(Radio<String>), findsNothing);
      expect(find.byType(RadioListTile<String>), findsNothing);
      expect(find.text('Sign in with'), findsNothing);
      expect(find.text('In the browser'), findsOneWidget);
      await press(tester, 'account-start');
      expect(host.began.single.method, 'browser');
    });

    testWidgets('inputs that may all be left out stand under More, at the $width width', (tester) async {
      final host = FakeHost(listed: const [alpha])
        ..own['alpha'] = AccountCatalog.fromJson(_only({
          'type': 'object',
          'properties': {
            'email': {'type': ['string', 'null'], 'format': 'email', 'title': 'Email', 'description': 'Filled in on the page.'},
            'team': {'anyOf': [{'type': 'string'}, {'type': 'null'}], 'title': 'Team'},
          },
        }));
      await openDialog(tester, host, size: size);
      expect(find.byKey(const ValueKey('question-email')).hitTestable(), findsNothing);
      await press(tester, 'account-start');
      expect(host.began.single.inputs, isEmpty, reason: 'no step before the page');
      await press(tester, 'account-later');

      await openDialog(tester, host, size: size);
      await press(tester, 'account-more');
      expect(find.textContaining('cannot show'), findsNothing);
      expect(find.text('Filled in on the page.'), findsOneWidget, reason: 'the format is not added to the words');
      await tester.enterText(find.byKey(const ValueKey('question-email')), 'a@b.example');
      await tester.pump();
      await press(tester, 'account-start');
      expect(host.began.last.inputs, {'email': 'a@b.example'});
    });

    testWidgets('a help text is shown whole, at the $width width', (tester) async {
      final help = 'The code is long and has a # in the middle. ' * 3;
      final host = FakeHost();
      final signIn = host.running('work');
      await openDialog(tester, host, size: size, signIn: signIn);
      signIn.ask(UnsealedSignInAsk(title: 'Code', destination: 'To the gateway.', schema: {
        'type': 'object',
        'properties': {
          'code': {'type': 'string', 'title': 'Code', 'writeOnly': true, 'description': help},
        },
      }));
      await frames(tester);
      final shown = tester.renderObject<RenderParagraph>(find.byWidgetPredicate((w) => w is RichText && w.text.toPlainText().contains('The code is long')));
      expect(shown.didExceedMaxLines, isFalse);
      expect(shown.size.height, greaterThan(30), reason: 'over several lines');
    });
  }

  testWidgets('a secret field pastes the clipboard, says when it gave nothing, and shows what is in it on request', (tester) async {
    Object? held = '  long-code#state \n';
    final copied = <Object?>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') copied.add(call.arguments);
      if (call.method != 'Clipboard.getData') return null;
      if (held case final String text) return {'text': text};
      throw PlatformException(code: 'denied');
    });
    addTearDown(() => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, null));
    final host = FakeHost();
    final signIn = host.running('work');
    await openDialog(tester, host, size: phone, signIn: signIn);
    final reply = signIn.ask(unsealed);
    await frames(tester);
    TextField field() => tester.widget<TextField>(find.byKey(const ValueKey('secret-code')));
    for (final key in ['paste-code', 'reveal-code']) {
      final size = tester.getSize(find.byKey(Key(key)));
      expect(size.width >= 48 && size.height >= 48, isTrue, reason: '$key can be touched');
    }
    expect(field().obscureText, isTrue);
    await press(tester, 'paste-code');
    expect(field().controller!.text, 'long-code#state');
    await press(tester, 'reveal-code');
    expect(field().obscureText, isFalse);
    await tester.tap(find.byKey(const ValueKey('secret-code')));
    await tester.pump();
    field().controller!.selection = const TextSelection(baseOffset: 0, extentOffset: 9);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.control);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyC);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyX);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.control);
    await tester.pump();
    expect(copied, isEmpty, reason: 'shown, it is still not copied out');
    expect(field().controller!.text, 'long-code#state');
    await press(tester, 'reveal-code');
    expect(field().obscureText, isTrue);
    for (final nothing in ['', false]) {
      held = nothing;
      await press(tester, 'paste-code');
      expect(find.text('Nothing to paste, or the browser did not allow it'), findsOneWidget);
      expect(field().controller!.text, 'long-code#state', reason: 'what was there stays');
    }
    await press(tester, 'sign-in-form-send');
    expect((await reply)!.secret, {'code': 'long-code#state'});
  });

  testWidgets('an unsealed ask hides the secret, says where it goes and is emptied', (tester) async {
    final host = FakeHost();
    final signIn = host.running('work');
    await openDialog(tester, host, signIn: signIn);
    TextEditingController field(String key) => tester.widget<TextField>(find.byKey(ValueKey(key))).controller!;

    var reply = signIn.ask(unsealed);
    await frames(tester);
    expect(find.text('The code from the page'), findsOneWidget);
    expect(find.text('It goes to your gateway, which seals it.'), findsOneWidget);
    expect(tester.widget<TextField>(find.byKey(const ValueKey('secret-code'))).obscureText, isTrue);
    expect(tester.widget<TextField>(find.byKey(const ValueKey('question-label'))).obscureText, isFalse);
    expect(field('secret-code').text, isEmpty, reason: 'a secret has no default');
    expect(find.text('Code is required.'), findsNothing, reason: 'nothing was typed or sent yet');
    await press(tester, 'sign-in-form-send');
    expect(find.text('Code is required.'), findsOneWidget);
    await tester.enterText(find.byKey(const ValueKey('question-label')), 'laptop');
    await tester.enterText(find.byKey(const ValueKey('secret-code')), 'sentinel-code');
    await tester.pump();
    var typed = field('secret-code');
    await press(tester, 'sign-in-form-send');
    final answered = (await reply)!;
    expect(answered.plain, {'label': 'laptop'});
    expect(answered.secret, {'code': 'sentinel-code'});
    expect(typed.text, isEmpty, reason: 'emptied once sent');
    final held = [
      '$signIn',
      '$answered',
      ...signIn.said,
      for (final each in tester.widgetList<Text>(find.byType(Text))) each.data ?? '',
    ];
    expect(held.any((each) => each.contains('sentinel')), isFalse);

    // Replaced by another ask, then cancelled.
    for (final leave in [() => signIn.ask(const SignInFormAsk(title: 'Which', schema: {})), signIn.cancel]) {
      reply = signIn.ask(UnsealedSignInAsk(title: unsealed.title, destination: unsealed.destination, schema: unsealed.schema));
      await frames(tester);
      await tester.enterText(find.byKey(const ValueKey('secret-code')), 'sentinel-code');
      await tester.pump();
      typed = field('secret-code');
      leave();
      await frames(tester);
      expect(await reply, isNull);
      expect(typed.text, isEmpty);
      expect(find.byKey(const ValueKey('secret-code')), findsNothing);
    }
  });

  testWidgets('what cannot be used now is greyed with why, never chosen, and read out', (tester) async {
    final reader = tester.ensureSemantics();
    final host = FakeHost(listed: [gone, alpha])..own['alpha'] = delta;
    await openDialog(tester, host, provider: 'gone', away: true);
    expect(tester.widget<DropdownButtonFormField<String>>(find.byKey(const Key('account-provider'))).initialValue, 'alpha');
    expect(_chosen(tester), 'key', reason: 'the first that can be used');
    for (final (method, why) in [('browser', 'No browser on this host'), ('device', 'Turned off')]) {
      expect(tester.widget<RadioListTile<String>>(find.byKey(Key('login-method $method'))).enabled, isFalse);
      expect(find.bySemanticsLabel(RegExp(why)), findsOneWidget);
      await press(tester, 'login-method $method');
      expect(_chosen(tester), 'key');
    }
    await tester.tap(find.byKey(const Key('account-provider')));
    await frames(tester);
    expect(find.text('Not set up on this host'), findsOneWidget);
    expect(find.bySemanticsLabel(RegExp('Gone\nNot set up on this host')), findsOneWidget);
    await tester.tap(find.text('Not set up on this host'));
    await frames(tester);
    expect(find.text('Not set up on this host'), findsOneWidget, reason: 'the list stays open: it cannot be chosen');
    await _escape(tester);
    await press(tester, 'account-cancel');

    // With none that can be used, each says why and nothing is asked of the host's catalog.
    await openDialog(tester, FakeHost(listed: [gone])..catalogFail = StateError('asked'));
    expect(find.text('Not set up on this host'), findsOneWidget);
    expect(find.textContaining('asked'), findsNothing);
    expect(enabled(tester, 'account-start'), isFalse);
    reader.dispose();
  });

  testWidgets('signing in again tells accounts of one name apart by their keys', (tester) async {
    final host = FakeHost();
    host.running('work', again: true, key: 'other').say('The other account');
    const again = AccountAgain(provider: 'alpha', name: 'work', kind: 'subscription', key: 'mine');
    await openDialog(tester, host, again: again, method: 'device');
    expect(find.text('The other account'), findsNothing);
    expect(host.began.single.key, 'mine');
    await press(tester, 'account-later');

    // Its own is found by the key, whatever it is called by now.
    host.signIns.last.say('My account');
    await openDialog(tester, host, again: const AccountAgain(provider: 'alpha', name: 'renamed', key: 'mine'));
    expect(find.text('My account'), findsOneWidget);
    expect(host.began, hasLength(1));
  });

  testWidgets('a method is chosen and begun from the keyboard', (tester) async {
    final host = FakeHost();
    await openDialog(tester, host);
    // The name has the keys as the dialog opens; Tab goes on to the methods.
    var chosen = false;
    for (var i = 0; i < 12 && !chosen; i++) {
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.pump();
      await tester.sendKeyEvent(LogicalKeyboardKey.space);
      await tester.pump();
      chosen = find.byType(RadioGroup<String>).evaluate().isNotEmpty && _chosen(tester) != null;
    }
    expect(chosen, isTrue);
    for (var i = 0; i < 12 && host.began.isEmpty; i++) {
      await tester.sendKeyEvent(LogicalKeyboardKey.tab);
      await tester.pump();
      final focused = FocusManager.instance.primaryFocus?.context;
      final start = focused?.findAncestorWidgetOfExactType<FilledButton>();
      if (start?.key == const Key('account-start')) {
        await tester.sendKeyEvent(LogicalKeyboardKey.enter);
        await frames(tester);
      }
    }
    expect(host.began, hasLength(1));
  });
}

final class _Unknown extends SignInAsk<String> {
  const _Unknown();
}

final class _Renamed extends AccountWords {
  const _Renamed();

  @override
  String get addAccount => 'Connect a service';
}
