// A permission decision's `meta` goes out as the response's `_meta`; without it the response is what it always was.
import 'dart:async';
import 'dart:convert';

import 'package:coqui_acp/coqui_acp.dart';
import 'package:test/test.dart';

/// The line the client answers request 7 with, when the decider says [decision] to a request offering [kinds].
Future<String> _answered(
  AcpDecision decision, {
  List<String> kinds = const ['allow_once', 'reject_once'],
  Object? requestMeta,
  void Function(AcpPermissionRequest request)? asked,
}) async {
  final toClient = StreamController<String>();
  final answer = Completer<String>();
  Future<void> send(String line) async {
    final message = jsonDecode(line) as Map<String, dynamic>;
    final method = message['method'];
    if (method == null) return answer.complete(line);
    toClient.add(
      jsonEncode({
        'jsonrpc': '2.0',
        'id': message['id'],
        'result': method == 'initialize'
            ? {'protocolVersion': 1, 'agentCapabilities': <String, Object?>{}}
            : {'sessionId': 's1'},
      }),
    );
  }

  final client = AcpClient(
    incoming: toClient.stream,
    send: send,
    decider: (request) async {
      asked?.call(request);
      return decision;
    },
  );
  await client.initialize();
  await client.openSession(cwd: '/w');
  toClient.add(
    jsonEncode({
      'jsonrpc': '2.0',
      'id': 7,
      'method': 'session/request_permission',
      'params': {
        'sessionId': 's1',
        'toolCall': {'toolCallId': 't1', 'title': 'Run'},
        'options': [
          for (final kind in kinds) {'optionId': kind, 'kind': kind},
        ],
        '_meta': ?requestMeta,
      },
    }),
  );
  final line = await answer.future;
  await client.close();
  return line;
}

String _line(String result) => '{"jsonrpc":"2.0","id":7,"result":$result}';

const _cancelled = '"outcome":{"outcome":"cancelled"}';
String _selected(String id) =>
    '"outcome":{"outcome":"selected","optionId":"$id"}';

void main() {
  const meta = {
    'example.org/how': {'by': 'person'},
  };
  const sent = '"_meta":{"example.org/how":{"by":"person"}}';

  test('the decider is given the request\'s own meta', () async {
    Map<String, dynamic>? heard;
    await _answered(
      const AcpCancel(),
      requestMeta: meta,
      asked: (request) => heard = request.meta,
    );
    expect(heard, meta);
  });

  test('without meta the response is its outcome alone', () async {
    expect(
      await _answered(const AcpSelect('allow_once')),
      _line('{${_selected('allow_once')}}'),
    );
    expect(
      await _answered(const AcpAllow()),
      _line('{${_selected('allow_once')}}'),
    );
    expect(
      await _answered(const AcpDeny('no')),
      _line('{${_selected('reject_once')}}'),
    );
    expect(await _answered(const AcpCancel()), _line('{$_cancelled}'));
  });

  test('every decision takes its meta with it', () async {
    expect(
      await _answered(const AcpSelect('reject_once', meta: meta)),
      _line('{${_selected('reject_once')},$sent}'),
    );
    expect(
      await _answered(const AcpAllow(meta: meta)),
      _line('{${_selected('allow_once')},$sent}'),
    );
    expect(
      await _answered(const AcpDeny('no', meta: meta)),
      _line('{${_selected('reject_once')},$sent}'),
    );
    expect(
      await _answered(const AcpCancel(meta: meta)),
      _line('{$_cancelled,$sent}'),
    );
  });

  test('a decision that comes to cancelled keeps its meta', () async {
    expect(
      await _answered(const AcpSelect('other', meta: meta)),
      _line('{$_cancelled,$sent}'),
    );
    expect(
      await _answered(const AcpAllow(meta: meta), kinds: ['reject_once']),
      _line('{$_cancelled,$sent}'),
    );
  });
}
