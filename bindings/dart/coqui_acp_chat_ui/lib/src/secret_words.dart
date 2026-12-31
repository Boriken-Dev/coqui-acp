/// The words `SecretRequestCard` says of its own, in English. An app replaces them by extending this.
class SecretWords {
  const SecretWords();

  /// Who asks, where the card is given no name.
  String get unnamedAgent => 'The agent';

  /// After the name of who asks.
  String get asks => 'asks for a secret';

  /// A field whose schema names it nothing.
  String get unnamed => 'A question';

  /// What holds for every field, above the form.
  String get note => 'Only the fields marked Sealed are sealed on this device for the host and kept from the agent. A field marked The agent '
      'sees this is given to the agent as you type it, whatever its title says.';
  String get sealed => 'Sealed: only the host can read it';
  String get seen => 'The agent sees this';
  String get choose => 'Choose';
  String get cancel => 'Cancel';
  String get decline => 'Decline';
  String get send => 'Send sealed';

  /// The buttons at the end of a secret field, and what it says when a press of Paste brought nothing.
  String get paste => 'Paste';
  String get show => 'Show';
  String get hide => 'Hide';
  String get nothingToPaste => 'Nothing to paste, or the browser did not allow it';
  String get answered => 'Answered. The form was cleared.';
  String get unverified => 'This request cannot be verified as coming from the host this app is paired with, or its form breaks a rule, so '
      'nothing can be entered. The agent is told only that you were not asked.';
  String get sealFailed => 'The answer could not be sealed, so nothing was sent. Try again, or cancel.';
  String moreAfter(int more) => '$more more after this';
  String required(String label) => '$label is required.';
  String doesNotFit(String label) => '$label does not fit what was asked.';
  String notANumber(String label) => '$label is not a number.';
  String get answerDoesNotFit => 'An answer does not fit what was asked.';
  String unanswerable(String label) => '$label cannot be answered here, so only Decline or Cancel can answer this.';

  /// The kind of a field that states none.
  String get noType => 'no type';
  String unsupported(String host, String type) => 'A question of a kind $host cannot show ($type), so it is left unanswered.';
}
