// One sign-in as something a screen watches, and the interface an application implements to run them.

import 'dart:async';

import 'account_models.dart';
import 'notifier.dart';

/// A page a sign-in asks the person to open, and the code to confirm there when it has one.
final class SignInPage {
  const SignInPage({required this.url, this.userCode, this.expiresAt});

  /// The wire's `OpenUrl`; null without a `url`. Its `expires_ms` is how long the page stays good, counted from [now], the time
  /// it was received.
  static SignInPage? fromJson(Object? json, {required DateTime now}) {
    if (json is! Map || json['url'] is! String) return null;
    final code = json['user_code'], lasts = json['expires_ms'];
    return SignInPage(
      url: json['url'] as String,
      userCode: code is String ? code : null,
      expiresAt: lasts is int ? now.add(Duration(milliseconds: lasts)) : null,
    );
  }

  final String url;
  final String? userCode;

  /// When the page and its code stop working, when known.
  final DateTime? expiresAt;

  /// Names neither the address nor the code, which are not for a log.
  @override
  String toString() =>
      'SignInPage(${userCode == null ? 'no code' : 'with a code'})';
}

/// A form a sign-in asks, answered with an [R]. A screen knows the kinds it can draw; an application adds its own.
abstract class SignInAsk<R> {
  const SignInAsk();
}

/// A form of fields that travel as they are: a title and the schema of the fields. A field a schema marks `writeOnly`,
/// `x-sensitive` or `format: password` is not asked this way.
final class SignInFormAsk extends SignInAsk<Map<String, Object?>> {
  const SignInFormAsk({required this.title, required this.schema});

  final String title;
  final Map<String, Object?> schema;
}

/// A form whose secrets this application does not seal: the far side takes them over the person's own proven connection and
/// seals them itself. A screen hides what is typed in the fields [schema] marks `writeOnly`, `x-sensitive` or
/// `format: password`, and shows [destination], which says where the values go.
final class UnsealedSignInAsk extends SignInAsk<UnsealedSignInReply> {
  const UnsealedSignInAsk({
    required this.title,
    required this.schema,
    required this.destination,
  });

  final String title, destination;
  final Map<String, Object?> schema;
}

/// The answer to an [UnsealedSignInAsk].
final class UnsealedSignInReply {
  const UnsealedSignInReply({this.plain = const {}, this.secret = const {}});

  /// The fields that are no secret.
  final Map<String, Object?> plain;

  /// The secret fields, as they were typed.
  final Map<String, String> secret;
}

/// Where a sign-in stands.
enum SignInPhase { running, done, failed, cancelled }

/// One sign-in: what it says, the page it wants opened, the form it asks, and how it ends. It can be read whole at any time, so
/// a screen that opens late shows where it stands. The application calls [say], [showPage], [ask], [done], [fail], [lost] and
/// [restore]; a screen calls [answer] and [cancel].
///
/// An answer goes to whoever awaits [ask] and is not kept here.
class SignIn extends ChatNotifier {
  SignIn({
    required this.provider,
    required this.name,
    this.method,
    this.again = false,
    this.key,
    void Function()? onCancel,
  }) : _onCancel = onCancel;

  /// The most lines of [said] kept; the oldest go first.
  static const int maxSaid = 200;

  /// The account provider it signs in through, and the account's name.
  final String provider, name;

  /// The way it signs in; null where the host chose it.
  final String? method;

  /// It signs in again to an account there is.
  final bool again;

  /// The application's own mark of the account, where a provider and a name do not tell one account from another.
  final String? key;

  final void Function()? _onCancel;
  final List<String> _said = [];
  SignInPage? _page;
  SignInAsk<Object?>? _asking;
  void Function(Object? reply)? _reply;
  SignInPhase _phase = SignInPhase.running;
  String? _account, _problem;
  bool _linked = true;

  /// The lines the sign-in printed, oldest first.
  List<String> get said => List.unmodifiable(_said);

  SignInPage? get page => _page;

  /// The form waiting for an answer.
  SignInAsk<Object?>? get asking => _asking;

  SignInPhase get phase => _phase;
  bool get running => _phase == SignInPhase.running;

