// Child agents (subagents) built from the updates an agent marks with the child key. The updates are the wire shape
// `coqui-acp-harness` writes for a child report (a `tool_call_update` of the parent's call carrying only the marker) and
// for a child's own update (the same update with the marker added).
import 'dart:convert';
import 'dart:io';

import 'package:coqui_acp/coqui_acp.dart';
import 'package:coqui_acp_chat/coqui_acp_chat.dart';
import 'package:test/test.dart';

import 'support/fakes.dart';

ChatSession fresh({ChatLimits limits = const ChatLimits()}) =>
    ChatSession(id: 'local-1', sessionId: 's1', limits: limits);

Map<String, Object?> parentCall(String id, String title) => {
  'sessionUpdate': 'tool_call_update',
  'toolCallId': id,
  'name': 'Agent',
  'title': title,
  'kind': 'think',
  'status': 'in_progress',
};

Map<String, Object?> report(String id, Map<String, Object?> fields) => {
  'sessionUpdate': 'tool_call_update',
  'toolCallId': id,
  '_meta': {
    childMetaKey: {'id': id, 'parentToolCallId': id, ...fields},
  },
};

Map<String, Object?> inside(String id, Map<String, Object?> update) => {
  ...update,
  '_meta': {
    childMetaKey: {'id': id, 'parentToolCallId': id},
  },
};

List<Map<String, Object?>> twoConcurrent() => [
  parentCall('call-a', 'Alpha count'),
  report('call-a', {
    'title': 'Alpha count',
    'task': 'say alpha',
    'state': 'starting',
  }),
  parentCall('call-b', 'Beta count'),
  report('call-b', {
    'title': 'Beta count',
    'task': 'say beta',
    'state': 'starting',
  }),
  report('call-a', {'state': 'working'}),
  report('call-b', {'state': 'working'}),
  report('call-b', {
    'state': 'completed',
    'result': 'beta',
    'usage': {'totalTokens': 18260, 'toolUses': 0, 'durationMs': 1066},
  }),
];

