// The form a schema makes, for what is not secret: what was given to each field, why it cannot be sent yet, and each field's
// widget. An agent's question and a sign-in's form draw with it.

import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart' show shortLine;
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'cards.dart' show plainText;
import 'secret_words.dart';

/// The words a form says of its own. An app replaces them by extending this.
class FieldWords {
  const FieldWords();

  /// A field whose schema names it nothing.
  String get unnamed => 'A question';
  String required(String label) => '$label is required.';
  String unanswerable(String label) => '$label cannot be answered here, so only Decline or Cancel can answer this.';
  String tooShort(String label, int least) => '$label needs at least $least characters.';
  String tooLong(String label, int most) => '$label takes at most $most characters.';
  String chooseAtLeast(String label, int least) => 'Choose at least $least for $label.';
  String chooseAtMost(String label, int most) => 'Choose at most $most for $label.';
  String below(String label, num minimum) => '$label is at least $minimum.';
  String above(String label, num maximum) => '$label is at most $maximum.';

  /// The kind of a field that states none.
  String get noType => 'no type';
  String unsupported(String host, String type) => 'A question of a kind $host cannot show ($type), so it is left unanswered.';
}

/// The field a secret is typed into: masked until the person shows it, with a button that pastes the clipboard's text and one
/// that shows or hides what is there. It has no copy or cut (its menu holds Paste alone, for a code shown on a page), no
/// suggestions, and no autofill but what [secretAutofillHints] says. [key] is the text field's.
Widget secretTextField({
  required Key key,
  required AcpField field,
  required TextEditingController? controller,
  required InputDecoration decoration,
  required ValueChanged<String> onChanged,
  List<TextInputFormatter>? inputFormatters,
  SecretWords words = const SecretWords(),
}) => _SecretField(
  key: ObjectKey(controller),
  fieldKey: key,
  field: field,
  controller: controller,
  decoration: decoration,
  onChanged: onChanged,
  inputFormatters: inputFormatters,
  words: words,
);

/// What a browser is told a secret field is. Chrome offers saved passwords on any password input, whatever `autocomplete`
/// says, so a secret that is no password is called a one-time code, which makes the engine use a text input; it is drawn
/// masked all the same. A password keeps the password input, and so does every field outside a browser.
List<String>? secretAutofillHints(AcpField field, {bool web = kIsWeb}) =>
    !web || field.name.toLowerCase().contains('password') ? null : const [AutofillHints.oneTimeCode];

class _SecretField extends StatefulWidget {
  const _SecretField({
    super.key,
    required this.fieldKey,
    required this.field,
    required this.controller,
    required this.decoration,
    required this.onChanged,
    required this.inputFormatters,
    required this.words,
  });

  final Key fieldKey;
  final AcpField field;
  final TextEditingController? controller;
  final InputDecoration decoration;
  final ValueChanged<String> onChanged;
  final List<TextInputFormatter>? inputFormatters;
  final SecretWords words;

  @override
  State<_SecretField> createState() => _SecretFieldState();
}

class _SecretFieldState extends State<_SecretField> {
  bool _shown = false;

  /// The clipboard gave nothing at the last press of Paste.
  bool _nothing = false;

  Future<void> _paste(TextEditingController controller) async {
    String? text;
    try {
      text = (await Clipboard.getData(Clipboard.kTextPlain))?.text?.trim();
    } on Object {
      // A browser that refuses the clipboard throws.
      text = null;
    }
    if (!mounted) return;
    if (text == null || text.isEmpty) return setState(() => _nothing = true);
    var value = TextEditingValue(text: text, selection: TextSelection.collapsed(offset: text.length));
    for (final each in widget.inputFormatters ?? const <TextInputFormatter>[]) {
      value = each.formatEditUpdate(controller.value, value);
    }
    setState(() => _nothing = false);
    controller.value = value;
    widget.onChanged(value.text);
  }

  Widget _button(String name, String label, IconData icon, VoidCallback onPressed) => IconButton(
    key: Key('$name-${widget.field.name}'),
    tooltip: label,
    icon: Icon(icon, size: 20),
    constraints: const BoxConstraints(minWidth: 48, minHeight: 48),
    onPressed: onPressed,
  );

