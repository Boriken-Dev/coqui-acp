import 'secret.dart';

/// What the cards of the secret-prompt extension (`docs/secrets.md` of coqui-acp) need from the app, the same for every request: who
/// the person's own identity is and how it proves, which identities it knows, and which one the host is.
///
/// The identity's key stays wherever the app keeps it: [prover] and [verifier] take functions, never a key.
final class SecretCardEnvironment {
  const SecretCardEnvironment({
    required this.prover,
    required this.verifier,
    required this.expected,
    this.host = 'This app',
    this.now,
  });

  /// This frontend's identity, which binds the answer of a request and the key of a show.
  final AcpSecretProver prover;

  /// Checks what the host sent; its [AcpSecretVerifier.own] is [prover]'s id and it knows [expected].
  final AcpSecretVerifier verifier;

  /// The only identity a request may come from: the host this app is paired with. Another one that [verifier] knows is refused.
  final AcpIdentityId expected;

  /// What the app calls itself in the cards' sentences.
  final String host;

  /// The clock, in Unix seconds; the system's when null. A test sets it.
  final int Function()? now;

  int get seconds => now?.call() ?? DateTime.now().millisecondsSinceEpoch ~/ 1000;
}
