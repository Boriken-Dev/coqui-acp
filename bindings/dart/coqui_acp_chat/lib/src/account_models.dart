// What a host says an account provider takes, read from the wire shapes of `coqui_acp_api` (`AccountKindInfo`, `LoginMethodInfo`,
// `AccountCatalog`, `AccountProviderInfo`, `OpenUrl`). Nothing here holds a credential. A key it does not know is left, and one of
// the wrong type reads as if it were absent.

Map<String, Object?> _map(Object? value) => value is Map
    ? {for (final MapEntry(:key, :value) in value.entries) '$key': value}
    : const {};

List<String> _texts(Object? value) => [
  if (value is List)
    for (final each in value)
      if (each is String) each,
];

String _text(Object? value, [String fallback = '']) =>
    value is String ? value : fallback;

/// Why something cannot be used now; an empty reason is none.
String? _reason(Object? value) =>
    value is String && value.isNotEmpty ? value : null;

List<T> _listed<T>(Object? value, T? Function(Object?) read) => [
  if (value is List)
    for (final each in value) ?read(each),
];

/// One account provider a host carries: the service a person picks first.
final class AccountProviderInfo {
  const AccountProviderInfo({
    required this.id,
    required this.title,
    this.description = '',
    this.unavailable,
  });

  /// One object with an `id`; null when [json] is none. The `title` is the id where the host gives none.
  static AccountProviderInfo? fromJson(Object? json) {
    final map = _map(json);
    final id = map['id'];
    if (id is! String) return null;
    return AccountProviderInfo(
      id: id,
      title: _text(map['title'], id),
      description: _text(map['description']),
      unavailable: _reason(map['unavailable']),
    );
  }

  /// What the host calls it by.
  final String id;

  /// What a person reads for it.
  final String title;
  final String description;

  /// Why no account of it can be added or signed in to now, for a person to read; null when one can.
  final String? unavailable;
}

/// A URL a kind of account talks to.
final class AccountEndpoint {
  const AccountEndpoint({this.key, required this.purpose, this.fallback});

  static AccountEndpoint? fromJson(Object? json) {
    if (json is! Map) return null;
    final map = _map(json);
    return AccountEndpoint(
      key: map['key'] is String ? map['key'] as String : null,
      purpose: _text(map['purpose']),
      fallback: map['default'] is String ? map['default'] as String : null,
    );
  }

  /// The setting of the kind that holds the URL; null when the provider fixes it.
  final String? key;

  /// `model_api`, `auth`, `proxy` or `service`.
  final String purpose;

  /// The URL used when the setting is absent (`default` on the wire).
  final String? fallback;
}

/// One kind of account a provider takes.
final class AccountKindInfo {
  const AccountKindInfo({
    required this.id,
    required this.title,
    this.description = '',
    this.settings = const {},
    this.endpoints = const [],
    this.rotates = false,
    this.historyPortable = false,
    this.stateDir = false,
    this.renews = false,
    this.notices = const [],
    this.provides = const [],
    this.key = false,
  });

  static AccountKindInfo? fromJson(Object? json) {
    final map = _map(json);
    final id = map['id'];
    if (id is! String) return null;
    return AccountKindInfo(
      id: id,
      title: _text(map['title'], id),
      description: _text(map['description']),
      settings: _map(map['settings']),
      endpoints: _listed(map['endpoints'], AccountEndpoint.fromJson),
      rotates: map['rotates'] == true,
      historyPortable: map['history_portable'] == true,
      stateDir: map['state_dir'] == true,
      renews: map['renews'] == true,
      notices: _texts(map['notices']),
      provides: _texts(map['provides']),
      key: map['key'] == true,
    );
  }

  final String id, title, description;

  /// A schema of the kind's settings.
  final Map<String, Object?> settings;
  final List<AccountEndpoint> endpoints;

  /// A renewal replaces the credential, so one session at a time may hold the account.
  final bool rotates;

  /// A session started on one account of this kind resumes on another.
  final bool historyPortable;
  final bool stateDir, renews;

  /// What using the kind does that the plain sign-in does not, shown before the account is added.
  final List<String> notices;

  /// The credential standards an account of this kind provides.
  final List<String> provides;

  /// An API key or auth token rather than a sign-in.
  final bool key;

  /// The URL the kind talks to as the model's API, when its settings name no other.
  String? get modelEndpoint => endpoints
      .where((each) => each.purpose == 'model_api')
      .firstOrNull
      ?.fallback;
}

/// One way to sign in, which makes an account of the kind it [produces].
final class LoginMethodInfo {
  const LoginMethodInfo({
    required this.id,
    required this.title,
    this.description = '',
    required this.produces,
    this.inputs = const {},
    this.steps = const [],
    this.remote = false,
    this.unavailable,
  });

  static LoginMethodInfo? fromJson(Object? json) {
    final map = _map(json);
    final id = map['id'];
    if (id is! String) return null;
    return LoginMethodInfo(
      id: id,
      title: _text(map['title'], id),
      description: _text(map['description']),
      produces: _text(map['produces']),
      inputs: _map(map['inputs']),
      steps: _texts(map['steps']),
      remote: map['remote'] == true,
      unavailable: _reason(map['unavailable']),
    );
  }

  /// A step of [steps]: the person opens a URL.
  static const openUrl = 'open_url';

  /// A step of [steps]: the person confirms a one-time code on a page.
  static const userCode = 'user_code';

  /// A step of [steps]: the person fills a form.
  static const ask = 'ask';

  /// A step of [steps]: the person copies a code from a page back.
  static const pasteCode = 'paste_code';

  final String id, title, description, produces;

  /// A schema of what is asked before the sign-in runs; empty asks nothing.
  final Map<String, Object?> inputs;

  /// The steps it relays, in the order they can come.
  final List<String> steps;

  /// Whether it works when the person is not at the machine the sign-in runs on.
  final bool remote;

  /// Why it cannot be used now, for a person to read; null when it can.
  final String? unavailable;

  /// The fields [inputs] asks, in its order.
  Map<String, Map<String, Object?>> get inputFields => {
    for (final MapEntry(:key, :value) in _map(inputs['properties']).entries)
      key: _map(value),
  };
}

/// What one provider takes: [kinds], and the [logins] that make them.
final class AccountCatalog {
  const AccountCatalog({
    required this.provider,
    this.kinds = const [],
    this.logins = const [],
  });

  factory AccountCatalog.fromJson(Object? json) {
    final map = _map(json);
    return AccountCatalog(
      provider: _text(map['provider']),
      kinds: _listed(map['kinds'], AccountKindInfo.fromJson),
      logins: _listed(map['logins'], LoginMethodInfo.fromJson),
    );
  }

  final String provider;
  final List<AccountKindInfo> kinds;
  final List<LoginMethodInfo> logins;

  AccountKindInfo? kind(String id) =>
      kinds.where((each) => each.id == id).firstOrNull;
  LoginMethodInfo? login(String id) =>
      logins.where((each) => each.id == id).firstOrNull;

  /// The method chosen before the person chooses one. A person at the machine the sign-in runs on has none chosen. One [away]
  /// from it has the first method that works from there and shows a code to confirm, when there is one that can be used now.
  LoginMethodInfo? preferred({required bool away}) => away
      ? logins
            .where(
              (each) =>
                  each.unavailable == null &&
                  each.remote &&
                  each.steps.contains(LoginMethodInfo.userCode),
            )
            .firstOrNull
      : null;
}
