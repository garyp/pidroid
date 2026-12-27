import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/conversation/overlay.dart';
import 'package:pidroid/conversation/step_group.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';

/// A `render_ui` result's details.
const _render =
    '{"messages":[{"version":"1.0","createSurface":{"surfaceId":"s",'
    '"catalogId":"c","components":[]}}],"surfaceIds":["s"],"updatedIds":[]}';

const _askView = UiToolView(
  ext: 'ask-user',
  ver: '1.0.0',
  builtin: true,
  tool: 'ask_user',
  icon: 'ui',
  displayName: 'Question',
  summary: '{args.question}',
  componentsJson: '[{"id":"root","component":"Text","text":"?"}]',
);

/// The entries of [conv] as short strings: a row's key, `[step, step]` for a group, `drawn:`
/// for a script's surfaces.
List<String> shape(
  UiConversation conv, {
  UiLive? state,
  List<UiToolView> views = const [],
  List<UiApproval> approvals = const [],
  List<UiExtensionProposal> proposals = const [],
}) => [
  for (final e in groups(
    conv,
    state: state,
    views: views,
    approvals: approvals,
    proposals: proposals,
  ))
    switch (e) {
      StepGroup() => '[${e.steps.map(rowKey).join(' ')}]',
      RowEntry() => rowKey(e.row),
      DrawnEntry() => 'drawn:${rowKey(e.row)}',
    },
];

List<FeedPart> groups(
  UiConversation conv, {
  UiLive? state,
  List<UiToolView> views = const [],
  List<UiApproval> approvals = const [],
  List<UiExtensionProposal> proposals = const [],
}) {
  final l = state ?? live();
  return groupSteps(
    overlay(conv, l, approvals, proposals),
    views: views,
    busy: l.busy,
  );
}

StepGroup only(List<FeedPart> parts) => parts.whereType<StepGroup>().single;

/// A tool item that finished [atMs].
UiItem timedTool(String id, int? atMs, {bool isError = false}) => UiItem(
  key: 'tool:$id',
  kind: UiItemKind.tool,
  text: '',
  atMs: atMs,
  tool: UiToolCall(callId: id, name: 'write', done: true, isError: isError),
  redacted: false,
  truncatedBytes: 0,
);

