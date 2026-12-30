import 'dart:async';

import 'package:coqui_acp_chat_ui/accounts.dart';

/// The account screens' host with nothing behind it: one service, and a sign-in that shows a code and then succeeds.
class DemoAccounts implements SignInHost {
  final List<SignIn> _signIns = [];

  @override
  bool get keepsSignIns => true;

  @override
  Future<List<AccountProviderInfo>> providers() async => const [AccountProviderInfo(id: 'example', title: 'Example service')];

  @override
  Future<AccountCatalog> catalog(String provider) async => AccountCatalog(
    provider: provider,
    logins: const [
      LoginMethodInfo(id: 'browser', title: 'In the browser', description: 'A page on this computer.', produces: 'subscription'),
      LoginMethodInfo(
        id: 'device',
        title: 'Device code',
        description: 'A code to confirm on a page, from anywhere.',
        produces: 'subscription',
        steps: [LoginMethodInfo.openUrl, LoginMethodInfo.userCode],
        remote: true,
      ),
    ],
  );

  @override
  SignIn begin({required String provider, required String name, String? method, Map<String, Object?> inputs = const {}, bool again = false}) {
    late final Timer page, end;
    final signIn = SignIn(provider: provider, name: name, method: method, again: again, onCancel: () {
      page.cancel();
      end.cancel();
    });
    _signIns.add(signIn);
    page = Timer(const Duration(seconds: 1), () {
      signIn.say('Waiting for you to confirm the code.');
      signIn.showPage(SignInPage(url: 'https://example.com/device', userCode: 'DEMO-1234', expiresAt: DateTime.now().add(const Duration(minutes: 10))));
    });
    end = Timer(const Duration(seconds: 12), signIn.done);
    return signIn;
  }

  @override
  Future<List<SignIn>> underWay() async => [for (final each in _signIns) if (each.running) each];
}