  @override
  Widget build(BuildContext context) {
    final field = widget.field, controller = widget.controller, words = widget.words;
    final text = Actions(
      // Shown or not, what is in it is not copied out.
      actions: {CopySelectionTextIntent: DoNothingAction()},
      child: TextField(
        key: widget.fieldKey,
        controller: controller,
        obscureText: !_shown,
        contextMenuBuilder: (context, state) {
          final paste = [for (final item in state.contextMenuButtonItems) if (item.type == ContextMenuButtonType.paste) item];
          return paste.isEmpty
              ? const SizedBox.shrink()
              : AdaptiveTextSelectionToolbar.buttonItems(anchors: state.contextMenuAnchors, buttonItems: paste);
        },
        enableSuggestions: false,
        autocorrect: false,
        enableIMEPersonalizedLearning: false,
        autofillHints: secretAutofillHints(field),
        keyboardType: field is AcpNumberField ? TextInputType.numberWithOptions(decimal: !field.integer, signed: true) : TextInputType.visiblePassword,
        decoration: widget.decoration.copyWith(
          suffixIcon: controller == null
              ? null
              : Row(mainAxisSize: MainAxisSize.min, children: [
                  _button('paste', words.paste, Icons.content_paste, () => _paste(controller)),
                  _button('reveal', _shown ? words.hide : words.show, _shown ? Icons.visibility_off : Icons.visibility, () => setState(() => _shown = !_shown)),
                ]),
        ),
        inputFormatters: widget.inputFormatters,
        onChanged: (text) {
          if (_nothing) setState(() => _nothing = false);
          widget.onChanged(text);
        },
      ),
    );
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      text,
      if (_nothing)
        Semantics(
          liveRegion: true,
          child: Text(words.nothingToPaste, style: Theme.of(context).textTheme.labelSmall),
        ),
    ]);
  }
}

/// What a person has given the fields of one form. [clear] it when the form goes.
class FieldsForm {
  /// What was given so far, by name; a field with no value is left out.
  final Map<String, Object> values = {};
  final Map<String, TextEditingController> _texts = {};

  /// Starts at the values the schema gave as defaults; called again, puts the fields back there.
  void start(List<AcpField> fields) {
    values.clear();
    for (final field in fields) {
      final start = switch (field) {
        AcpTextField(:final defaultValue) => defaultValue,
        AcpChoiceField(:final defaultValue) => defaultValue,
        AcpChoicesField(:final defaultValue) => defaultValue,
        AcpNumberField(:final defaultValue) => defaultValue,
        AcpBooleanField(:final defaultValue) => defaultValue,
        AcpUnsupportedField() => null,
      };
      if (start != null) values[field.name] = start;
      if (field is AcpTextField || field is AcpNumberField) {
        (_texts[field.name] ??= TextEditingController()).text = start == null ? '' : '$start';
      }
    }
  }

  /// What the text or number field [name] holds, as typed; null for a field of another kind.
  TextEditingController? controllerOf(String name) => _texts[name];

  void clear() {
    for (final controller in _texts.values) {
      controller.dispose();
    }
    _texts.clear();
    values.clear();
  }

  /// Why the answer cannot be sent yet, or null when it can.
  String? problem(List<AcpField> fields, FieldWords words) {
    for (final field in fields) {
      final value = values[field.name];
      final label = shortLine(field.title) ?? shortLine(field.name) ?? words.unnamed;
      if (value == null) {
        if (field.required) return field is AcpUnsupportedField ? words.unanswerable(label) : words.required(label);
        continue;
      }
      switch (field) {
        case AcpTextField(:final minLength, :final maxLength):
          final length = (value as String).runes.length;
          if (minLength != null && length < minLength) return words.tooShort(label, minLength);
          if (maxLength != null && length > maxLength) return words.tooLong(label, maxLength);
        case AcpChoicesField(:final minItems, :final maxItems):
          final count = (value as List).length;
          if (minItems != null && count < minItems) return words.chooseAtLeast(label, minItems);
          if (maxItems != null && count > maxItems) return words.chooseAtMost(label, maxItems);
        case AcpNumberField(:final minimum, :final maximum):
          if (minimum != null && (value as num) < minimum) return words.below(label, minimum);
          if (maximum != null && (value as num) > maximum) return words.above(label, maximum);
        default:
          break;
      }
    }
    return null;
  }

