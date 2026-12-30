// A schema's form for a sign-in, which never takes a secret: what a method asks before it runs, and a form it asks while running.

import 'package:coqui_acp/coqui_acp.dart';
import 'package:material_ui/material_ui.dart';

import '../fields.dart';

/// Whether [schema] has a field that is a secret, which only the sealed form may ask. A mark that is anything but false counts.
bool asksSecret(Map<String, Object?> schema) {
  final properties = schema['properties'];
  bool marked(Object? value) => value != null && value != false;
  return properties is Map &&
      properties.values.any((each) => each is Map && (marked(each['writeOnly']) || marked(each['x-sensitive']) || each['format'] == 'password'));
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
