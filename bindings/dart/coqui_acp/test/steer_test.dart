// Words added to a running turn: when an agent is known to take them, what is sent, and what it says became of them.
import 'dart:async';
import 'dart:convert';

import 'package:coqui_acp/coqui_acp.dart';
import 'package:test/test.dart';

const _says = {acpSteerCapability: acpSteerVersion};

class _Agent {
  _Agent(this.version, {this.meta, this.sessionMeta, this.refuse = false});
  final int version;
  final Map<String, Object?>? meta;
  final Map<String, Object?>? sessionMeta;
  final bool refuse;
  final toClient = StreamController<String>();
  final steers = <Map<String, dynamic>>[];
  late final client = AcpClient(incoming: toClient.stream, send: _take);

  void push(String method, Map<String, Object?> params) => toClient.add(
    jsonEncode({'jsonrpc': '2.0', 'method': method, 'params': params}),
  );

  Future<void> _take(String line) async {
    final message = jsonDecode(line) as Map<String, dynamic>;
    final id = message['id'];
    final method = message['method'];
    if (id == null || method == null) return;
    Object? result = <String, Object?>{};
    if (method == 'initialize') {
      final capabilities = {'_meta': ?meta};
      result = version == 1
          ? {'protocolVersion': 1, 'agentCapabilities': capabilities}
          : {
              'protocolVersion': 2,
              'capabilities': {'session': <String, Object?>{}, ...capabilities},
            };
    } else if (method == 'session/new') {
      result = {'sessionId': 's$id', '_meta': ?sessionMeta};
    } else if (method == acpSteerMethod) {
      steers.add(message['params'] as Map<String, dynamic>);
      if (refuse) {
        toClient.add(
          jsonEncode({
            'jsonrpc': '2.0',
            'id': id,
            'error': {'code': -32602, 'message': 'no turn is running'},
          }),
        );
        return;
      }
    }
    toClient.add(jsonEncode({'jsonrpc': '2.0', 'id': id, 'result': result}));
  }
}

void main() {
  for (final version in [1, 2]) {
    test(
      'v$version: an agent that says so takes words in any session',
      () async {
        final agent = _Agent(version, meta: _says);
        await agent.client.initialize();
        final session = await agent.client.openSession(cwd: '/w');
        expect(agent.client.canSteer(session.id), isTrue);
        await agent.client.close();
      },
    );
  }

  test('an agent that says nothing, or another version, does not', () async {
    for (final meta in [
      null,
      {acpSteerCapability: acpSteerVersion + 1},
    ]) {
      final agent = _Agent(1, meta: meta);
      await agent.client.initialize();
      final session = await agent.client.openSession(cwd: '/w');
      expect(agent.client.canSteer(session.id), isFalse);
      await agent.client.close();
    }
  });

  test('the answer that opens a session can say it of that one', () async {
    final agent = _Agent(1, sessionMeta: _says);
    await agent.client.initialize();
    final session = await agent.client.openSession(cwd: '/w');
    expect(agent.client.canSteer(session.id), isTrue);
    expect(agent.client.canSteer('another'), isFalse);
    await agent.client.close();
  });

  test(
    'an update says it of its session alone, and can take it back',
    () async {
      final agent = _Agent(1);
      await agent.client.initialize();
      final one = await agent.client.openSession(cwd: '/w');
      final two = await agent.client.openSession(cwd: '/w');
      Future<void> update(Map<String, Object?> meta) async {
        agent.push('session/update', {
          'sessionId': one.id,
          'update': {'sessionUpdate': 'session_info_update', '_meta': meta},
        });
        await pumpEventQueue();
      }

      await update(_says);
      expect(agent.client.canSteer(one.id), isTrue);
      expect(agent.client.canSteer(two.id), isFalse);
      await update({'else': 1});
      expect(agent.client.canSteer(one.id), isTrue);
      await update({acpSteerCapability: null});
      expect(agent.client.canSteer(one.id), isFalse);
      await agent.client.close();
    },
  );

  test('words go as blocks under the id, and the outcome names it', () async {
    final agent = _Agent(1, meta: _says);
    await agent.client.initialize();
    final session = await agent.client.openSession(cwd: '/w');
    final said = <(String, String, AcpSteerOutcome)>[];
    agent.client.steered.listen(
      (s) => said.add((s.sessionId, s.id, s.outcome)),
    );
    await agent.client.steer(session.id, 'w1', 'also this');
    expect(agent.steers, [
      {
        'sessionId': session.id,
        'id': 'w1',
        'prompt': [
          {'type': 'text', 'text': 'also this'},
        ],
      },
    ]);
    for (final outcome in ['now', 'afterTurn', 'notTaken', 'something else']) {
      agent.push(acpSteered, {
        'sessionId': session.id,
        'id': 'w1',
        'outcome': outcome,
      });
    }
    await pumpEventQueue();
    expect(said, [
      for (final outcome in AcpSteerOutcome.values) (session.id, 'w1', outcome),
    ]);
    await agent.client.close();
  });

  test(
    'a refusal carries the agent\'s code; empty words are not sent',
    () async {
      final agent = _Agent(1, meta: _says, refuse: true);
      await agent.client.initialize();
      final session = await agent.client.openSession(cwd: '/w');
      await expectLater(
        agent.client.steer(session.id, 'w1', 'late'),
        throwsA(isA<AcpFailure>().having((e) => e.code, 'code', -32602)),
      );
      await expectLater(
        agent.client.steer(session.id, 'w2', '  '),
        throwsArgumentError,
      );
      expect(agent.steers, hasLength(1));
      await agent.client.close();
    },
  );
}