  /// The widget of [field], keyed `question-<name>`. [changed] applies a change and draws again; [host] is what the app calls
  /// itself.
  Widget field(BuildContext context, AcpField field, {required String host, required FieldWords words, required void Function(VoidCallback) changed}) {
    final title = shortLine(field.title) ?? shortLine(field.name) ?? words.unnamed;
    final description = field.description == null ? null : plainText(field.description!);
    final label = '$title${field.required ? ' *' : ''}';
    void set(Object? value) => changed(() => value == null ? values.remove(field.name) : values[field.name] = value);
    final key = ValueKey('question-${field.name}');
    switch (field) {
      case AcpTextField(:final format):
        final helper = [?description, ?shortLine(format)].join(' · ');
        return TextField(
          key: key,
          controller: _texts[field.name],
          decoration: InputDecoration(labelText: label, helperText: helper.isEmpty ? null : helper, helperMaxLines: 20),
          onChanged: (text) => set(text.isEmpty ? null : text),
        );
      case AcpNumberField(:final integer):
        return TextField(
          key: key,
          controller: _texts[field.name],
          keyboardType: TextInputType.numberWithOptions(decimal: !integer, signed: true),
          inputFormatters: [FilteringTextInputFormatter.allow(RegExp(integer ? r'[-0-9]' : r'[-0-9.eE+]'))],
          decoration: InputDecoration(labelText: label, helperText: description, helperMaxLines: 20),
          onChanged: (text) => set(integer ? int.tryParse(text) : num.tryParse(text)),
        );
      case AcpBooleanField():
        return SwitchListTile(
          key: key,
          contentPadding: EdgeInsets.zero,
          title: Text(label),
          subtitle: description == null ? null : Text(description),
          value: values[field.name] == true,
          onChanged: set,
        );
      case AcpChoiceField(:final options):
        return _Labelled(label: label, description: description, child: Wrap(spacing: 6, runSpacing: 4, children: [
          for (final option in options)
            _Described(
              description: option.description,
              child: ChoiceChip(
                key: ValueKey('question-${field.name}-${option.value}'),
                label: Text(shortLine(option.title) ?? shortLine(option.value) ?? '?'),
                selected: values[field.name] == option.value,
                onSelected: (on) => set(on ? option.value : null),
              ),
            ),
        ]));
      case AcpChoicesField(:final options):
        final chosen = [...(values[field.name] as List<String>?) ?? const <String>[]];
        return _Labelled(label: label, description: description, child: Wrap(spacing: 6, runSpacing: 4, children: [
          for (final option in options)
            _Described(
              description: option.description,
              child: FilterChip(
                key: ValueKey('question-${field.name}-${option.value}'),
                label: Text(shortLine(option.title) ?? shortLine(option.value) ?? '?'),
                selected: chosen.contains(option.value),
                onSelected: (on) {
                  // What is chosen now, which a tap since this was built may have changed.
                  final chosen = [...(values[field.name] as List<String>?) ?? const <String>[]];
                  on ? chosen.add(option.value) : chosen.remove(option.value);
                  // The answer keeps the order the options were given in.
                  final ordered = [for (final each in options) if (chosen.contains(each.value)) each.value];
                  set(ordered.isEmpty ? null : ordered);
                },
              ),
            ),
        ]));
      case AcpUnsupportedField(:final type):
        return _Labelled(
          label: label,
          description: description,
          child: Text(words.unsupported(host, shortLine(type) ?? words.noType), style: Theme.of(context).textTheme.labelSmall),
        );
    }
  }
}

/// A choice, with its description as a tooltip when it has one.
class _Described extends StatelessWidget {
  const _Described({required this.description, required this.child});

  final String? description;
  final Widget child;

  @override
  Widget build(BuildContext context) => description == null ? child : Tooltip(message: plainText(description!), child: child);
}

class _Labelled extends StatelessWidget {
  const _Labelled({required this.label, required this.child, this.description});

  final String label;
  final String? description;
  final Widget child;

  @override
  Widget build(BuildContext context) => Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
    Text(label, style: Theme.of(context).textTheme.labelLarge),
    if (description != null) Text(description!, style: Theme.of(context).textTheme.bodySmall),
    const SizedBox(height: 4),
    child,
  ]);
}
