// Every word of the account screens, in English and in Spanish.

import 'package:flutter/widgets.dart';

import '../fields.dart';
import '../secret_words.dart';

/// The words of the account screens, in English. An app replaces any of them by extending this, or [SpanishAccountWords], and
/// giving it to `AccountOptions.words`. The words of caney's dialogs (an address to open, what could not be copied) are the
/// app's `ShellWordsScope`.
class AccountWords {
  const AccountWords();

  /// Spanish where the app's locale is, English otherwise.
  static AccountWords of(BuildContext context) =>
      Localizations.maybeLocaleOf(context)?.languageCode == 'es' ? const SpanishAccountWords() : const AccountWords();

  String get addAccount => 'Add account';
  String signInTo(String name) => 'Sign in to $name';
  String get provider => 'Provider';
  String get name => 'Name';
  String get nameHelp => 'What the account is called';
  String get nameMissing => 'Name the account';
  String get nameTaken => 'An account is called that already';
  String get signInWith => 'Sign in with';
  String supports(List<String> standards) => 'Supports ${standards.join(', ')}';

  /// Under a method that cannot be used from where the person is.
  String get notFromHere => 'Works only on the computer the sign-in runs on';
  String get noProviders => 'There is nothing to add an account of.';
  String providersFailed(String error) => 'The services could not be listed: $error';
  String catalogFailed(String title, String error) => 'The host could not say how $title signs in: $error';
  String noMethods(String title) => '$title offers no way to sign in from here.';
  String asksSecretFirst(String method) => '$method asks for a secret before it signs in, which cannot be taken sealed here.';
  String beginFailed(String error) => 'The sign-in could not be started: $error';
  String get underWay => 'Under way';
  String signingIn(String name) => 'Signing in: $name';
  String get show => 'Show';
  String get more => 'More';
  String get signIn => 'Sign in';
  String get cancel => 'Cancel';
  String get back => 'Back';
  String get done => 'Done';
  String get close => 'Close';

  /// Leaves a sign-in running, where it can be picked up later.
  String get later => 'Finish later';
  String get openThisPage => 'Open this page to sign in';
  String get confirmCode => 'and confirm this code there';
  String get copyLink => 'Copy the link';
  String get copyCode => 'Copy the code';
  String get openPage => 'Open the page';
  String goodUntil(String time) => 'Good until $time';
  String get waiting => 'Waiting for the sign-in';
  String get disconnected => 'The connection dropped. Waiting for it to come back.';
  String added(String name) => 'Added $name.';
  String signedIn(String name) => 'Signed in to $name.';
  String failed(String problem) => 'It did not sign in: $problem';
  String get cancelled => 'The sign-in was cancelled.';
  String get send => 'Send';

  /// A form that would have a secret typed where it cannot be sealed.
  String get secretNotSealed => 'This sign-in asks for a secret in a form that cannot seal it, so nothing can be typed here.';
  String get discardTitle => 'Discard what you wrote?';
  String get discardBody => 'No account is added, and what you wrote is not kept.';
  String get discard => 'Discard';
  String get keep => 'Keep writing';

  /// The words of a form that is not secret.
  FieldWords get fields => const AccountFieldWords();

  /// The words of the sealed form.
  SecretWords get secret => const SecretWords();
}

/// A form in the account screens, which have no Decline.
class AccountFieldWords extends FieldWords {
  const AccountFieldWords();

  @override
  String unanswerable(String label) => '$label cannot be answered here, so this can only be cancelled.';
}

/// [AccountWords] in Spanish.
class SpanishAccountWords extends AccountWords {
  const SpanishAccountWords();

