// A sign-in's forms made from a schema: what a method asks before it runs and a form it asks while running, neither of which
// takes a secret, and the form of an [UnsealedSignInAsk], which does.

import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/accounts.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../cards.dart' show plainText, shortLine;
import '../fields.dart';
import '../look.dart';
import 'words.dart';

/// Whether a field's schema marks it a secret. A mark that is anything but false counts.
bool _secret(Object? property) {
  bool marked(Object? value) => value != null && value != false;
  return property is Map && (marked(property['writeOnly']) || marked(property['x-sensitive']) || property['format'] == 'password');
}

/// Whether [schema] has a field that is a secret, which a form that hides nothing may not ask.
bool asksSecret(Map<String, Object?> schema) {
  final properties = schema['properties'];
  return properties is Map && properties.values.any(_secret);
}

List<AcpField> _fieldsOf(Map<String, Object?> schema) {
  final properties = schema['properties'];
  final required = schema['required'];
  return [
    if (properties is Map)
      for (final MapEntry(:key, :value) in properties.entries)
        acpFieldFromSchema('$key', value is Map ? value : const {}, required: required is List && required.contains(key)),
  ];
}

/// The fields of [schema]. [onChanged] takes the values as they stand, or null while they cannot be sent; [schema] has no
/// secret field.
class AccountForm extends StatefulWidget {
  const AccountForm({super.key, required this.schema, required this.words, required this.onChanged});

  final Map<String, Object?> schema;
  final FieldWords words;
  final ValueChanged<Map<String, Object?>?> onChanged;

  @override
  State<AccountForm> createState() => _AccountFormState();
}

class _AccountFormState extends State<AccountForm> {
  late final List<AcpField> _fields = _fieldsOf(widget.schema);
  final FieldsForm _form = FieldsForm();

  @override
  void initState() {
    super.initState();
    _form.start(_fields);
    // The defaults are an answer before anything is typed.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _report();
    });
  }

  @override
  void dispose() {
    _form.clear();
    super.dispose();
  }

  void _report() => widget.onChanged(_form.problem(_fields, widget.words) == null ? Map.of(_form.values) : null);

  void _changed(VoidCallback change) {
    setState(change);
    _report();
  }

  @override
  Widget build(BuildContext context) {
    final problem = _form.problem(_fields, widget.words);
    return Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
      for (final field in _fields)
        Padding(padding: const EdgeInsets.only(top: 8), child: _form.field(context, field, host: 'This app', words: widget.words, changed: _changed)),
      if (problem != null)
        Padding(
          padding: const EdgeInsets.only(top: 8),
          child: Text(problem, style: Theme.of(context).textTheme.labelSmall?.copyWith(fontWeight: FontWeight.w600)),
        ),
    ]);
  }
}

/// The form of an [UnsealedSignInAsk]: its title, where the values go, and its fields, the secret ones hidden. [onSend] takes
/// the answer once; the fields are emptied as it is sent and when the form leaves the tree.
class UnsealedForm extends StatefulWidget {
  const UnsealedForm({super.key, required this.ask, required this.words, required this.onSend});

  final UnsealedSignInAsk ask;
  final AccountWords words;
  final ValueChanged<UnsealedSignInReply> onSend;

  @override
  State<UnsealedForm> createState() => _UnsealedFormState();
}

class _UnsealedFormState extends State<UnsealedForm> {
  final Set<String> _hidden = {};
  late final List<AcpField> _fields = _read();
  final FieldsForm _form = FieldsForm();

  List<AcpField> _read() {
    final properties = widget.ask.schema['properties'];
    if (properties is Map) {
      for (final MapEntry(:key, :value) in properties.entries) {
        if (_secret(value)) _hidden.add('$key');
      }
    }
    return [
      for (final field in _fieldsOf(widget.ask.schema))
        // A secret that is picked and not typed cannot be hidden, so it is not asked.
        if (_hidden.contains(field.name) && field is! AcpTextField && field is! AcpNumberField)
          AcpUnsupportedField(field.name, 'secret', title: field.title, description: field.description, required: field.required)
        else
          field,
    ];
  }

  /// The fields as they start. A secret has no default: what the far side holds is not shown back.
  void _start() {
    _form.start(_fields);
    for (final name in _hidden) {
      _form.values.remove(name);
      _form.controllerOf(name)?.clear();
    }
  }

  @override
  void initState() {
    super.initState();
    _start();
  }

  @override
  void dispose() {
    for (final field in _fields) {
      _form.controllerOf(field.name)?.clear();
    }
    _form.clear();
    super.dispose();
  }

  void _send() {
    final plain = <String, Object?>{};
    final secret = <String, String>{};
    for (final MapEntry(:key, :value) in _form.values.entries) {
      if (_hidden.contains(key)) {
        secret[key] = _form.controllerOf(key)!.text;
      } else {
        plain[key] = value;
      }
    }
    setState(_start);
    widget.onSend(UnsealedSignInReply(plain: plain, secret: secret));
  }

  Widget _secretField(BuildContext context, AcpField field) {
    final number = field is AcpNumberField;
    return secretTextField(
      key: ValueKey('secret-${field.name}'),
      field: field,
      controller: _form.controllerOf(field.name),
      inputFormatters: field is AcpNumberField ? [FilteringTextInputFormatter.allow(RegExp(field.integer ? r'[-0-9]' : r'[-0-9.eE+]'))] : null,
      decoration: InputDecoration(
        labelText: '${shortLine(field.title) ?? shortLine(field.name) ?? widget.words.fields.unnamed}${field.required ? ' *' : ''}',
        helperText: field.description == null ? null : plainText(field.description!),
      ),
      onChanged: (text) => setState(() {
        final value = !number ? text : (field.integer ? int.tryParse(text) : num.tryParse(text));
        value == null || text.isEmpty ? _form.values.remove(field.name) : _form.values[field.name] = value;
      }),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final words = widget.words.fields;
    final problem = _form.problem(_fields, words);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Text(plainText(widget.ask.title), style: theme.textTheme.titleSmall),
        Padding(
          padding: const EdgeInsets.only(top: 4),
          child: Text(
            plainText(widget.ask.destination),
            key: const Key('sign-in-destination'),
            style: theme.textTheme.bodySmall?.copyWith(color: context.chatLook.muted),
          ),
        ),
        for (final field in _fields)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: _hidden.contains(field.name) && (field is AcpTextField || field is AcpNumberField)
                ? _secretField(context, field)
                : _form.field(context, field, host: 'This app', words: words, changed: setState),
          ),
        if (problem != null)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text(problem, style: theme.textTheme.labelSmall?.copyWith(fontWeight: FontWeight.w600)),
          ),
        const SizedBox(height: 8),
        Align(
          alignment: AlignmentDirectional.centerEnd,
          child: FilledButton(
            key: const Key('sign-in-form-send'),
            onPressed: problem == null ? _send : null,
            child: Text(widget.words.send),
          ),
        ),
      ]),
    );
  }
}
