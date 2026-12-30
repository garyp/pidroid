import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/settings/extensions_page.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';

const _loadError = 'it failed to load: **boom** [x](http://e)';

/// greeter with 1.0.0 and 1.0.1 installed, 1.0.1 active; 1.0.2 failed to load.
UiExtension greeter({
  String? active = '1.0.1',
  List<String> wraps = const [],
}) => UiExtension(
  name: 'greeter',
  active: active,
  wraps: wraps,
  needsUpdate: false,
  versions: const [
    UiExtensionVersion(
      bundled: false,
      version: '1.0.0',
      digest12: 'aaaaaaaaaaaa',
      installedMs: 1764200000000,
    ),
    UiExtensionVersion(
      bundled: false,
      version: '1.0.1',
      digest12: 'bbbbbbbbbbbb',
      installedMs: 1764200001000,
    ),
    UiExtensionVersion(
      bundled: false,
      version: '1.0.2',
      digest12: 'cccccccccccc',
      installedMs: 1764200002000,
      loadError: _loadError,
    ),
  ],
);

Future<FakeGateway> pumpPage(
  WidgetTester tester,
  List<UiExtension> extensions,
) async {
  tester.view.physicalSize = const Size(600, 1600);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final gateway = FakeGateway()..nextExtensions = extensions;
  await tester.pumpWidget(MaterialApp(home: ExtensionsPage(gateway: gateway)));
  await tester.pumpAndSettle();
  return gateway;
}

Future<void> expand(WidgetTester tester, String name) async {
  await tester.tap(find.text(name));
  await tester.pumpAndSettle();
}

/// The button [label] in version [version]'s block.
Finder button(String version, String label) => find.descendant(
  of: find.byKey(ValueKey('ext:greeter@$version')),
  matching: find.widgetWithText(TextButton, label),
);

