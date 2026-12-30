import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/nested_calls.dart';
import 'package:pidroid/conversation/overlay.dart';
import 'package:pidroid/conversation/tool_row.dart';
import 'package:pidroid/conversation/tool_view.dart';
import 'package:pidroid/home/surface_view.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'surfaces.dart';

/// The views a built-in's `package.json` declares (`pidroid.toolViews`), as Rust lists them.
List<UiToolView> declaredViews(String ext) {
  final pkg = jsonDecode(
    File('../runtime-js/src/builtins/$ext/package.json').readAsStringSync(),
  ) as Map<String, Object?>;
  final views = (pkg['pidroid']! as Map)['toolViews']! as Map<String, Object?>;
  return [
    for (final MapEntry(key: tool, value: v as Map) in views.entries)
      UiToolView(
        ext: ext,
        ver: pkg['version']! as String,
        tool: tool,
        displayName: v['displayName'] as String,
        icon: v['icon'] as String,
        summary: v['summary'] as String,
        componentsJson: v['components'] == null
            ? null
            : jsonEncode(v['components']),
        builtin: true,
      ),
  ];
}

/// Every built-in's views, as the build derives them: `pidroid.toolViews` of each `src/builtins/<dir>/package.json`
/// and `src/core/<dir>/package.json` (the core reads the same files, `pidroid_bundle::derive_static`).
List<UiToolView> builtViews() {
  final dirs = <Directory>[];
  for (final path in ['../runtime-js/src/builtins', '../runtime-js/src/core']) {
    final root = Directory(path);
    expect(root.existsSync(), isTrue, reason: 'run from the ui directory');
    dirs.addAll(root.listSync().whereType<Directory>());
  }
  String name(Directory d) => d.uri.pathSegments.lastWhere((s) => s.isNotEmpty);
  dirs.sort((a, b) => name(a).compareTo(name(b)));
  final views = <UiToolView>[];
  for (final dir in dirs) {
    final pkg = File('${dir.path}/package.json');
    if (!pkg.existsSync()) continue;
    final json = jsonDecode(pkg.readAsStringSync()) as Map<String, Object?>;
    final toolViews = (json['pidroid'] as Map?)?['toolViews'] as Map?;
    if (toolViews == null) continue;
    for (final MapEntry(key: tool, value: v as Map) in toolViews.entries) {
      views.add(
        UiToolView(
          ext: json['name'] as String,
          ver: json['version'] as String,
          tool: tool as String,
          displayName: v['displayName'] as String,
          icon: v['icon'] as String,
          summary: v['summary'] as String,
          componentsJson: v['components'] == null
              ? null
              : jsonEncode(v['components']),
          builtin: true,
        ),
      );
    }
  }
  return views;
}

UiItem fetchItem({String? ext, String? ver, String name = 'web_fetch'}) =>
    UiItem(
      key: 'tool:c1',
      kind: UiItemKind.tool,
      text: 'HTTP 200 https://x (text/html)\nbody',
      tool: UiToolCall(
        callId: 'c1',
        name: name,
        argsJson: '{"url":"https://x"}',
        done: true,
        isError: false,
        detailsJson: jsonEncode({
          'statusText': '200',
          'contentType': 'text/html',
          '_pidroid': {'ext': ?ext, 'ver': ?ver},
        }),
        ext: ext,
        ver: ver,
      ),
      redacted: false,
      truncatedBytes: 0,
    );

