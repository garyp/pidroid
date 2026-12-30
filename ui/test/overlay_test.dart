import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/conversation/overlay.dart';

import 'chat_fixtures.dart';

void main() {
  test('slot_updates_running_tool', () {
    final rows = overlay(
      conversation([
        userItem('u1', 'write it'),
        toolItem('c1', done: false, argsJson: '{"path":"/files/a"}'),
      ]),
      live(
        slots: [slot('c1', status: 'running', output: 'half')],
      ),
      asksOf(),
    );
    expect(rows, hasLength(2));
    expect(rows[1].item?.key, 'tool:c1');
    expect(rows[1].slot?.status, 'running');
    expect(rows[1].slot?.output, 'half');
  });

  test('reused_call_id_slot_goes_to_newest_item', () {
    // openai-completions writes "" for a missing id: the old done row keeps its result.
    final rows = overlay(
      conversation([
        toolItem('', key: 'tool:1:', text: 'old'),
        toolItem('', key: 'tool:3:', done: false),
      ]),
      live(
        slots: [slot('', status: 'running', output: 'half')],
      ),
      asksOf(),
    );
    expect(rows, hasLength(2));
    expect(rows[0].slot, isNull);
    expect(rows[1].item?.key, 'tool:3:');
    expect(rows[1].slot?.output, 'half');
  });

  test('slot_without_item_is_a_row', () {
    final rows = overlay(
      conversation([userItem('u1', 'go')]),
      live(
        slots: [slot('c9', name: 'fetch', status: 'pending')],
      ),
      asksOf(),
    );
    expect(rows, hasLength(2));
    expect(rows[1].item, isNull);
    expect(rows[1].slot?.name, 'fetch');
  });

  test('approval_attaches_by_task_id', () {
    final approval = fsApproval(taskId: 't1');
    final other = fsApproval(id: 'apr_2', taskId: 't_elsewhere');
    final rows = overlay(
      conversation([toolItem('c1', done: false)]),
      live(
        slots: [
          slot('c1', taskId: 't1', status: 'waiting'),
          slot('c2', taskId: 't2', status: 'sleeping'),
        ],
      ),
      asksOf(approvals: [approval, other]),
    );
    expect(rows, hasLength(2));
    expect([for (final a in rows[0].approvals) a.id], [approval.id]);
    expect(rows[1].approvals, isEmpty);
    // A sleeping (parked) call matches by task id too.
    final parked = overlay(
      conversation([toolItem('c1', done: false)]),
      live(
        slots: [slot('c1', taskId: 't1', status: 'sleeping')],
      ),
      asksOf(approvals: [approval]),
    );
    expect([for (final a in parked.single.approvals) a.id], [approval.id]);
  });

  // Plan 2c Task 8: a script's nested calls ask on cards under the codemode row, in task order.
  test('nested_approvals_attach_to_codemode_row', () {
    final own = fsApproval(id: 'apr_own', taskId: '10');
    final first = fsApproval(id: 'apr_11', taskId: '11');
    final second = fsApproval(id: 'apr_13a', taskId: '13');
    final third = fsApproval(id: 'apr_13b', taskId: '13');
    final other = fsApproval(id: 'apr_20', taskId: '20');
    final stray = fsApproval(id: 'apr_99', taskId: '99');
    final rows = overlay(
      conversation([toolItem('m1', done: false)]),
      live(
        slots: [
          slot(
            'm1',
            taskId: '10',
            name: 'codemode',
            nestedTaskIds: ['11', '13'],
          ),
          slot('c2', taskId: '20', name: 'read'),
        ],
      ),
      // Task order across tasks; one task's cards keep the order they come in.
      asksOf(approvals: [other, stray, second, third, first, own]),
    );
    expect(rows, hasLength(2));
    expect(
      [for (final a in rows[0].approvals) a.id],
      ['apr_own', 'apr_11', 'apr_13a', 'apr_13b'],
    );
    expect([for (final a in rows[1].approvals) a.id], ['apr_20']);
  });

  // A card filed by a host call of a running tool (a redirect hop, a write) carries the
  // call's task id: it attaches to that row while the slot runs.
  test('blocked_call_card_attaches_to_its_row', () {
    final card = fsApproval(id: 'apr_hop', taskId: '30');
    final rows = overlay(
      conversation([userItem('u1', 'fetch it')]),
      live(
        slots: [slot('f1', taskId: '30', name: 'web_fetch')],
      ),
      asksOf(approvals: [card]),
    );
    expect(rows, hasLength(2));
    expect(rows[1].slot?.status, 'running');
    expect([for (final a in rows[1].approvals) a.id], ['apr_hop']);
  });

  test('streaming_is_trailing_row', () {
    final rows = overlay(
      conversation([userItem('u1', 'hi')]),
      live(slots: [slot('c1')], streaming: 'Hel'),
      asksOf(),
    );
    expect(rows, hasLength(3));
    expect(rows.last.streaming, 'Hel');
    expect(rows.last.item, isNull);
    expect(rows.last.slot, isNull);
  });

  test('done_item_ignores_stale_slot', () {
    final rows = overlay(
      conversation([toolItem('c1', text: 'final')]),
      live(
        slots: [slot('c1', taskId: 't1', status: 'running', output: 'old')],
      ),
      asksOf(approvals: [fsApproval(taskId: 't1')]),
    );
    expect(rows, hasLength(1));
    expect(rows.single.item?.text, 'final');
    expect(rows.single.slot, isNull);
    expect(rows.single.approvals, isEmpty);
  });

  test('args_summary_one_line', () {
    expect(argsSummary(null), '');
    expect(
      argsSummary('{"path":"/files/notes.md","n":2,"o":{"a":1}}'),
      'path: /files/notes.md, n: 2, o: {"a":1}',
    );
    expect(argsSummary('{"text":"a\\nb"}'), 'text: a b');
    final long = argsSummary('{"content":"${'x' * 500}"}');
    expect(long.length, lessThanOrEqualTo(120));
    expect(long, endsWith('…'));
    expect(argsSummary('[1, 2]'), '[1, 2]');
  });

  test('args_lines_one_per_argument', () {
    expect(
      argsLines('{"path": "/resources/skills/a2ui/SKILL.md", "offset": 1}'),
      ['path: /resources/skills/a2ui/SKILL.md', 'offset: 1'],
    );
    // A nested value is JSON indented by 2; a string keeps its line breaks.
    expect(argsLines('{"o":{"a":1,"b":[2]},"text":"a\\nb"}'), [
      'o: {\n  "a": 1,\n  "b": [\n    2\n  ]\n}',
      'text: a\nb',
    ]);
    // Not an object: one `args` line.
    expect(argsLines('[1,2]'), ['args: [\n  1,\n  2\n]']);
    expect(argsLines('"x"'), ['args: x']);
    expect(argsLines('not json'), ['args: not json']);
    expect(argsLines('{}'), isEmpty);
    expect(argsLines(null), isEmpty);
  });

  test('details_facts_line', () {
    expect(
      detailsFacts(
        '{"status":200,"statusText":"200","url":"https://x.test/a",'
        '"contentType":"text/html","bytes":5120,"truncated":false}',
      ),
      'status 200 · url https://x.test/a · content type text/html · bytes 5120',
    );
    expect(
      detailsFacts('{"truncation":{"truncated":true,"totalLines":900}}'),
      'truncated · total lines 900',
    );
    expect(detailsFacts('{"_x":1}'), isNull);
    // Equal values under different keys are different facts (review Minor 2: fs-search).
    expect(
      detailsFacts('{"matches":3,"files":3,"truncated":false}'),
      'matches 3 · files 3',
    );
    // A `…Text` key that repeats its sibling's value is the same fact, whatever comes first.
    expect(detailsFacts('{"statusText":"200","status":200}'), 'status 200');
    expect(
      detailsFacts('{"status":404,"statusText":"Not Found"}'),
      'status 404 · status text Not Found',
    );
    // Keys the header's summary already shows are skipped (review Minor 3: codemode).
    expect(
      detailsFacts(
        '{"calls":[],"callSummary":"2 tool calls"}',
        skip: {'callSummary'},
      ),
      isNull,
    );
    expect(detailsFacts(null), isNull);
    expect(detailsFacts('not json'), isNull);
    expect(detailsFacts('[1,2]'), isNull);
    // Lists and deeper objects are not facts; `_` keys are skipped at both levels.
    expect(
      detailsFacts('{"calls":[1],"a":{"b":{"c":1},"_d":2,"e":"f"}}'),
      'e f',
    );
    // Each value is cut to 80 characters, on one line.
    final long = detailsFacts('{"url":"${'x' * 100}\\ny"}')!;
    expect(long, 'url ${'x' * 79}…');
  });
}
