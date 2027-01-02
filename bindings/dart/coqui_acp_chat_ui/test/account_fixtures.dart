// What the account-screen tests and goldens share: a host of their own, its providers and methods, and the dialog opened over a
// page at a width.
import 'package:coqui_acp/secret.dart';
import 'package:coqui_acp_chat_ui/accounts.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fixtures.dart';
import 'secret_fixtures.dart';

const desktop = Size(1000, 800);
const phone = Size(360, 740);
const widths = [('desktop', desktop), ('phone', phone)];

const alpha = AccountProviderInfo(id: 'alpha', title: 'Alpha');
const beta = AccountProviderInfo(id: 'beta', title: 'Beta');

final catalogs = <String, AccountCatalog>{
  'alpha': AccountCatalog.fromJson({
    'provider': 'alpha',
    'kinds': [
      {'id': 'subscription', 'title': 'Subscription', 'provides': ['oauth'], 'notices': ['One session at a time holds it.']},
      {'id': 'api_key', 'title': 'API key', 'key': true},
    ],
    'logins': [
      {'id': 'browser', 'title': 'In the browser', 'description': 'A page on this computer.', 'produces': 'subscription', 'steps': ['open_url']},
      {'id': 'device', 'title': 'Device code', 'description': 'A code to confirm on a page.', 'produces': 'subscription', 'steps': ['open_url', 'user_code'], 'remote': true},
      {'id': 'key', 'title': 'API key', 'produces': 'api_key', 'steps': ['ask'], 'remote': true},
    ],
  }),
  'beta': AccountCatalog.fromJson({
    'provider': 'beta',
    'kinds': [],
    'logins': [
      {
        'id': 'team',
        'title': 'Team sign-in',
        'produces': 'team',
        'remote': true,
        'inputs': {
          'type': 'object',
          'properties': {
            'org': {'type': 'string', 'title': 'Organisation'},
            'region': {'type': 'string', 'title': 'Region', 'enum': ['eu', 'us'], 'default': 'eu'},
          },
          'required': ['org'],
        },
      },
      {
        'id': 'vault',
        'title': 'Vault',
        'produces': 'team',
        'remote': true,
        'inputs': {
          'type': 'object',
          'properties': {
            'token': {'type': 'string', 'writeOnly': true},
          },
        },
      },
    ],
  }),
};

/// A provider that cannot be used now, and one whose first two methods cannot.
final gone = AccountProviderInfo.fromJson({'id': 'gone', 'title': 'Gone', 'unavailable': 'Not set up on this host'})!;
final delta = AccountCatalog.fromJson({
  'provider': 'alpha',
  'logins': [
    {'id': 'browser', 'title': 'In the browser', 'produces': 'subscription', 'unavailable': 'No browser on this host'},
    {'id': 'device', 'title': 'Device code', 'produces': 'subscription', 'steps': ['open_url', 'user_code'], 'remote': true, 'unavailable': 'Turned off'},
    {'id': 'key', 'title': 'API key', 'produces': 'subscription', 'remote': true},
  ],
});

/// The unsealed form of a code, with a field that is no secret beside it.
const unsealed = UnsealedSignInAsk(
  title: 'The code from the page',
  destination: 'It goes to your gateway, which seals it.',
  schema: {
    'type': 'object',
    'properties': {
      'label': {'type': 'string', 'title': 'Label'},
      'code': {'type': 'string', 'title': 'Code', 'writeOnly': true, 'default': 'held-by-the-far-side'},
    },
    'required': ['code'],
  },
);

/// What the sealed form needs, for an application called Notes.
SecretCardEnvironment appEnvironment() =>
    SecretCardEnvironment(prover: frontend, verifier: frontendChecks(), expected: hostProver.id, host: 'Notes', now: () => now);

typedef Began = ({String provider, String name, String? method, Map<String, Object?> inputs, bool again, String? key});

final class FakeHost implements SignInHost {
  FakeHost({this.keepsSignIns = true, this.listed = const [alpha, beta]});

  @override
  bool keepsSignIns;
  List<AccountProviderInfo> listed;
  Object? providersFail, catalogFail, beginFail;

  /// Catalogs of this host's own, over [catalogs].
  final Map<String, AccountCatalog> own = {};

  /// Held catalogs: a request waits until this completes.
  Future<void>? hold;
  final began = <Began>[];
  final signIns = <SignIn>[];
  final cancelled = <String>[];

  @override
  Future<List<AccountProviderInfo>> providers() async {
    if (providersFail case final error?) throw error;
    return listed;
  }

  @override
  Future<AccountCatalog> catalog(String provider) async {
    await hold;
    if (catalogFail case final error?) throw error;
    return own[provider] ?? catalogs[provider] ?? AccountCatalog(provider: provider);
  }

  @override
  SignIn begin({required String provider, required String name, String? method, Map<String, Object?> inputs = const {}, bool again = false, String? key}) {
    if (beginFail case final error?) throw error;
    began.add((provider: provider, name: name, method: method, inputs: inputs, again: again, key: key));
    return running(name, provider: provider, method: method, again: again, key: key);
  }

  /// A sign-in this host has under way.
  SignIn running(String name, {String provider = 'alpha', String? method, bool again = false, String? key}) {
    final signIn = SignIn(provider: provider, name: name, method: method, again: again, key: key, onCancel: () => cancelled.add(name));
    signIns.add(signIn);
    return signIn;
  }

  @override
  Future<List<SignIn>> underWay() async => keepsSignIns ? [for (final each in signIns) if (each.running) each] : const [];
}

/// Frames for what a press started, without waiting for a spinner to stop, which it never does.
Future<void> frames(WidgetTester tester) async {
  await tester.pump();
  await tester.pump(const Duration(milliseconds: 250));
  await tester.pump(const Duration(milliseconds: 250));
}

/// What the dialogs a test opened came back with, one for each that closed.
final results = <String?>[];

/// Opens the dialog over a page of [size].
Future<void> openDialog(
  WidgetTester tester,
  FakeHost host, {
  Size size = desktop,
  AccountOptions options = const AccountOptions(),
  bool away = false,
  String? provider,
  AccountAgain? again,
  String? method,
  SignIn? signIn,
  Brightness brightness = Brightness.dark,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  results.clear();
  await tester.pumpWidget(MaterialApp(
    debugShowCheckedModeBanner: false,
    theme: theme(brightness: brightness),
    home: Scaffold(
      body: Builder(
        builder: (context) => TextButton(
          onPressed: () async => results.add(
            await showAccountDialog(context, host: host, options: options, away: away, provider: provider, again: again, method: method, signIn: signIn),
          ),
          child: const Text('open'),
        ),
      ),
    ),
  ));
  await tester.tap(find.text('open'));
  await frames(tester);
}

Future<void> press(WidgetTester tester, String key) async {
  final found = find.byKey(Key(key));
  await tester.ensureVisible(found);
  await tester.pump();
  await tester.tap(found);
  await frames(tester);
}

bool enabled(WidgetTester tester, String key) => tester.widget<ButtonStyleButton>(find.byKey(Key(key))).onPressed != null;
