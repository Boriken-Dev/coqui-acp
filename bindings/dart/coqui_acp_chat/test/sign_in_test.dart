// A sign-in as state: every phase, a form asked and answered, and a connection that drops and comes back, driven by a host of the
// test's own that keeps the sign-in where it runs, as a server does.

import 'package:coqui_acp_chat/accounts.dart';
import 'package:test/test.dart';

/// A form answered with a secret, as an application's own kind of ask.
final class SecretAsk extends SignInAsk<String> {
  const SecretAsk();
}

/// The far side: what it holds of each sign-in outlives the connection, and this end is told only while the link is up.
final class FarHost implements SignInHost {
  final Map<String, List<String>> said = {};
  final Map<String, SignInPage> pages = {};
  final List<SignIn> held = [];
  final List<String> cancelled = [];
  final List<Map<String, Object?>> began = [];
  bool linked = true;

  @override
  bool get keepsSignIns => true;

  @override
  Future<List<AccountProviderInfo>> providers() async => const [
    AccountProviderInfo(id: 'alpha', title: 'Alpha'),
  ];

  @override
  Future<AccountCatalog> catalog(String provider) async =>
      AccountCatalog(provider: provider);

  @override
  SignIn begin({
    required String provider,
    required String name,
    String? method,
    Map<String, Object?> inputs = const {},
    bool again = false,
    String? key,
  }) {
    began.add({
      'provider': provider,
      'name': name,
      'method': method,
      'inputs': inputs,
      'again': again,
    });
    final signIn = SignIn(
      provider: provider,
      name: name,
      method: method,
      again: again,
      key: key,
      onCancel: () => cancelled.add(name),
    );
    held.add(signIn);
    said[name] = [];
    return signIn;
  }

  @override
  Future<List<SignIn>> underWay() async => [
    for (final each in held)
      if (each.running) each,
  ];

  void says(SignIn signIn, String line) {
    said[signIn.name]!.add(line);
    if (linked) signIn.say(line);
  }

  void shows(SignIn signIn, SignInPage page) {
    pages[signIn.name] = page;
    if (linked) signIn.showPage(page);
  }

  void drop() {
    linked = false;
    for (final each in held) {
      each.lost();
    }
  }

  void comeBack() {
    linked = true;
    for (final each in held) {
      each.restore(said: said[each.name]!, page: pages[each.name]);
    }
  }
}

