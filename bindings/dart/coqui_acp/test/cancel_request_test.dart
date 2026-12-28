// An agent takes back a request of its own with `$/cancel_request`: one still waiting is answered cancelled, once, and any other
// id changes nothing.
import 'dart:async';
import 'dart:convert';

import 'package:coqui_acp/coqui_acp.dart';
import 'package:test/test.dart';

/// An agent in memory: it opens a session, leaves a prompt open, and keeps every answer the client gives its requests.
final class _Agent {
  _Agent(this.version);
  final int version;
  final toClient = StreamController<String>();
  final answers = <Map<String, dynamic>>[];
  Object? promptId;

  Future<void> send(String line) async {
    final message = jsonDecode(line) as Map<String, dynamic>;
    final method = message['method'];
    final id = message['id'];
    if (method == null) return answers.add(message);
    if (method == 'session/prompt') {
      promptId = id;
      return;
    }
    write({
      'id': id,
      'result': switch (method) {
        'initialize' when version == 1 => {
          'protocolVersion': 1,
          'agentCapabilities': <String, Object?>{},
        },
        'initialize' => {
          'protocolVersion': 2,
          'capabilities': {'session': <String, Object?>{}},
        },
        'session/new' => {'sessionId': 's1'},
        _ => <String, Object?>{},
      },
    });
  }

  void write(Map<String, Object?> message) =>
      toClient.add(jsonEncode({'jsonrpc': '2.0', ...message}));

  void ask(Object id) => write({
    'id': id,
    'method': 'session/request_permission',
    'params': {
      'sessionId': 's1',
      'toolCall': {'toolCallId': 't1', 'title': 'Run'},
      'options': [
        {'optionId': 'allow', 'name': 'Yes', 'kind': 'allow_once'},
      ],
    },
  });

  void form(Object id) => write({
    'id': id,
    'method': 'elicitation/create',
    'params': {
      'sessionId': 's1',
      'mode': 'form',
      'message': 'Which one?',
      'requestedSchema': {
        'type': 'object',
        'properties': {
          'name': {'type': 'string'},
        },
      },
    },
  });

  void takeBack(Object? id) => write({
    'method': r'$/cancel_request',
    'params': {'requestId': id},
  });
}

typedef _Asked = ({
  AcpPermissionRequest request,
  Completer<AcpDecision> decide,
});

Future<
  ({
    _Agent agent,
    AcpClient client,
    List<_Asked> asked,
    List<(AcpElicitation, Completer<AcpElicitationAnswer>)> forms,
    List<AcpEvent> events,
  })
>
_connect([int version = 1]) async {
  final agent = _Agent(version);
  final asked = <_Asked>[];
  final forms = <(AcpElicitation, Completer<AcpElicitationAnswer>)>[];
  final client = AcpClient(
    incoming: agent.toClient.stream,
    send: agent.send,
    decider: (request) {
      final decide = Completer<AcpDecision>();
      asked.add((request: request, decide: decide));
      return decide.future;
    },
    elicitor: (request) {
      final answer = Completer<AcpElicitationAnswer>();
      forms.add((request, answer));
      return answer.future;
    },
  );
  final events = <AcpEvent>[];
  client.events.listen(events.add);
  await client.initialize();
  await client.openSession(cwd: '/w');
  return (
    agent: agent,
    client: client,
    asked: asked,
    forms: forms,
    events: events,
  );
}

/// Whether [future] has completed by the time what is queued has run.
Future<bool> _done(Future<void> future) async {
  var done = false;
  unawaited(future.then((_) => done = true));
  await pumpEventQueue();
  return done;
}

Map<String, Object?> _answer(Object id, Map<String, Object?> result) => {
  'jsonrpc': '2.0',
  'id': id,
  'result': result,
};

const _cancelled = {
  'outcome': {'outcome': 'cancelled'},
};
const _allowed = {
  'outcome': {'outcome': 'selected', 'optionId': 'allow'},
};

void main() {
  for (final version in [1, 2]) {
    test(
      'v$version: a permission request taken back is answered cancelled, and what is decided after is not sent',
      () async {
        final (:agent, :client, :asked, :forms, :events) = await _connect(
          version,
        );
        agent.ask(7);
        await pumpEventQueue();
        final (:request, :decide) = asked.single;

        agent.takeBack(7);
        expect(await _done(request.withdrawn!), isTrue);
        expect(agent.answers, [_answer(7, _cancelled)]);
        expect(
          events.whereType<AcpPermission>().map((e) => (e.allowed, e.reason)),
          [(false, 'the agent took the request back')],
        );

        decide.complete(const AcpAllow());
        await pumpEventQueue();
        expect(agent.answers, hasLength(1));
        expect(events.whereType<AcpPermission>(), hasLength(1));
        await client.close();
      },
    );

    test(
      'v$version: a question taken back is answered cancel, and what is said after is not sent',
      () async {
        final (:agent, :client, :asked, :forms, :events) = await _connect(
          version,
        );
        agent.form(8);
        await pumpEventQueue();
        final (request, answer) = forms.single;

        agent.takeBack(8);
        expect(await _done(request.withdrawn!), isTrue);
        expect(agent.answers, [
          _answer(8, {'action': 'cancel'}),
        ]);

        // An answer that does not fit the form, so one that was still looked at would be said.
        answer.complete(const AcpElicitAccept({'other': 1}));
        await pumpEventQueue();
        expect(agent.answers, hasLength(1));
        expect(events.whereType<AcpBlocked>(), isEmpty);
        await client.close();
      },
    );
  }

  test(
    'an id that is unknown, of another type, or of this client\'s own request changes nothing',
    () async {
      final (:agent, :client, :asked, :forms, :events) = await _connect();
      // Left open: closing the client fails it.
      client.prompt('s1', 'hello').ignore();
      await pumpEventQueue();
      agent.ask(7);
      await pumpEventQueue();
      final (:request, :decide) = asked.single;

      agent.takeBack(9);
      agent.takeBack('7');
      agent.takeBack(null);
      agent.takeBack(agent.promptId);
      agent.write({'method': r'$/cancel_request'});
      agent.write({'method': r'$/cancel_request', 'params': 'nonsense'});

      expect(await _done(request.withdrawn!), isFalse);
      expect(agent.answers, isEmpty);
      expect(client.isClosed, isFalse);
      decide.complete(const AcpAllow());
      await pumpEventQueue();
      expect(agent.answers, [_answer(7, _allowed)]);
      await client.close();
    },
  );

  test('a text id is taken back as it was given', () async {
    final (:agent, :client, :asked, :forms, :events) = await _connect();
    agent.ask('req-1');
    await pumpEventQueue();

    agent.takeBack('req-1');
    await pumpEventQueue();

    expect(agent.answers, [_answer('req-1', _cancelled)]);
    await client.close();
  });

  test('one that crosses the answer leaves the one answer sent', () async {
    final (:agent, :client, :asked, :forms, :events) = await _connect();
    agent.ask(7);
    await pumpEventQueue();
    final (:request, :decide) = asked.single;

    decide.complete(const AcpAllow());
    await pumpEventQueue();
    agent.takeBack(7);

    expect(await _done(request.withdrawn!), isFalse);
    expect(agent.answers, [_answer(7, _allowed)]);
    await client.close();
  });
}