void main() {
  test('consecutive thinking and tools make one group between texts', () {
    final conv = conversation([
      userItem('u1', 'go'),
      thinkingItem('a1', 'hm'),
      toolItem('c1'),
      toolItem('c2'),
      assistantItem('a2', 'half way'),
      toolItem('c3'),
      assistantItem('a3', 'done'),
    ]);
    expect(shape(conv), [
      'u1',
      '[thinking:a1 tool:c1 tool:c2]',
      'a2',
      '[tool:c3]',
      'a3',
    ]);
  });

  test('content is never folded', () {
    final conv = conversation([
      toolItem('c1', name: 'render_ui', detailsJson: _render),
      toolItem('c2', name: 'ask_user', argsJson: '{"question":"q"}'),
      toolItem('c3', name: 'propose_extension'),
      toolItem('c4'),
    ]);
    final parts = shape(
      conv,
      views: [_askView],
      proposals: [updateProposal(conversationId: '1', callId: 'c3')],
    );
    expect(parts, ['tool:c1', 'tool:c2', 'tool:c3', '[tool:c4]']);
  });

  test('a script that drew surfaces is a step, and they follow its group', () {
    final conv = conversation([
      toolItem('c1'),
      toolItem('c2', name: 'codemode', detailsJson: '{"renders":[$_render]}'),
      toolItem('c3'),
    ]);
    expect(shape(conv), ['[tool:c1 tool:c2]', 'drawn:tool:c2', '[tool:c3]']);
  });

  test('streamed thinking is a step, and streamed text ends the group', () {
    final conv = conversation([userItem('u1', 'go'), toolItem('c1')]);
    expect(
      shape(
        conv,
        state: live(streaming: '', streamingThinking: 'hm'),
      ),
      ['u1', '[tool:c1 streaming-thinking]'],
    );
    expect(
      shape(
        conv,
        state: live(streaming: 'So', streamingThinking: 'hm'),
      ),
      ['u1', '[tool:c1 streaming-thinking]', 'streaming'],
    );
    // No text yet (a tool call's arguments are arriving): the group goes on.
    expect(shape(conv, state: live(streaming: '')), ['u1', '[tool:c1]']);
    // With no steps before it, the empty answer shows.
    expect(
      shape(conversation([userItem('u1', 'go')]), state: live(streaming: '')),
      ['u1', 'streaming'],
    );
  });

  test("a group's key is the row before it, stable while it grows", () {
    String key(List<UiItem> items) => only(groups(conversation(items))).key;
    expect(key([toolItem('c1')]), 'start');
    expect(key([userItem('u1', 'go'), toolItem('c1')]), 'u1');
    expect(key([userItem('u1', 'go'), toolItem('c1'), toolItem('c2')]), 'u1');
  });

  test('only the last group of a busy run is in progress', () {
    final conv = conversation([
      toolItem('c1'),
      assistantItem('a1', 'now'),
      toolItem('c2', done: false),
    ]);
    final busy = groups(
      conv,
      state: live(slots: [slot('c2')]),
    ).whereType<StepGroup>().toList();
    expect([for (final g in busy) g.inProgress], [false, true]);
    final idle = groups(conv).whereType<StepGroup>().toList();
    expect([for (final g in idle) g.inProgress], [false, false]);
  });

  test('the current step is the last unfinished one, else the last', () {
    final conv = conversation([
      toolItem('c1', done: false),
      toolItem('c2'),
      toolItem('c3', done: false),
      toolItem('c4'),
    ]);
    expect(rowKey(only(groups(conv)).current), 'tool:c3');
    expect(
      rowKey(
        only(groups(conversation([toolItem('c1'), toolItem('c2')]))).current,
      ),
      'tool:c2',
    );
  });

  test('failures are failed calls and scripts with a failed call', () {
    final conv = conversation([
      toolItem('c1', isError: true),
      toolItem(
        'c2',
        name: 'codemode',
        detailsJson:
            '{"calls":[{"name":"read","status":"ok"},'
            '{"name":"read","status":"error"}]}',
      ),
      toolItem('c3'),
    ]);
    final group = only(groups(conv));
    expect(group.failed, 2);
    expect(
      [for (final s in group.visibleFolded) rowKey(s)],
      ['tool:c1', 'tool:c2'],
    );
  });

  test('a step with an approval card shows when folded', () {
    final conv = conversation([toolItem('c1'), toolItem('c2', done: false)]);
    final group = only(
      groups(
        conv,
        state: live(slots: [slot('c2', taskId: 'task_1')]),
        approvals: [fsApproval()],
      ),
    );
    expect(rowKey(group.waiting!), 'tool:c2');
    expect([for (final s in group.visibleFolded) rowKey(s)], ['tool:c2']);
  });

  test('a run lasts from the prompt or reply before it to its last step', () {
    int? duration(List<UiItem> items) =>
        only(groups(conversation(items))).durationMs;
    expect(
      duration([
        userItem('u1', 'go', atMs: 1000),
        timedTool('c1', 9400),
        timedTool('c2', 5000),
      ]),
      8400,
    );
    // Under a second, or a time missing: not said.
    expect(
      duration([userItem('u1', 'go', atMs: 1000), timedTool('c1', 1999)]),
      null,
    );
    expect(duration([userItem('u1', 'go'), timedTool('c1', 9000)]), null);
    expect(
      duration([userItem('u1', 'go', atMs: 1000), timedTool('c1', null)]),
      null,
    );
    expect(duration([timedTool('c1', 9000)]), null);
  });

  test('steps after surfaces count from the steps before them', () {
    final conv = conversation([
      userItem('u1', 'go', atMs: 1000),
      timedTool('c1', 3000),
      toolItem('c2', name: 'ask_user'),
      timedTool('c3', 10000),
    ]);
    final runs = groups(
      conv,
      views: [_askView],
    ).whereType<StepGroup>().toList();
    expect([for (final g in runs) g.durationMs], [2000, 7000]);
  });

  test('formatDuration', () {
    expect(formatDuration(1000), '1 s');
    expect(formatDuration(8400), '8 s');
    expect(formatDuration(59600), '1 min');
    expect(formatDuration(65000), '1 min 5 s');
    expect(formatDuration(3600000), '1 h');
    expect(formatDuration(3720000), '1 h 2 min');
  });
}
