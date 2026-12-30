/// The screens that add an account and sign in to one again, over `package:coqui_acp_chat/accounts.dart`, which this exports: an
/// application implements [SignInHost] and calls [showAccountDialog].
///
/// See the package's `AGENTS.md`.
library;

export 'package:coqui_acp_chat/accounts.dart';

export 'src/accounts/dialog.dart' show AccountDialog, showAccountDialog;
export 'src/accounts/options.dart';
export 'src/accounts/panel.dart' show SignInPanel;
export 'src/accounts/words.dart';
export 'src/fields.dart' show FieldWords;
export 'src/secret_cards.dart' show SecretCardEnvironment;
export 'src/secret_words.dart';