void main() {
  testWidgets('rows_show_active_or_off', (tester) async {
    final gateway = await pumpPage(tester, [
      greeter(),
      UiExtension(
        name: 'notifier',
        versions: greeter().versions.take(1).toList(),
        wraps: const [],
        needsUpdate: false,
      ),
      UiExtension(
        name: 'planner',
        versions: greeter().versions.take(1).toList(),
        wraps: const [],
        needsUpdate: true,
      ),
    ]);
    expect(find.text('greeter'), findsOneWidget);
    expect(find.text('1.0.1'), findsOneWidget);
    expect(find.text('notifier'), findsOneWidget);
    expect(find.text('Off'), findsOneWidget);
    expect(find.text('Off · needs an update'), findsOneWidget);
    // A watch event replaces the list.
    gateway.extensionsController.add([greeter(active: null)]);
    await tester.pumpAndSettle();
    expect(find.text('notifier'), findsNothing);
    expect(find.text('Off'), findsOneWidget);
  });

  testWidgets('rollback_calls_set_active', (tester) async {
    final gateway = await pumpPage(tester, [greeter()]);
    await expand(tester, 'greeter');
    expect(button('1.0.1', 'Use this version'), findsNothing);
    await tester.tap(button('1.0.0', 'Use this version'));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('setExtensionActive')), [
      'setExtensionActive(greeter, 1.0.0)',
    ]);
  });

  testWidgets('turn_off_calls_set_active_none', (tester) async {
    final gateway = await pumpPage(tester, [greeter()]);
    await expand(tester, 'greeter');
    expect(button('1.0.0', 'Turn off'), findsNothing);
    await tester.tap(button('1.0.1', 'Turn off'));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('setExtensionActive')), [
      'setExtensionActive(greeter, null)',
    ]);
  });

  testWidgets('load_error_shown_plain', (tester) async {
    await pumpPage(tester, [greeter()]);
    await expand(tester, 'greeter');
    final error = find.descendant(
      of: find.byKey(const ValueKey('ext:greeter@1.0.2')),
      matching: find.text(_loadError),
    );
    expect(error, findsOneWidget);
    expect(tester.widget<Text>(error).data, _loadError);
    expect(find.text('boom'), findsNothing);
  });

  testWidgets('failure_shows_the_error', (tester) async {
    final gateway = await pumpPage(tester, [greeter()]);
    gateway.failOn['setExtensionActive'] = const UiError(
      code: 'failed',
      message: 'greeter 1.0.0: it failed to load: x',
    );
    await expand(tester, 'greeter');
    await tester.tap(button('1.0.0', 'Use this version'));
    await tester.pumpAndSettle();
    expect(find.text('greeter 1.0.0: it failed to load: x'), findsOneWidget);
  });

  testWidgets('wrapped_tools_are_named', (tester) async {
    await pumpPage(tester, [
      greeter(wraps: ['share', 'write']),
    ]);
    await expand(tester, 'greeter');
    expect(
      find.text(
        'Runs its own code around share, write and can change what they return.',
      ),
      findsOneWidget,
    );
  });

  testWidgets('empty_text', (tester) async {
    await pumpPage(tester, []);
    expect(find.text('No extensions installed.'), findsOneWidget);
  });

  List<String> deletes(FakeGateway g) =>
      g.calls.where((c) => c.startsWith('deleteExtension')).toList();

  UiExtension single() => UiExtension(
    name: 'greeter',
    active: '1.0.0',
    versions: greeter().versions.take(1).toList(),
    wraps: const [],
    needsUpdate: false,
  );

  testWidgets('one_version_has_no_version_icon', (tester) async {
    await pumpPage(tester, [single()]);
    await expand(tester, 'greeter');
    expect(find.byTooltip('Delete greeter'), findsOneWidget);
    expect(find.byTooltip('Delete version 1.0.0'), findsNothing);
  });

  testWidgets('each_of_two_versions_has_an_icon', (tester) async {
    await pumpPage(tester, [greeter()]);
    await expand(tester, 'greeter');
    expect(find.byTooltip('Delete greeter'), findsOneWidget);
    for (final v in ['1.0.0', '1.0.1', '1.0.2']) {
      expect(find.byTooltip('Delete version $v'), findsOneWidget);
    }
  });

  testWidgets('delete_confirms_first', (tester) async {
    final gateway = await pumpPage(tester, [greeter()]);
    await expand(tester, 'greeter');
    await tester.tap(find.byTooltip('Delete version 1.0.0'));
    await tester.pumpAndSettle();
    expect(find.text('Delete greeter 1.0.0?'), findsOneWidget);
    expect(find.textContaining('This version is removed.'), findsOneWidget);
    expect(find.textContaining('turned off'), findsNothing);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(deletes(gateway), isEmpty);
    await tester.tap(find.byTooltip('Delete version 1.0.0'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await tester.pumpAndSettle();
    expect(deletes(gateway), ['deleteExtension(greeter, 1.0.0)']);
    await tester.tap(find.byTooltip('Delete greeter'));
    await tester.pumpAndSettle();
    expect(find.text('Delete greeter?'), findsOneWidget);
    expect(find.textContaining('Every version is removed.'), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await tester.pumpAndSettle();
    expect(deletes(gateway).last, 'deleteExtension(greeter, null)');
  });

  testWidgets('deleting_the_active_version_says_it_turns_off', (tester) async {
    await pumpPage(tester, [greeter()]);
    await expand(tester, 'greeter');
    await tester.tap(find.byTooltip('Delete version 1.0.1'));
    await tester.pumpAndSettle();
    expect(find.textContaining('greeter will be turned off.'), findsOneWidget);
  });

  testWidgets('refused_delete_shows_the_error', (tester) async {
    final gateway = await pumpPage(tester, [greeter()]);
    gateway.failOn['deleteExtension'] = const UiError(
      code: 'invalid',
      message: 'not found: version 1.0.0 of greeter',
    );
    await expand(tester, 'greeter');
    await tester.tap(find.byTooltip('Delete version 1.0.0'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await tester.pumpAndSettle();
    expect(find.text('not found: version 1.0.0 of greeter'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  testWidgets('turning_on_an_older_version_with_packages_warns', (
    tester,
  ) async {
    UiExtensionVersion v(String version, bool bundled) => UiExtensionVersion(
      version: version,
      digest12: 'aaaaaaaaaaaa',
      installedMs: 1764200000000,
      bundled: bundled,
    );
    await pumpPage(tester, [
      UiExtension(
        name: 'greeter',
        active: '2.0.0',
        wraps: const [],
        needsUpdate: false,
        versions: [
          v('1.0.0', false),
          v('1.1.0', true),
          v('2.0.0', true),
          v('3.0.0', true),
        ],
      ),
    ]);
    await expand(tester, 'greeter');
    Finder warning(String version) => find.descendant(
      of: find.byKey(ValueKey('ext:greeter@$version')),
      matching: find.text(
        'Data written by a newer version may not be readable by this one.',
      ),
    );
    expect(warning('1.1.0'), findsOneWidget);
    expect(warning('1.0.0'), findsNothing);
    expect(warning('2.0.0'), findsNothing);
    expect(warning('3.0.0'), findsNothing);
  });
}