Future<void> pumpRow(
  WidgetTester tester,
  UiItem item,
  List<UiToolView> views,
) async {
  await tester.pumpWidget(
    withSurfaceServices(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ToolRow(
              row: ChatRow(item: item),
              views: views,
            ),
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

void main() {
  test('summary_pattern', () {
    expect(
      renderSummary('{args.url}', {'url': 'https://x'}, null),
      'https://x',
    );
    expect(renderSummary('{args.url}', {}, null), '');
    expect(renderSummary('{details.n} hits', null, {'n': 3}), '3 hits');
    expect(
      renderSummary('{args.o}', {
        'o': {'a': 1},
      }, null),
      '',
    );
    final long = renderSummary('{args.q}', {'q': 'a' * 300}, null);
    expect(long.length, 120);
    expect(renderSummary('{args.q}', {'q': 'a\n  b'}, null), 'a b');
  });

  test('trailing_details_need_whitespace_before_them', () {
    final glued = summaryParts(
      '{args.dir}/{details.name}',
      {'dir': 'a'},
      {'name': 'b'},
    );
    expect(glued, (head: 'a/b', tail: ''));
    final spaced = summaryParts(
      '{args.dir}  {details.name}',
      {'dir': 'a'},
      {'name': 'b'},
    );
    expect(spaced, (head: 'a', tail: 'b'));
  });

  test('view_lookup', () {
    final views = [...declaredViews('web-fetch'), ...declaredViews('fs-tools')];
    expect(
      viewFor(views, 'read', ext: 'fs-tools', ver: '1.0.0')?.ext,
      'fs-tools',
    );
    // A built-in's stamp on another built-in's tool: that tool's view by name.
    expect(
      viewFor(views, 'read', ext: 'web-fetch', ver: '1.0.0')?.ext,
      'fs-tools',
    );
    // A stamp naming no built-in (forged): no view.
    expect(viewFor(views, 'read', ext: 'evil', ver: '9'), isNull);
    expect(viewFor(views, 'read', ext: 'fs-tools', ver: '2.0.0'), isNull);
    // Unstamped (no result yet): the built-in's view by name.
    expect(viewFor(views, 'read')?.ext, 'fs-tools');
    expect(viewFor(views, 'mystery'), isNull);
    expect(toolViewIcon('rocket'), toolViewIcon('tool'));
    // Phase 6b Task 6 (H6): the calendar tools' generic `event` icon.
    expect(toolViewIcon('event'), Icons.event_outlined);
  });

  testWidgets('view_renders_details', (tester) async {
    await pumpRow(
      tester,
      fetchItem(ext: 'web-fetch', ver: '1.0.0'),
      declaredViews('web-fetch'),
    );
    expect(find.text('Fetch web page'), findsOneWidget);
    expect(find.text('https://x'), findsOneWidget);
    expect(find.byIcon(Icons.public), findsOneWidget);
    expect(find.byType(BrokenSurface), findsNothing);
    final view = find.byType(ToolViewSurface);
    expect(view, findsOneWidget);
    expect(
      find.descendant(of: view, matching: find.text('200')),
      findsOneWidget,
    );
    expect(
      find.descendant(of: view, matching: find.text('text/html')),
      findsOneWidget,
    );
    // One frame (the row's), so one height cap.
    expect(
      find.ancestor(of: view, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    // The output stays collapsed; expanded, it shows with the facts line and no label.
    expect(find.textContaining('body'), findsNothing);
    await tester.tap(find.byTooltip('Show output'));
    await tester.pumpAndSettle();
    expect(find.text('Details'), findsNothing);
    expect(find.textContaining('body'), findsOneWidget);
    expect(
      find.text('status text 200 · content type text/html'),
      findsOneWidget,
    );
    expect(find.textContaining('_pidroid'), findsNothing);
  });

  // Every built view with components renders (the Dart renderer is stricter than the
  // build's `validatePayload` on v1.0 bindings, upstream-a2ui.md P3 "Tool views").
  testWidgets('all_built_views_render', (tester) async {
    final views = builtViews().where((v) => v.componentsJson != null);
    expect(views, isNotEmpty);
    for (final view in views) {
      await tester.pumpWidget(
        withSurfaceServices(
          MaterialApp(
            home: Scaffold(
              body: ToolViewSurface(
                view: view,
                call: UiToolCall(
                  callId: 'c',
                  name: view.tool,
                  argsJson: '{}',
                  done: true,
                  isError: false,
                  detailsJson: '{}',
                ),
                status: 'done',
                surfaceKey: 'tool:1:c',
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        find.byType(BrokenSurface),
        findsNothing,
        reason: '${view.ext}@${view.ver} ${view.tool}',
      );
    }
  });

  // Codemode's view names the row `Run script`, with the call count and the `code` icon;
  // the script's calls (`details.calls`) show as nested rows.
  testWidgets('codemode_view_lists_calls', (tester) async {
    expect(toolViewIcon('code'), Icons.code);
    final item = UiItem(
      key: 'tool:m1',
      kind: UiItemKind.tool,
      text: 'done',
      tool: UiToolCall(
        callId: 'm1',
        name: 'codemode',
        argsJson: '{"code":"await tools.read({path: \\"/files/a\\"})"}',
        done: true,
        isError: false,
        detailsJson: jsonEncode({
          'calls': [
            {'id': 1, 'name': 'read', 'args': '{}', 'status': 'ok'},
            {'id': 2, 'name': 'web_fetch', 'args': '{}', 'status': 'error'},
          ],
          'callSummary': '2 tool calls',
          '_pidroid': {'ext': 'codemode', 'ver': '1.0.0'},
        }),
        ext: 'codemode',
        ver: '1.0.0',
      ),
      redacted: false,
      truncatedBytes: 0,
    );
    await pumpRow(tester, item, builtViews());
    expect(find.text('Run script'), findsOneWidget);
    expect(find.text('2 tool calls'), findsOneWidget);
    expect(find.byIcon(Icons.code), findsOneWidget);
    expect(find.byType(BrokenSurface), findsNothing);
    expect(find.byType(ToolViewSurface), findsNothing);
    // Collapsed, only the failed call shows.
    expect(find.byType(NestedCallRow), findsOneWidget);
    expect(find.text('Fetch web page'), findsOneWidget);
    expect(find.text('Failed'), findsOneWidget);
    // Expanded: the tool name and the arguments sit directly under the header, above the
    // calls; the facts line does not repeat the header's call count.
    await tester.tap(find.byTooltip('Show output'));
    await tester.pumpAndSettle();
    final args = find.text('code: await tools.read({path: "/files/a"})');
    expect(find.text('codemode'), findsOneWidget);
    expect(args, findsOneWidget);
    expect(find.byType(NestedCallRow), findsNWidgets(2));
    expect(find.text('Read file'), findsOneWidget);
    final top = tester.getTopLeft(find.byType(NestedCallRow).first).dy;
    expect(tester.getBottomLeft(find.text('codemode')).dy, lessThan(top));
    expect(tester.getBottomLeft(args).dy, lessThanOrEqualTo(top));
    expect(
      tester.getTopLeft(find.text('Run script')).dy,
      lessThan(tester.getTopLeft(find.text('codemode')).dy),
    );
    expect(find.text('2 tool calls'), findsOneWidget);
    expect(find.textContaining('call summary'), findsNothing);
  });

  // A running script's row is an unstamped slot whose details the feed built from its
  // nested calls; the built-in view stands in for it by tool name.
  testWidgets('live_codemode_slot_uses_view', (tester) async {
    await tester.pumpWidget(
      withSurfaceServices(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: ToolRow(
                row: ChatRow(
                  slot: UiSlot(
                    callId: 'm1',
                    taskId: '10',
                    nestedTaskIds: const ['11'],
                    name: 'codemode',
                    status: 'running',
                    detailsJson: jsonEncode({
                      'calls': [
                        {'name': 'read', 'args': '{}', 'status': 'ok'},
                        {
                          'name': 'web_fetch',
                          'args': '{}',
                          'status': 'sleeping',
                        },
                      ],
                      'callSummary': '2 tool calls',
                    }),
                    truncatedBytes: 0,
                  ),
                ),
                views: builtViews(),
              ),
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    expect(find.text('Run script'), findsOneWidget);
    expect(find.text('2 tool calls'), findsOneWidget);
    expect(find.byType(NestedCallRow), findsNWidgets(2));
    final row = find.byType(NestedCallRow).last;
    for (final text in ['Fetch web page', 'Sleeping']) {
      expect(
        find.descendant(of: row, matching: find.text(text)),
        findsOneWidget,
        reason: text,
      );
    }
  });

  testWidgets('request_grant_row_uses_view', (tester) async {
    const item = UiItem(
      key: 'tool:g1',
      kind: UiItemKind.tool,
      text: 'The user answered. Retry the original call.',
      tool: UiToolCall(
        callId: 'g1',
        name: 'request_grant',
        argsJson:
            '{"capability":{"verb":"read","url":"https://a.example/x"},'
            '"reason":"read the docs"}',
        done: true,
        isError: false,
        detailsJson:
            '{"capability":"read /net/https/example.a/x",'
            '"asked":"Asked for read /net/https/example.a/x",'
            '"_pidroid":{"ext":"request-grant","ver":"1.0.0"}}',
        ext: 'request-grant',
        ver: '1.0.0',
      ),
      redacted: false,
      truncatedBytes: 0,
    );
    await pumpRow(tester, item, builtViews());
    expect(find.text('Permission request'), findsOneWidget);
    expect(find.text('read the docs'), findsOneWidget);
    expect(find.byIcon(Icons.vpn_key_outlined), findsOneWidget);
    final cap = find.text('Asked for read /net/https/example.a/x');
    expect(cap, findsOneWidget);
    // Agent-chosen text, shown as plain text inside the row's agent-content frame.
    expect(
      find.ancestor(of: cap, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    expect(
      find.ancestor(
        of: find.text('read the docs'),
        matching: find.byType(AgentContentFrame),
      ),
      findsOneWidget,
    );
    expect(find.textContaining('{"kind"'), findsNothing);
  });

  testWidgets('own_extension_view_wins', (tester) async {
    final own = UiToolView(
      ext: 'mine',
      ver: '1.0.0',
      tool: 'web_fetch',
      displayName: 'My fetch',
      icon: 'rocket',
      summary: 'to {args.url}',
      builtin: false,
    );
    await pumpRow(tester, fetchItem(ext: 'mine', ver: '1.0.0'), [
      ...declaredViews('web-fetch'),
      own,
    ]);
    expect(find.text('My fetch'), findsOneWidget);
    expect(find.text('Fetch web page'), findsNothing);
    expect(find.text('to https://x'), findsOneWidget);
    // An unknown icon is the `tool` icon.
    expect(find.byIcon(toolViewIcon('tool')), findsOneWidget);
  });

  testWidgets('installed_version_view_used', (tester) async {
    UiToolView greet(String ver) => UiToolView(
      ext: 'greeter',
      ver: ver,
      tool: 'greet',
      displayName: 'Greet $ver',
      icon: 'tool',
      summary: '$ver {args.url}',
      builtin: false,
    );
    final views = [
      ...declaredViews('web-fetch'),
      greet('1.0.0'),
      greet('1.0.1'),
    ];
    for (final ver in ['1.0.1', '1.0.0']) {
      await pumpRow(
        tester,
        fetchItem(ext: 'greeter', ver: ver, name: 'greet'),
        views,
      );
      expect(find.text('Greet $ver'), findsOneWidget);
      expect(find.text('$ver https://x'), findsOneWidget);
    }
    // An installed version's view never stands in for another row: not an unstamped one,
    // not one stamped with a version that has views but none for this tool.
    expect(viewFor(views, 'greet'), isNull);
    expect(
      viewFor(views, 'web_fetch', ext: 'greeter', ver: '1.0.0')?.ext,
      'web-fetch',
    );
    expect(viewFor(views, 'greet', ext: 'greeter', ver: '2.0.0'), isNull);
  });

  testWidgets('inactive_version_view_sends_no_actions', (tester) async {
    final view = UiToolView(
      ext: 'greeter',
      ver: '1.0.0',
      tool: 'greet',
      displayName: 'Greet',
      icon: 'tool',
      summary: '',
      componentsJson: jsonEncode([
        {'id': 'root', 'component': 'Text', 'text': 'hi'},
      ]),
      builtin: false,
    );
    Future<String?> keyWith(Set<String> active) async {
      await tester.pumpWidget(
        withSurfaceServices(
          MaterialApp(
            home: Scaffold(
              body: SingleChildScrollView(
                child: ToolRow(
                  row: ChatRow(
                    item: fetchItem(
                      ext: 'greeter',
                      ver: '1.0.0',
                      name: 'greet',
                    ),
                  ),
                  views: [view],
                  active: active,
                ),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      return tester
          .widget<ToolViewSurface>(find.byType(ToolViewSurface))
          .surfaceKey;
    }

    expect(await keyWith({'greeter@1.0.0'}), 'tool:c1');
    expect(await keyWith({'greeter@1.0.1'}), isNull);
    expect(await keyWith({}), isNull);
  });

  testWidgets('no_view_falls_back', (tester) async {
    // A forged stamp: the fallback row.
    await pumpRow(
      tester,
      fetchItem(ext: 'evil', ver: '1.0.0'),
      declaredViews('web-fetch'),
    );
    expect(find.text('web_fetch'), findsOneWidget);
    expect(find.text('url: https://x'), findsOneWidget);
    expect(find.byType(ToolViewSurface), findsNothing);
    // A tool no built-in has a view for.
    await pumpRow(tester, fetchItem(name: 'other'), declaredViews('web-fetch'));
    expect(find.text('other'), findsOneWidget);
    expect(find.byType(ToolViewSurface), findsNothing);
  });
}
