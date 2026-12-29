// What a host adds as `_meta` to the answers of a conversation: one callback for every one of them, whoever it came from.
import 'dart:async';
import 'dart:convert';

import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:test/test.dart';

import 'support/fakes.dart';

/// A policy that answers with [decision], or leaves the request to the person, once [held] is over.
final class _Policy implements PermissionPolicy {
  _Policy({this.decision, this.held});
  final AcpDecision? decision;
  final Future<void>? held;

  @override
  Future<void> prepare(AcpPermissionRequest request) =>
      held ?? Future<void>.value();

  @override
  PermissionReview review(
    AcpPermissionRequest request, {
    required bool forPerson,
  }) => PermissionReview(forPerson: forPerson);

  @override
  PermissionAnswer? answer(
    AcpPermissionRequest request,
    PermissionReview review,
  ) => switch (decision) {
    final decision? => PermissionAnswer(decision, 'A rule answered.'),
    null => null,
  };
}

/// Writes who answered, as a host would, and keeps what it was asked.
PermissionMeta _how(List<String> asked) => (request, decision, by) {
  asked.add('${request.toolCallId} $decision ${by.name}');
  return {'example.org/how': by.name};
};

/// The line an agent gets for a permission request put to a session that [prepare] set up, over a real client.
Future<String> _line(
  void Function(ChatSession session) prepare, {
  void Function(ChatSession session)? then,
}) async {
  final toClient = StreamController<String>();
  final answer = Completer<String>();
  Future<void> send(String line) async {
    final message = jsonDecode(line) as Map<String, dynamic>;
    if (message['method'] == null) return answer.complete(line);
    toClient.add(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': message['id'],
        'result': message['method'] == 'initialize'
            ? {'protocolVersion': 1, 'agentCapabilities': <String, Object?>{}}
            : {'sessionId': 's1'},
      }),
    );
  }

  final store = ChatStore();
  final connection = AcpChatConnection.routed(
    store,
    (decider, elicitor) => AcpClient(
      incoming: toClient.stream,
      send: send,
      decider: decider,
      elicitor: elicitor,
    ),
  );
  await connection.client.initialize();
  await connection.client.openSession(cwd: '/w');
  final session = store.add(
    title: 'Scripted',
    agent: 'Scripted',
    peerId: 'peer-a',
    sessionId: 's1',
  );
  session.attach(connection);
  prepare(session);
  toClient.add(
    jsonEncode({
      'jsonrpc': '2.0',
      'id': 7,
      'method': 'session/request_permission',
      'params': {
        'sessionId': 's1',
        'toolCall': {'toolCallId': 't1', 'title': 'Run'},
        'options': [
          {'optionId': 'yes', 'kind': 'allow_once', 'name': 'Yes'},
        ],
      },
    }),
  );
  await settle();
  then?.call(session);
  final line = await answer.future;
  store.dispose();
  await connection.close();
  return line;
}