void main() {
  SignIn begun(FarHost host) =>
      host.begin(provider: 'alpha', name: 'work', method: 'device');

  test('a sign-in says, shows a page, asks a form and ends done', () async {
    final host = FarHost();
    final signIn = begun(host);
    var told = 0;
    signIn.addListener(() => told++);
    expect(
      (signIn.phase, signIn.running, signIn.linked),
      (SignInPhase.running, true, true),
    );
    expect(signIn.said, isEmpty);
    expect(
      (signIn.page, signIn.asking, signIn.account, signIn.problem),
      (null, null, null, null),
    );

    host.says(signIn, 'Starting');
    host.shows(
      signIn,
      SignInPage(
        url: 'https://example.test/device',
        userCode: 'ABCD-1234',
        expiresAt: DateTime.utc(2030),
      ),
    );
    expect(signIn.said, ['Starting']);
    expect(signIn.page!.userCode, 'ABCD-1234');
    expect(told, 2);

    const form = SignInFormAsk(title: 'Which organisation', schema: {});
    final reply = signIn.ask(form);
    expect(identical(signIn.asking, form), isTrue);
    expect(
      signIn.answer(
        const SignInFormAsk(title: 'Another', schema: {}),
        const {},
      ),
      isFalse,
      reason: 'not the form waiting',
    );
    expect(signIn.answer(form, {'org': 'one'}), isTrue);
    expect(await reply, {'org': 'one'});
    expect(signIn.asking, isNull);
    expect(
      signIn.answer(form, {'org': 'two'}),
      isFalse,
      reason: 'one answer only',
    );

    signIn.done();
    expect(
      (signIn.phase, signIn.running, signIn.account),
      (SignInPhase.done, false, 'work'),
    );
    final after = told;
    signIn.say('late');
    signIn.fail('late');
    signIn.cancel();
    expect(
      (signIn.phase, signIn.said.length, signIn.problem, told),
      (SignInPhase.done, 1, null, after),
    );
    expect(host.cancelled, isEmpty, reason: 'one that ended is not cancelled');
    expect(await host.underWay(), isEmpty);
  });

  test('a sign-in that failed says why and withdraws the form', () async {
    final signIn = begun(FarHost());
    final reply = signIn.ask(const SecretAsk());
    signIn.fail('the code ran out');
    expect(
      (signIn.phase, signIn.problem, signIn.account, signIn.asking),
      (SignInPhase.failed, 'the code ran out', null, null),
    );
    expect(await reply, isNull);
  });

  test(
    'cancelling tells the application once and answers what waits with nothing',
    () async {
      final host = FarHost();
      final signIn = begun(host);
      final reply = signIn.ask(const SecretAsk());
      signIn.cancel();
      signIn.cancel();
      expect((signIn.phase, signIn.asking), (SignInPhase.cancelled, null));
      expect(host.cancelled, ['work']);
      expect(await reply, isNull);
      expect(
        await signIn.ask(const SecretAsk()),
        isNull,
        reason: 'one that ended asks nothing',
      );
      expect(signIn.asking, isNull);
    },
  );

  test('a dropped connection is read whole when it comes back', () async {
    final host = FarHost();
    final signIn = begun(host);
    host.says(signIn, 'Starting');
    const form = SecretAsk();
    final reply = signIn.ask(form);

    host.drop();
    expect(
      (signIn.linked, signIn.phase, signIn.asking),
      (false, SignInPhase.running, null),
    );
    expect(await reply, isNull, reason: 'what waited cannot be answered now');
    expect(signIn.answer(form, 'typed'), isFalse);
    host.says(signIn, 'Open the page');
    host.shows(signIn, const SignInPage(url: 'https://example.test/sign-in'));
    expect(signIn.said, [
      'Starting',
    ], reason: 'nothing arrives while it is down');
    expect(signIn.page, isNull);

    // A screen that opens now finds the same sign-in and where it stands.
    final found = (await host.underWay()).single;
    expect(identical(found, signIn), isTrue);

    host.comeBack();
    expect(signIn.said, ['Starting', 'Open the page']);
    expect(
      (signIn.linked, signIn.page!.url),
      (true, 'https://example.test/sign-in'),
    );
    const again = SecretAsk();
    final second = signIn.ask(again);
    expect(signIn.answer(again, 'typed'), isTrue);
    expect(await second, 'typed');
    signIn.done('work account');
    expect(signIn.account, 'work account');
  });

  test('a restore withdraws a form that no ask follows', () async {
    final signIn = begun(FarHost());
    const form = SecretAsk();
    final reply = signIn.ask(form);
    signIn.restore(said: const ['The code was given up']);
    expect(signIn.asking, isNull);
    expect(signIn.answer(form, 'typed'), isFalse);
    expect(await reply, isNull);
  });

  test('a sign-in that ends while the link is down is ended', () {
    final host = FarHost();
    final signIn = begun(host);
    host.drop();
    signIn.fail('the host forgot it');
    expect((signIn.phase, signIn.linked), (SignInPhase.failed, true));
  });

  test('a second form takes the place of the first', () async {
    final signIn = begun(FarHost());
    const first = SecretAsk(), second = SignInFormAsk(title: 'Two', schema: {});
    final one = signIn.ask(first);
    final two = signIn.ask(second);
    expect(await one, isNull);
    expect(identical(signIn.asking, second), isTrue);
    signIn.dispose();
    expect(await two, isNull, reason: 'disposing leaves nothing waiting');
  });

  test('the lines kept are bounded, from either end of a drop', () {
    final signIn = begun(FarHost());
    for (var n = 0; n <= SignIn.maxSaid; n++) {
      signIn.say('line $n');
    }
    expect((signIn.said.length, signIn.said.first), (SignIn.maxSaid, 'line 1'));
    signIn.lost();
    signIn.restore(
      said: [for (var n = 0; n < SignIn.maxSaid + 5; n++) 'held $n'],
    );
    expect((signIn.said.length, signIn.said.first), (SignIn.maxSaid, 'held 5'));
  });

  test('neither what was typed nor the page is in what it prints', () async {
    final signIn = begun(FarHost());
    const ask = SecretAsk();
    final reply = signIn.ask(ask);
    signIn.showPage(
      const SignInPage(
        url: 'https://example.test/?t=sentinel-url',
        userCode: 'SENTINEL-CODE',
      ),
    );
    signIn.answer(ask, 'sentinel-secret');
    expect(await reply, 'sentinel-secret');
    for (final printed in [
      '$signIn',
      '${signIn.page}',
      '${signIn.asking}',
      signIn.said.join(),
      '${signIn.problem}',
    ]) {
      expect(
        printed.toLowerCase().contains('sentinel'),
        isFalse,
        reason: 'something printed carries what it must not',
      );
    }
  });

  test(
    'the wire shapes are read, and what is of the wrong type is as absent',
    () {
      final catalog = AccountCatalog.fromJson({
        'provider': 'alpha',
        'kinds': [
          {
            'id': 'subscription',
            'title': 'Subscription',
            'endpoints': [
              {
                'key': 'base_url',
                'purpose': 'model_api',
                'default': 'https://api.example.test',
              },
            ],
            'rotates': true,
            'history_portable': true,
            'state_dir': 'yes',
            'notices': ['One at a time', 7],
            'provides': ['oauth'],
          },
          {'title': 'no id'},
          'nonsense',
        ],
        'logins': [
          {
            'id': 'browser',
            'title': 'In the browser',
            'produces': 'subscription',
            'steps': ['open_url'],
          },
          {
            'id': 'device',
            'produces': 'subscription',
            'steps': ['open_url', 'user_code'],
            'remote': true,
            'inputs': {
              'type': 'object',
              'properties': {
                'org': {'type': 'string'},
                'bad': 3,
              },
            },
          },
        ],
      });
      final kind = catalog.kinds.single;
      expect(kind.notices, ['One at a time']);
      expect(
        (
          kind.id,
          kind.rotates,
          kind.historyPortable,
          kind.stateDir,
          kind.modelEndpoint,
        ),
        ('subscription', true, true, false, 'https://api.example.test'),
      );
      final device = catalog.login('device')!;
      expect(device.inputFields.keys, ['org', 'bad']);
      expect((device.title, device.remote), ('device', true));
      expect(device.inputFields['bad'], isEmpty);
      expect(
        catalog.login('browser')!.remote,
        isFalse,
        reason: 'absent is not remote',
      );
      expect(catalog.kind('subscription'), same(kind));
      expect(catalog.preferred(away: true), same(device));
      expect(catalog.preferred(away: false), isNull);
      expect(AccountProviderInfo.fromJson({'id': 'alpha'})!.title, 'alpha');
      expect(AccountProviderInfo.fromJson({'title': 'Alpha'}), isNull);
      expect(AccountCatalog.fromJson(null).logins, isEmpty);
    },
  );

  test('a page counts its time from when it came', () {
    final now = DateTime.utc(2030, 1, 1, 12);
    final page = SignInPage.fromJson({
      'url': 'https://example.test/x',
      'user_code': 'AB',
      'expires_ms': 600000,
    }, now: now)!;
    expect(
      (page.url, page.userCode, page.expiresAt),
      ('https://example.test/x', 'AB', DateTime.utc(2030, 1, 1, 12, 10)),
    );
    final bare = SignInPage.fromJson({
      'url': 'u',
      'expires_ms': 'soon',
    }, now: now)!;
    expect((bare.userCode, bare.expiresAt), (null, null));
    expect(SignInPage.fromJson({'user_code': 'AB'}, now: now), isNull);
  });
}