  @override
  String get addAccount => 'Añadir cuenta';
  @override
  String signInTo(String name) => 'Iniciar sesión en $name';
  @override
  String get provider => 'Proveedor';
  @override
  String get name => 'Nombre';
  @override
  String get nameHelp => 'Cómo se llama la cuenta';
  @override
  String get nameMissing => 'Ponle nombre a la cuenta';
  @override
  String get nameTaken => 'Ya hay una cuenta con ese nombre';
  @override
  String get signInWith => 'Iniciar sesión con';
  @override
  String supports(List<String> standards) => 'Admite ${standards.join(', ')}';
  @override
  String get notFromHere => 'Solo funciona en el equipo donde se inicia la sesión';
  @override
  String get noProviders => 'No hay nada de lo que añadir una cuenta.';
  @override
  String providersFailed(String error) => 'No se pudieron listar los servicios: $error';
  @override
  String catalogFailed(String title, String error) => 'El servidor no pudo decir cómo se inicia sesión en $title: $error';
  @override
  String noMethods(String title) => '$title no ofrece ninguna forma de iniciar sesión desde aquí.';
  @override
  String asksSecretFirst(String method) => '$method pide un secreto antes de iniciar la sesión, y aquí no se puede recibir sellado.';
  @override
  String beginFailed(String error) => 'No se pudo empezar a iniciar la sesión: $error';
  @override
  String get underWay => 'En curso';
  @override
  String signingIn(String name) => 'Iniciando sesión: $name';
  @override
  String get show => 'Ver';
  @override
  String get more => 'Más';
  @override
  String get signIn => 'Iniciar sesión';
  @override
  String get cancel => 'Cancelar';
  @override
  String get back => 'Atrás';
  @override
  String get done => 'Listo';
  @override
  String get close => 'Cerrar';
  @override
  String get later => 'Terminar luego';
  @override
  String get openThisPage => 'Abre esta página para iniciar sesión';
  @override
  String get confirmCode => 'y confirma allí este código';
  @override
  String get copyLink => 'Copiar el enlace';
  @override
  String get copyCode => 'Copiar el código';
  @override
  String get openPage => 'Abrir la página';
  @override
  String goodUntil(String time) => 'Sirve hasta las $time';
  @override
  String get waiting => 'Esperando el inicio de sesión';
  @override
  String get disconnected => 'Se cortó la conexión. Esperando a que vuelva.';
  @override
  String added(String name) => 'Se añadió $name.';
  @override
  String signedIn(String name) => 'Sesión iniciada en $name.';
  @override
  String failed(String problem) => 'No se inició la sesión: $problem';
  @override
  String get cancelled => 'Se canceló el inicio de sesión.';
  @override
  String get send => 'Enviar';
  @override
  String get secretNotSealed => 'Este inicio de sesión pide un secreto en un formulario que no puede sellarlo, así que aquí no se puede escribir nada.';
  @override
  String get discardTitle => '¿Descartar lo que escribiste?';
  @override
  String get discardBody => 'No se añade ninguna cuenta y lo que escribiste no se guarda.';
  @override
  String get discard => 'Descartar';
  @override
  String get keep => 'Seguir escribiendo';
  @override
  FieldWords get fields => const SpanishFieldWords();
  @override
  SecretWords get secret => const SpanishSecretWords();
}

class SpanishFieldWords extends FieldWords {
  const SpanishFieldWords();

  @override
  String get unnamed => 'Una pregunta';
  @override
  String required(String label) => 'Falta $label.';
  @override
  String unanswerable(String label) => '$label no se puede contestar aquí, así que esto solo se puede cancelar.';
  @override
  String tooShort(String label, int least) => '$label necesita al menos $least caracteres.';
  @override
  String tooLong(String label, int most) => '$label admite como mucho $most caracteres.';
  @override
  String chooseAtLeast(String label, int least) => 'Elige al menos $least en $label.';
  @override
  String chooseAtMost(String label, int most) => 'Elige como mucho $most en $label.';
  @override
  String below(String label, num minimum) => '$label es como mínimo $minimum.';
  @override
  String above(String label, num maximum) => '$label es como máximo $maximum.';
  @override
  String get noType => 'sin tipo';
  @override
  String unsupported(String host, String type) => '$host no puede mostrar una pregunta de este tipo ($type), así que queda sin contestar.';
}

class SpanishSecretWords extends SecretWords {
  const SpanishSecretWords();

  @override
  String get unnamedAgent => 'El agente';
  @override
  String get asks => 'pide un secreto';
  @override
  String get unnamed => 'Una pregunta';
  @override
  String get note => 'Solo los campos marcados Sellado se sellan en este dispositivo para el servidor y se ocultan al agente. Un campo marcado '
      'El agente ve esto se entrega al agente tal como lo escribes, diga lo que diga su título.';
  @override
  String get sealed => 'Sellado: solo el servidor puede leerlo';
  @override
  String get seen => 'El agente ve esto';
  @override
  String get choose => 'Elegir';
  @override
  String get cancel => 'Cancelar';
  @override
  String get decline => 'Rechazar';
  @override
  String get send => 'Enviar sellado';
  @override
  String get paste => 'Pegar';
  @override
  String get show => 'Mostrar';
  @override
  String get hide => 'Ocultar';
  @override
  String get nothingToPaste => 'No hay nada que pegar, o el navegador no lo permitió';
  @override
  String get answered => 'Contestado. El formulario se vació.';
  @override
  String get unverified => 'No se puede comprobar que esta solicitud venga del servidor con el que está emparejada la aplicación, o su '
      'formulario incumple una regla, así que no se puede escribir nada. Al agente solo se le dice que no se te preguntó.';
  @override
  String get sealFailed => 'No se pudo sellar la respuesta, así que no se envió nada. Inténtalo otra vez o cancela.';
  @override
  String moreAfter(int more) => '$more más después de esta';
  @override
  String required(String label) => 'Falta $label.';
  @override
  String doesNotFit(String label) => '$label no cumple lo que se pide.';
  @override
  String notANumber(String label) => '$label no es un número.';
  @override
  String get answerDoesNotFit => 'Una respuesta no cumple lo que se pide.';
  @override
  String unanswerable(String label) => '$label no se puede contestar aquí, así que solo se puede rechazar o cancelar.';
  @override
  String get noType => 'sin tipo';
  @override
  String unsupported(String host, String type) => '$host no puede mostrar una pregunta de este tipo ($type), así que queda sin contestar.';
}
