// A request taken back without a client's answer: it says why, once, and what waits for the answer is told cancelled.
import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:test/test.dart';

import 'support/fakes.dart';

AcpElicitation _form() =>
    const AcpElicitation(sessionId: 's1', message: 'Which one?', fields: []);

void main() {
  test(
    'a permission request taken back says why, and is taken back once',
    () async {
      final (:store, :session, :agent) = started();
      final settled = <PermissionQuestion>[];
      session.onPermissionSettled = settled.add;
      final decision = store.askPermission(request(1), agent);
      final question = session.pendingPermissions.single;
      var changes = 0;
      session.addListener(() => changes++);

      expect(session.withdraw(question, Withdrawal.agent), isTrue);
      expect(session.withdraw(question, Withdrawal.elsewhere), isFalse);
      expect(session.settle(question, const AcpAllow()), isFalse);

      expect(await decision, isA<AcpCancel>());
      expect(question.outcome!.how, Settlement.withdrawn);
      expect(question.outcome!.why, Withdrawal.agent);
      expect(question.outcome!.by, isNull);
      expect(session.pendingPermissions, isEmpty);
      expect(session.settledPermissions, [question]);
      expect(settled, [question]);
      expect(changes, 1);
      expect(
        session.toolEntries['t1']!.tool!.status,
        ToolStatus.pending,
        reason: 'the agent is there to say what became of the call',
      );
      store.dispose();
    },
  );

  test('a question taken back says why, and is taken back once', () async {
    final (:store, :session, :agent) = started();
    final answer = store.askQuestion(_form(), agent);
    final question = session.pendingQuestions.single;

    expect(session.withdrawQuestion(question, Withdrawal.timedOut), isTrue);
    expect(session.withdrawQuestion(question, Withdrawal.agent), isFalse);
    expect(session.settleQuestion(question, const AcpElicitDecline()), isFalse);

    expect(await answer, isA<AcpElicitCancel>());
    expect(question.outcome!.how, Settlement.withdrawn);
    expect(question.outcome!.why, Withdrawal.timedOut);
    expect(session.pendingQuestions, isEmpty);
    expect(session.settledQuestions, [question]);
    store.dispose();
  });

  test('a request already answered is not taken back', () async {
    final (:store, :session, :agent) = started();
    final decision = store.askPermission(request(1), agent);
    final question = session.pendingPermissions.single;
    session.answerPermission(allow: true);

    expect(session.withdraw(question, Withdrawal.agent), isFalse);
    expect(question.outcome!.how, Settlement.answered);
    expect(question.outcome!.why, isNull);
    expect(await decision, isA<AcpAllow>());
    store.dispose();
  });

  test(
    'what a lost connection took back says so, and its tool line stops',
    () async {
      final (:store, :session, :agent) = started();
      final decision = store.askPermission(request(1), agent);
      final answer = store.askQuestion(_form(), agent);
      final permission = session.pendingPermissions.single;
      final form = session.pendingQuestions.single;

      session.detach();

      expect(await decision, isA<AcpCancel>());
      expect(await answer, isA<AcpElicitCancel>());
      expect(permission.outcome!.why, Withdrawal.connection);
      expect(form.outcome!.why, Withdrawal.connection);
      expect(session.toolEntries['t1']!.tool!.status, ToolStatus.stopped);
      store.dispose();
    },
  );
}
