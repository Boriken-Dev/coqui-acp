// A sign-in's forms made from a schema: what a method asks before it runs and a form it asks while running, neither of which
// takes a secret, and the form of an [UnsealedSignInAsk], which does.

import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/accounts.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart' show shortLine;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../cards.dart' show plainText;
import '../fields.dart';
import '../look.dart';
import 'words.dart';

/// Whether a field's schema marks it a secret. A mark that is anything but false counts.
bool _secret(Object? property) {
  bool marked(Object? value) => value != null && value != false;
  if (property is! Map) return false;
  final one = _oneType(property);
  return marked(one['writeOnly']) || marked(one['x-sensitive']) || one['format'] == 'password';
}

/// A schema that also allows nothing (`["string", "null"]`, or `anyOf` with a `null` arm) as the one thing it asks: a field
/// left empty is not sent.
Map _oneType(Map property) {
  if (property['type'] case final List types) {
    final others = [for (final each in types) if (each != 'null') each];
    return others.length == 1 ? {...property, 'type': others.single} : property;
  }
  if (property['anyOf'] case final List arms) {
    final others = [for (final each in arms) if (!(each is Map && each['type'] == 'null')) each];
    if (others case [final Map only]) return {...property, ...only}..remove('anyOf');
  }
  return property;
}

/// What a field is made from. A description says what to type, so the format's own name (`email`, `uri`) is not added to it.
Map _asked(Object? property) {
  if (property is! Map) return const {};
  final one = _oneType(property);
  return one['description'] == null ? one : ({...one}..remove('format'));
}

/// Words are shown whole.
const _helperLines = 20;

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
        acpFieldFromSchema('$key', _asked(value), required: required is List && required.contains(key)),
  ];
}

/// Whether a form holds a required question it cannot show, which is said at once: nothing the person does clears it.
bool _unanswerable(List<AcpField> fields) => fields.any((field) => field is AcpUnsupportedField && field.required);

/// The fields of [schema]. [onChanged] takes the values as they stand, or null while they cannot be sent; [schema] has no
/// secret field.
class AccountForm extends StatefulWidget {
  const AccountForm({super.key, required this.schema, required this.words, required this.onChanged, this.tried = false});

  final Map<String, Object?> schema;
  final FieldWords words;
  final ValueChanged<Map<String, Object?>?> onChanged;

  /// The person pressed Send.
  final bool tried;

  @override
  State<AccountForm> createState() => _AccountFormState();
}

class _AccountFormState extends State<AccountForm> {
  late final List<AcpField> _fields = _fieldsOf(widget.schema);
  final FieldsForm _form = FieldsForm();
  bool _touched = false;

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
    _touched = true;
    setState(change);
    _report();
  }

  @override
  Widget build(BuildContext context) {
    final problem = widget.tried || _touched || _unanswerable(_fields) ? _form.problem(_fields, widget.words) : null;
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

  /// The person typed, or pressed Send.
  bool _touched = false;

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
    if (_form.problem(_fields, widget.words.fields) != null) return setState(() => _touched = true);
    final plain = <String, Object?>{};
    final secret = <String, String>{};
    for (final MapEntry(:key, :value) in _form.values.entries) {
      if (_hidden.contains(key)) {
        secret[key] = _form.controllerOf(key)!.text;
      } else {
        plain[key] = value;
      }
    }
    setState(() {
      _start();
      _touched = false;
    });
    widget.onSend(UnsealedSignInReply(plain: plain, secret: secret));
  }

  Widget _secretField(BuildContext context, AcpField field) {
    final number = field is AcpNumberField;
    return secretTextField(
      words: widget.words.secret,
      key: ValueKey('secret-${field.name}'),
      field: field,
      controller: _form.controllerOf(field.name),
      inputFormatters: field is AcpNumberField ? [FilteringTextInputFormatter.allow(RegExp(field.integer ? r'[-0-9]' : r'[-0-9.eE+]'))] : null,
      decoration: InputDecoration(
        labelText: '${shortLine(field.title) ?? shortLine(field.name) ?? widget.words.fields.unnamed}${field.required ? ' *' : ''}',
        helperText: field.description == null ? null : plainText(field.description!),
        helperMaxLines: _helperLines,
      ),
      onChanged: (text) => setState(() {
        _touched = true;
        final value = !number ? text : (field.integer ? int.tryParse(text) : num.tryParse(text));
        value == null || text.isEmpty ? _form.values.remove(field.name) : _form.values[field.name] = value;
      }),
    );
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final words = widget.words.fields;
    final problem = _touched || _unanswerable(_fields) ? _form.problem(_fields, words) : null;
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
                : _form.field(context, field, host: 'This app', words: words, changed: (change) => setState(() {
                    _touched = true;
                    change();
                  })),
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
            onPressed: _unanswerable(_fields) ? null : _send,
            child: Text(widget.words.send),
          ),
        ),
      ]),
    );
  }
}