  /// The account's name once [phase] is [SignInPhase.done].
  String? get account => _account;

  /// Why it failed, once [phase] is [SignInPhase.failed].
  String? get problem => _problem;

  /// False while the connection to where the sign-in runs is down, from [lost] to [restore].
  bool get linked => _linked;

  void say(String line) {
    if (!running) return;
    _said.add(line);
    if (_said.length > maxSaid) _said.removeRange(0, _said.length - maxSaid);
    notifyListeners();
  }

  void showPage(SignInPage page) {
    if (!running) return;
    _page = page;
    notifyListeners();
  }

  /// Puts [ask] to the person, in place of a form still waiting. Completes with their answer, or null when none will come: the
  /// sign-in was cancelled or ended, the connection dropped, or another form took this one's place.
  Future<R?> ask<R>(SignInAsk<R> ask) {
    if (!running) return Future<R?>.value();
    _withdraw();
    final reply = Completer<R?>();
    _asking = ask;
    _reply = (value) => reply.complete(value as R?);
    notifyListeners();
    return reply.future;
  }

  void _withdraw() {
    final reply = _reply;
    _asking = null;
    _reply = null;
    reply?.call(null);
  }

  /// The person's answer to [ask]; true when it was still the form waiting, which takes one answer.
  bool answer<R>(SignInAsk<R> ask, R reply) {
    final take = _reply;
    if (take == null || !identical(ask, _asking)) return false;
    _asking = null;
    _reply = null;
    take(reply);
    notifyListeners();
    return true;
  }

  /// The connection dropped. The sign-in may go on where it runs; a form waiting cannot be answered, so it is withdrawn.
  void lost() {
    if (!running || !_linked) return;
    _linked = false;
    _withdraw();
    notifyListeners();
  }

  /// [said] and [page] are all the far side holds now, in place of what was held here, as after a connection comes back. A form
  /// that was waiting is withdrawn, its [ask] completing with null: one the far side still asks is asked again with [ask], after
  /// this.
  void restore({required Iterable<String> said, SignInPage? page}) {
    if (!running) return;
    final lines = said.toList();
    _said
      ..clear()
      ..addAll(lines.skip(lines.length > maxSaid ? lines.length - maxSaid : 0));
    _page = page;
    _linked = true;
    _withdraw();
    notifyListeners();
  }

  /// It signed in; [account] is the account's name where it is not [name].
  void done([String? account]) =>
      _end(SignInPhase.done, account: account ?? name);

  void fail(String why) => _end(SignInPhase.failed, problem: why);

  /// The person gives up: the screen's Cancel. The application is told once, by `onCancel`.
  void cancel() {
    if (!running) return;
    _end(SignInPhase.cancelled);
    _onCancel?.call();
  }

  void _end(SignInPhase phase, {String? account, String? problem}) {
    if (!running) return;
    _phase = phase;
    _account = account;
    _problem = problem;
    _linked = true;
    _withdraw();
    notifyListeners();
  }

  @override
  void dispose() {
    _withdraw();
    super.dispose();
  }

  @override
  String toString() => 'SignIn($name, ${_phase.name})';
}

/// What the account screens ask of an application: the providers there are and how each signs in, and the sign-ins.
abstract interface class SignInHost {
  /// The account providers, in the order to offer them.
  Future<List<AccountProviderInfo>> providers();

  /// The kinds of account and the sign-in methods of the provider [provider].
  Future<AccountCatalog> catalog(String provider);

  /// Starts signing in by [method] to make the account [name], or to sign in [again] to it. [inputs] answer the method's own
  /// schema and hold no secret: a secret is asked by the sign-in as it runs. [key] is the mark of the account signed in to again,
  /// where the screen was given one. It answers at once with the sign-in, which the application then feeds.
  SignIn begin({
    required String provider,
    required String name,
    String? method,
    Map<String, Object?> inputs = const {},
    bool again = false,
    String? key,
  });

  /// The sign-ins still running, for a screen to pick one up.
  Future<List<SignIn>> underWay();

  /// Whether a sign-in goes on when its screen is closed and [underWay] lists it, so a screen may be left while one runs.
  bool get keepsSignIns;
}
