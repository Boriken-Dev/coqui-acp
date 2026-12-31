import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat_ui/src/fields.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('in a browser a code or a key is no password, so none is offered for it', () {
    const code = AcpTextField('code');
    const password = AcpTextField('password');
    expect(secretAutofillHints(code, web: true), [AutofillHints.oneTimeCode]);
    expect(secretAutofillHints(password, web: true), isNull);
    expect(secretAutofillHints(code, web: false), isNull);
  });
}