void main() {
  test(
    'a question a child asks names it, keeps its call out of the parent\'s lines, and is answered to it',
    () async {
      AcpPermissionRequest asking(String call, String child) =>
          AcpPermissionRequest(
            sessionId: 's1',
            toolCallId: call,
            title: 'Run mkdir made',
            toolCall: {'toolCallId': call, 'title': 'mkdir made'},
            options: const [allowOnce, rejectOnce],
            meta: {
              childMetaKey: {'id': child},
            },
          );
      final session = fresh();
      twoConcurrent().forEach((update) => feed(session, update));
      bool shows(String call) => session.messages.any((m) => m.tool?.id == call);

      final answered = session.askPermission(asking('t8', 'call-b'));
      await pumpEventQueue();
      expect(session.pendingPermissions.single.child?.title, 'Beta count');
      expect(shows('t8'), isFalse);
      expect(session.choosePermission(allowOnce), isTrue);
      expect(await answered, isA<AcpSelect>());

      // One no report named is the agent's own question.
      final unknown = session.askPermission(asking('t9', 'call-z'));
      await pumpEventQueue();
      expect(session.pendingPermissions.single.child, isNull);
      expect(shows('t9'), isTrue);
      expect(session.choosePermission(rejectOnce), isTrue);
      await unknown;
    },
  );

  test(
    'two concurrent children are two named children, each with its own state',
    () {
      final session = fresh();
      twoConcurrent().forEach((update) => feed(session, update));
      expect(session.children.map((c) => (c.id, c.title, c.state)), [
        ('call-a', 'Alpha count', ChildState.working),
        ('call-b', 'Beta count', ChildState.completed),
      ]);
      final beta = session.child('call-b')!;
      expect(beta.result, 'beta');
      expect(beta.task, 'say beta');
      expect(beta.usage!.totalTokens, 18260);
      expect(beta.parentToolCallId, 'call-b');
      // The reports are not the parent's tool lines: each call shows once.
      expect(session.messages.where((m) => m.tool != null), hasLength(2));
    },
  );

  test(
    'a call and a result only shows its task and result, and says no progress was reported',
    () {
      final session = fresh();
      feed(session, parentCall('call-a', 'Alpha count'));
      feed(
        session,
        report('call-a', {'task': 'say alpha', 'state': 'starting'}),
      );
      feed(
        session,
        report('call-a', {'state': 'completed', 'result': 'alpha'}),
      );
      final child = session.child('call-a')!;
      expect(child.reportsProgress, isFalse);
      expect(
        (child.task, child.result, child.state),
        ('say alpha', 'alpha', ChildState.completed),
      );
    },
  );

  test(
    'a child that reports its progress keeps its own updates apart from the conversation',
    () {
      final session = fresh();
      feed(session, parentCall('call-a', 'Alpha count'));
      feed(session, report('call-a', {'state': 'working'}));
      feed(
        session,
        inside('call-a', text('agent_message_chunk', 'looking', id: 'm1')),
      );
      feed(
        session,
        inside('call-a', {
          'sessionUpdate': 'tool_call_update',
          'toolCallId': 'inner',
          'name': 'Glob',
        }),
      );
      final child = session.child('call-a')!;
      expect(child.reportsProgress, isTrue);
      expect(child.updates, hasLength(2));
      expect(session.messages.map((m) => m.role), [MessageRole.tool]);
      expect(session.messages.single.tool!.id, 'call-a');
    },
  );

  test(
    'replaying the same updates rebuilds the same children without a second copy',
    () {
      final updates = twoConcurrent();
      final live = fresh();
      for (final update in updates) {
        feed(live, update);
      }
      final replayed = fresh();
      for (final update in updates) {
        feed(replayed, update);
      }
      for (final update in updates) {
        feed(replayed, update);
      }
      expect(
        replayed.children.map((c) => (c.id, c.state, c.result)).toList(),
        live.children.map((c) => (c.id, c.state, c.result)).toList(),
      );
    },
  );

  test('the children and their updates are bounded', () {
    final session = fresh(
      limits: const ChatLimits(children: 2, childUpdates: 1),
    );
    for (final id in ['a', 'b', 'c']) {
      feed(session, report(id, {'state': 'completed'}));
    }
    expect(session.children.map((c) => c.id), ['b', 'c']);
    feed(session, inside('c', text('agent_message_chunk', 'one', id: 'm1')));
    feed(session, inside('c', text('agent_message_chunk', 'two', id: 'm2')));
    expect(session.child('c')!.updates, hasLength(1));
  });

  test(
    'an update with no marker, or a marker with no id, is the parent\'s',
    () {
      final session = fresh();
      feed(session, {
        ...parentCall('call-a', 'x'),
        '_meta': {
          childMetaKey: {'title': 'no id'},
        },
      });
      expect(session.children, isEmpty);
      expect(session.messages.where((m) => m.tool != null), hasLength(1));
    },
  );

  // The updates a client receives for Claude Code's recorded subagent turns; coqui-acp-claude's tests regenerate the file from the
  // recordings and fail when it differs.
  group('the recorded Claude Code subagents', () {
    final recorded =
        jsonDecode(
              File(
                'test/fixtures/claude_subagent_updates.json',
              ).readAsStringSync(),
            )
            as Map<String, dynamic>;
    ChatSession replay(String name) {
      final session = fresh();
      for (final update in recorded[name] as List) {
        feed(session, (update as Map).cast<String, Object?>());
      }
      return session;
    }

    test(
      'two concurrent children are two named children that both completed',
      () {
        final session = replay('subagents');
        expect(session.children.map((c) => (c.title, c.state)), [
          ('Alpha count', ChildState.completed),
          ('Beta count', ChildState.completed),
        ]);
        expect(
          session.children.every(
            (c) => c.result != null && c.usage?.totalTokens != null,
          ),
          isTrue,
        );
        expect(session.children.map((c) => c.reportsProgress), [false, false]);
      },
    );

    test(
      'a child that used a tool keeps that call to itself and the parent shows only its own',
      () {
        final session = replay('subagent_tool');
        final child = session.children.single;
        expect(child.state, ChildState.completed);
        expect(child.reportsProgress, isTrue);
        expect(child.usage!.toolUses, 1);
        expect(
          session.messages.where((m) => m.tool != null).map((m) => m.tool!.id),
          [child.parentToolCallId],
        );
      },
    );
  });
}
