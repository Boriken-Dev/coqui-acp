// A request taken back without a client's answer: it says why, once, and what waits for the answer is told cancelled.
import 'dart:async';

import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:test/test.dart';

import 'support/fakes.dart';

AcpElicitation _form([Future<void>? withdrawn]) => AcpElicitation(
  sessionId: 's1',
  message: 'Which one?',
  fields: const [],
  withdrawn: withdrawn,
);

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

  group('what the agent takes back', () {
    test('a permission request leaves the person', () async {
      final (:store, :session, :agent) = started();
      final taken = Completer<void>();
      final decision = store.askPermission(
        request(1, withdrawn: taken.future),
        agent,
      );
      final question = session.pendingPermissions.single;

      taken.complete();

      expect(await decision, isA<AcpCancel>());
      expect(question.outcome!.why, Withdrawal.agent);
      expect(session.pendingPermissions, isEmpty);
      store.dispose();
    });

    test('a question leaves the person', () async {
      final (:store, :session, :agent) = started();
      final taken = Completer<void>();
      final answer = store.askQuestion(_form(taken.future), agent);
      final question = session.pendingQuestions.single;

      taken.complete();

      expect(await answer, isA<AcpElicitCancel>());
      expect(question.outcome!.why, Withdrawal.agent);
      expect(session.pendingQuestions, isEmpty);
      store.dispose();
    });

    test('after the person answered, their answer stays', () async {
      final (:store, :session, :agent) = started();
      final taken = Completer<void>();
      final decision = store.askPermission(
        request(1, withdrawn: taken.future),
        agent,
      );
      final question = session.pendingPermissions.single;
      session.answerPermission(allow: true);

      taken.complete();
      await settle();

      expect(question.outcome!.how, Settlement.answered);
      expect(await decision, isA<AcpAllow>());
      store.dispose();
    });

    test('while the policy is still reading, no card ever shows', () async {
      final (:store, :session, :agent) = started();
      final policy = _HeldPolicy();
      session.permissionPolicy = policy;
      final first = Completer<void>();
      final second = Completer<void>();
      final one = store.askPermission(
        request(1, withdrawn: first.future),
        agent,
      );
      final two = store.askPermission(
        request(2, withdrawn: second.future),
        agent,
      );
      final three = store.askPermission(request(3), agent);
      await settle();

      first.complete();
      second.complete();
      expect(await one, isA<AcpCancel>());
      expect(await two, isA<AcpCancel>());
      policy.gate.complete();
      await settle();

      expect(policy.prepared, ['t1', 't3'], reason: 't2 had already gone');
      expect(session.pendingPermissions.single.toolCallId, 't3');
      expect(session.settledPermissions, isEmpty);
      session.answerPermission(allow: true);
      expect(await three, isA<AcpAllow>());
      store.dispose();
    });
  });
}

/// Holds the preparation of `t1` until [gate] completes, and leaves every answer to the person.
final class _HeldPolicy implements PermissionPolicy {
  final gate = Completer<void>();
  final prepared = <String>[];

  @override
  Future<void> prepare(AcpPermissionRequest request) async {
    prepared.add(request.toolCallId);
    if (request.toolCallId == 't1') await gate.future;
  }

  @override
  PermissionReview review(
    AcpPermissionRequest request, {
    required bool forPerson,
  }) => const PermissionReview();

  @override
  PermissionAnswer? answer(
    AcpPermissionRequest request,
    PermissionReview review,
  ) => null;
}
