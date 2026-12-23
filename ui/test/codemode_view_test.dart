import 'dart:convert';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/conversation/tool_view.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';
import 'surfaces.dart';

void main() {
  testWidgets('codemode_calls_show_what_they_acted_on', (tester) async {
    tester.view.physicalSize = const Size(360, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final manifest = jsonDecode(
      File('../runtime-js/src/builtins/codemode/package.json')
          .readAsStringSync(),
    );
    final path = '/files/repos/${'a-long-folder-name/' * 6}__init__.py';
    await tester.pumpWidget(
      withSurfaceServices(
        gateway: FakeGateway(),
        MaterialApp(
          home: Scaffold(
            body: ToolViewSurface(
              view: UiToolView(
                ext: 'codemode',
                ver: '1.0.0',
                tool: 'codemode',
                displayName: 'Run script',
                icon: 'code',
                summary: '',
                componentsJson: jsonEncode(
                  manifest['pidroid']['toolViews']['codemode']['components'],
                ),
                builtin: true,
              ),
              call: UiToolCall(
                callId: 'toolu_1',
                name: 'codemode',
                detailsJson: jsonEncode({
                  'calls': [
                    {'name': 'web_fetch', 'args': '`$path`', 'status': 'ok'},
                  ],
                }),
                done: true,
                isError: false,
              ),
              status: 'done',
              surfaceKey: null,
              conversationId: '3',
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    // The name stays on one line, and the path shows as it is.
    expect(find.textContaining(path, findRichText: true), findsOneWidget);
    final name = find.text('web_fetch', findRichText: true);
    expect(tester.getSize(name).height, lessThan(30));
    expect(find.text('ok', findRichText: true), findsOneWidget);
    expect(tester.takeException(), isNull);
  });
}
