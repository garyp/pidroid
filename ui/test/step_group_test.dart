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
  summary: '{details.said}{args.question}',
);

const _chartView = UiToolView(
  ext: 'charts',
  ver: '1.0.0',
  builtin: true,
  tool: 'chart',
  icon: 'ui',
  displayName: 'Chart',
  summary: '',
  componentsJson: '[{"id":"root","component":"Text","text":"?"}]',
);

/// The details of an answered question.
const _answered = '{"said":"green · ","_keepVisible":true}';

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
      toolItem('c2', name: 'chart'),
      toolItem('c3', name: 'propose_extension'),
      toolItem('c4'),
    ]);
    final parts = shape(
      conv,
      views: [_chartView],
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

  test('a result marked to keep visible is content, whatever the tool', () {
    final conv = conversation([
      toolItem('c1'),
      toolItem('c2', name: 'anything', detailsJson: _answered),
      toolItem('c3', name: 'ask_user', detailsJson: _answered),
      toolItem('c4', name: 'ask_user', detailsJson: '{"said":"Dismissed · "}'),
      toolItem('c5', detailsJson: '{"_keepVisible":"yes"}'),
    ]);
    expect(shape(conv, views: [_askView]), [
      '[tool:c1]',
      'tool:c2',
      'tool:c3',
      '[tool:c4 tool:c5]',
    ]);
  });

  test(
    'a call waiting for its answer is a step, in view as the current one',
    () {
      final conv = conversation([
        toolItem('c1'),
        toolItem('c2', name: 'ask_user', done: false),
      ]);
      final group = only(
        groups(
          conv,
          views: [_askView],
          state: live(
            slots: [slot('c2', name: 'ask_user', status: 'sleeping')],
          ),
        ),
      );
      expect(rowKey(group.current), 'tool:c2');
    },
  );

  test('a step with a cut notice shows when folded', () {
    final conv = conversation([
      toolItem('c1'),
      toolItem('c2', truncatedBytes: 12),
      toolItem('c3'),
    ]);
    expect(
      [for (final s in only(groups(conv)).visibleFolded) rowKey(s)],
      ['tool:c2'],
    );
    final live_ = only(
      groups(
        conversation([toolItem('c1'), toolItem('c2', done: false)]),
        state: live(slots: [slot('c2', truncatedBytes: 3)]),
      ),
    );
    expect([for (final s in live_.visibleFolded) rowKey(s)], ['tool:c2']);
  });

  group('a group is open while any of its steps was open', () {
    bool open(List<FeedPart> parts, List<FeedPart> before) =>
        only(parts).isOpen({for (final s in only(before).steps) rowKey(s)});

    test('as earlier steps arrive in front', () {
      final before = groups(conversation([toolItem('c3'), toolItem('c4')]));
      final after = groups(
        conversation([
          toolItem('c1'),
          toolItem('c2'),
          toolItem('c3'),
          toolItem('c4'),
        ]),
      );
      expect(open(after, before), isTrue);
    });

    test('as live calls turn into held items', () {
      final before = groups(
        conversation([]),
        state: live(slots: [slot('c1'), slot('c2')]),
      );
      final after = groups(
        conversation([
          toolItem('c1', key: 'tool:a1:c1', done: false),
          toolItem('c2', key: 'tool:a1:c2', done: false),
        ]),
      );
      expect(open(after, before), isTrue);
    });

    test('and not for other steps', () {
      final before = groups(conversation([toolItem('c1'), toolItem('c2')]));
      final after = groups(conversation([toolItem('c3'), toolItem('c4')]));
      expect(open(after, before), isFalse);
    });
  });
}
