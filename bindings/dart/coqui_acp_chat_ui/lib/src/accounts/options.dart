// What an application brings to the account screens: its icons and names, its own part under "More", and its own forms.

import 'package:coqui_acp/secret.dart';
import 'package:coqui_acp_chat/accounts.dart';
import 'package:flutter/widgets.dart';

import '../secret_cards.dart' show SecretCardEnvironment;
import 'words.dart';

/// A sign-in asking for values through the secret-prompt extension: [request] drawn as `SecretRequestCard`, whose sealed reply
/// is the answer. The application that hands it to `SignIn.ask` sends the reply to its host.
final class SealedSignInAsk extends SignInAsk<AcpSecretRequestReply> {
  const SealedSignInAsk(this.request, this.environment);

  final AcpSecretRequestParams request;
  final SecretCardEnvironment environment;
}

/// What the person has chosen so far, for [AccountOptions.more].
final class AccountDraft {
  const AccountDraft({required this.provider, required this.name, this.method});

  final AccountProviderInfo provider;
  final String name;
  final LoginMethodInfo? method;
}

/// The account a person signs in to again.
final class AccountAgain {
  const AccountAgain({required this.provider, required this.name, this.kind, this.key});

  /// The account provider it is of, and its name.
  final String provider, name;

  /// The application's own mark of the account. A sign-in under way is this account's when its [SignIn.key] is the same; where
  /// either has none, when its provider and name are.
  final String? key;

  /// Its kind: only the methods that produce it are offered. Every method is, when null.
  final String? kind;
}

/// What an application hands the account screens. Each is optional.
final class AccountOptions {
  const AccountOptions({
    this.words,
    this.providerIcon,
    this.methodIcon,
    this.standardTitle,
    this.suggestName,
    this.taken,
    this.more,
    this.unavailableAction,
    this.inputs,
    this.ask,
  });

  /// Null: [AccountWords.of] the app's locale.
  final AccountWords? words;

  /// The mark of a provider, about 18 px. None: the screens draw none.
  final Widget? Function(BuildContext context, AccountProviderInfo provider)? providerIcon;

  /// The mark beside a sign-in method, about 24 px.
  final Widget? Function(BuildContext context, AccountProviderInfo provider, LoginMethodInfo method)? methodIcon;

  /// What a person reads for a credential standard a kind provides; the id when null.
  final String Function(String standard)? standardTitle;

  /// What a new account's name starts from, the provider's id when null. A number follows it while the name is [taken].
  final String Function(AccountProviderInfo provider)? suggestName;

  /// Whether an account is called [name] already.
  final bool Function(String name)? taken;

  /// The application's own part of the form, under "More"; null draws no "More". It is built again as the draft changes, so what
  /// it holds the application keeps, or keys.
  final Widget? Function(BuildContext context, AccountDraft draft)? more;

  /// An action beside a reachable method the catalog marks unavailable. After the action succeeds, call [reload] to
  /// read that provider's catalog again and keep the name in the form.
  final Widget? Function(BuildContext context, AccountProviderInfo provider, LoginMethodInfo method, Future<void> Function() reload)?
  unavailableAction;

  /// The application's form for what a method asks before it runs, in place of the screens' own; null for a method leaves the
  /// screens' form. [onChanged] takes the values, or null while they cannot be sent; call it from an event or after a frame,
  /// never while building. It holds no secret.
  final Widget? Function(BuildContext context, LoginMethodInfo method, ValueChanged<Map<String, Object?>?> onChanged)? inputs;

  /// The application's widget for a form the sign-in asks, in place of the screens' own; null leaves the screens'. It answers
  /// with `signIn.answer(ask, reply)`. A [SignInAsk] of the application's own kind is drawn by this alone.
  final Widget? Function(BuildContext context, SignIn signIn, SignInAsk<Object?> ask)? ask;
}