void main() {
  const allowed =
      '{"jsonrpc":"2.0","id":7,"result":{"outcome":{"outcome":"selected","optionId":"yes"}';

  test('what a host adds goes to the agent, and nothing without it', () async {
    expect(await _line((s) => s.setBypass(true)), '$allowed}}');
    expect(
      await _line((s) {
        s.permissionMeta = _how([]);
        s.setBypass(true);
      }),
      '$allowed,"_meta":{"example.org/how":"bypass"}}}',
    );
    expect(
      await _line(
        (s) => s.permissionMeta = _how([]),
        then: (s) => s.answerPermission(allow: true),
      ),
      '$allowed,"_meta":{"example.org/how":"person"}}}',
    );
  });

  test(
    'every answer passes the callback once: Bypass, a rule, a person and nobody',
    () async {
      final (:store, :session, :agent) = started(
        limits: const ChatLimits(pendingPermissions: 1),
      );
      final asked = <String>[];
      session.permissionMeta = _how(asked);

      final person = store.askPermission(request(1), agent);
      final tooMany = await store.askPermission(request(2), agent);
      session.settle(
        session.pendingPermissions.single,
        const AcpDeny('not now'),
      );
      expect(tooMany.meta, {'example.org/how': 'nobody'});
      expect((await person).meta, {'example.org/how': 'person'});
      expect((await person as AcpDeny).reason, 'not now');
      expect(session.settledPermissions.last.outcome!.answer!.meta, {
        'example.org/how': 'person',
      }, reason: 'the outcome holds what the agent was told');

      final waiting = store.askPermission(request(3), agent);
      session.setBypass(true);
      expect((await waiting).meta, {'example.org/how': 'bypass'});
      expect((await store.askPermission(request(4), agent)).meta, {
        'example.org/how': 'bypass',
      });
      session.setBypass(false);

      session.permissionPolicy = _Policy(decision: const AcpAllow());
      final ruled = await store.askPermission(request(5), agent);
      expect(ruled, isA<AcpAllow>());
      expect(ruled.meta, {'example.org/how': 'policy'});
      session.permissionPolicy = null;

      final stopped = store.askPermission(request(6), agent);
      await session.cancel();
      expect((await stopped).meta, {'example.org/how': 'nobody'});

      expect(asked, [
        't2 AcpCancel() nobody',
        't1 AcpDeny(not now) person',
        't3 AcpSelect(allow-once) bypass',
        't4 AcpSelect(allow-once) bypass',
        't5 AcpAllow() policy',
        't6 AcpCancel() nobody',
      ]);
      store.dispose();
    },
  );

  test(
    'a request stopped while its policy prepares, and one whose connection ends, pass it too',
    () async {
      final (:store, :session, :agent) = started();
      final asked = <String>[];
      session.permissionMeta = _how(asked);
      final left = store.askPermission(request(1), agent);
      session.detach();
      expect((await left).meta, {'example.org/how': 'nobody'});
      session.attach(agent);
      session.permissionPolicy = _Policy(held: Completer<void>().future);
      final held = store.askPermission(request(2), agent);
      await settle();
      await session.cancel();
      expect((await held).meta, {'example.org/how': 'nobody'});
      expect(asked, ['t1 AcpCancel() nobody', 't2 AcpCancel() nobody']);
      store.dispose();
    },
  );

  test(
    'a request the agent took back is answered already, so nothing is asked',
    () async {
      final (:store, :session, :agent) = started();
      final asked = <String>[];
      session.permissionMeta = _how(asked);
      final back = Completer<void>();
      final answer = store.askPermission(
        request(1, withdrawn: back.future),
        agent,
      );
      back.complete();
      expect((await answer).meta, isNull);
      expect(asked, isEmpty);
      store.dispose();
    },
  );

  test(
    'what a decision carries is kept, and what the host adds goes beside it',
    () async {
      final (:store, :session, :agent) = started();
      session.permissionMeta = (_, _, _) => {'how': 'person', 'more': 1};
      final answer = store.askPermission(request(1), agent);
      session.settle(
        session.pendingPermissions.single,
        const AcpSelect('allow-once', meta: {'how': 'its own'}),
      );
      expect((await answer).meta, {'how': 'its own', 'more': 1});
      store.dispose();
    },
  );

  test(
    'a callback that throws, or gives what JSON cannot hold, loses its meta and not the answer',
    () async {
      final (:store, :session, :agent) = started();
      for (final broken in <PermissionMeta>[
        (_, _, _) => throw StateError('broken'),
        (_, _, _) => {'at': DateTime(2026)},
        (_, _, _) => const {},
        (_, _, _) => null,
      ]) {
        session.permissionMeta = broken;
        final answer = store.askPermission(request(1), agent);
        session.settle(
          session.pendingPermissions.single,
          const AcpSelect('allow-once', meta: {'kept': true}),
        );
        expect((await answer as AcpSelect).optionId, 'allow-once');
        expect((await answer).meta, {'kept': true});
      }
      store.dispose();
    },
  );
}
