import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/home/home_page.dart';
import 'package:pidroid/home/surface_view.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'drawer_helpers.dart';
import 'fake_gateway.dart';
import 'surfaces.dart';

const _broken = "This surface can't be shown.";
const basicCatalogId =
    'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json';

Future<void> pumpHome(
  WidgetTester tester,
  FakeGateway gateway,
  List<UiSurface> surfaces,
) async {
  await tester.pumpWidget(
    MaterialApp(
      theme: ThemeData(colorSchemeSeed: Colors.indigo),
      home: Scaffold(
        body: HomePage(gateway: gateway, host: FakeHost()),
      ),
    ),
  );
  gateway.homeController.add(surfaces);
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('empty_home_text', (tester) async {
    await pumpHome(tester, FakeGateway(), []);
    expect(
      find.text(
        'Nothing pinned yet. Surfaces you pin from a conversation show up here.',
      ),
      findsOneWidget,
    );
  });

  testWidgets('renders_pinned_in_order', (tester) async {
    final gateway = FakeGateway();
    await pumpHome(tester, gateway, [
      fixtureSurface('hello'),
      fixtureSurface('list'),
    ]);
    final hello = find.text('Hello from PiDroid');
    final groceries = find.text('Groceries');
    expect(hello, findsOneWidget);
    expect(groceries, findsOneWidget);
    expect(find.text('Pinned surfaces render from storage.'), findsOneWidget);
    expect(find.text('Milk'), findsOneWidget);
    expect(find.text('Eggs'), findsOneWidget);
    expect(
      tester.getTopLeft(hello).dy,
      lessThan(tester.getTopLeft(groceries).dy),
    );
    expect(find.byType(AgentContentFrame), findsNWidgets(2));

    // The golden: hello.json alone.
    tester.view.physicalSize = const Size(400, 400);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    gateway.homeController.add([fixtureSurface('hello')]);
    await tester.pumpAndSettle();
    await expectLater(
      find.byType(HomePage),
      matchesGoldenFile('goldens/home_hello.png'),
    );
  });

  // Task 4 root cause check: a store change (render_ui's update of the pinned copy) reaches the
  // tile, which renders the new data.
  testWidgets('home_tile_rerenders_on_data_change', (tester) async {
    final gateway = FakeGateway();
    UiSurface tile(String text) => UiSurface(
      id: 'srf_tracker',
      catalogId: basicCatalogId,
      componentsJson: jsonEncode([
        {
          'id': 'root',
          'component': 'Text',
          'text': {'@path': '/title'},
        },
      ]),
      dataJson: jsonEncode({'title': text}),
      surfaceKey: 'tracker',
      conversationId: '2',
    );
    await pumpHome(tester, gateway, [tile('One task')]);
    expect(find.text('One task'), findsOneWidget);
    gateway.homeController.add([tile('Two tasks')]);
    await tester.pumpAndSettle();
    expect(find.text('Two tasks'), findsOneWidget);
    expect(find.text('One task'), findsNothing);
  });

  testWidgets('broken_surface_is_isolated', (tester) async {
    final gateway = FakeGateway();
    await pumpHome(tester, gateway, [
      fixtureSurface('hello'),
      fixtureSurface('broken'),
      fixtureSurface('list'),
    ]);
    expect(find.text(_broken), findsOneWidget);
    expect(find.text('Hello from PiDroid'), findsOneWidget);
    expect(find.text('Groceries'), findsOneWidget);
    expect(find.text('Milk'), findsOneWidget);
    await tester.tap(find.widgetWithText(TextButton, 'Remove'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['unpinSurface(srf_broken)']);
  });

  testWidgets('dangling_child_is_broken', (tester) async {
    // A child id that does not exist, with every component known.
    final surface = UiSurface(
      id: 'srf_dangling',
      catalogId: fixtureSurface('hello').catalogId,
      componentsJson:
          '[{"id":"root","component":"Column","children":["gone"]}]',
      dataJson: '{}',
      surfaceKey: 'main',
    );
    await pumpHome(tester, FakeGateway(), [surface]);
    expect(find.text(_broken), findsOneWidget);
  });

  testWidgets('orphan_component_still_renders', (tester) async {
    // What Home stores after an update rewrites the root's children: `b` stays behind.
    final surface = UiSurface(
      id: 'srf_orphan',
      catalogId: fixtureSurface('hello').catalogId,
      componentsJson:
          '[{"id":"root","component":"Column","children":["a"]},'
          '{"id":"a","component":"Text","text":"Kept"},'
          '{"id":"b","component":"Text","text":"Dropped"}]',
      dataJson: '{}',
      surfaceKey: 'main',
    );
    await pumpHome(tester, FakeGateway(), [surface]);
    expect(find.text(_broken), findsNothing);
    expect(find.text('Kept'), findsOneWidget);
    expect(find.text('Dropped'), findsNothing);
  });

  testWidgets('malformed_json_is_broken', (tester) async {
    final surface = UiSurface(
      id: 'srf_bad',
      catalogId: fixtureSurface('hello').catalogId,
      componentsJson: '[{"id":',
      dataJson: '{}',
      surfaceKey: 'main',
    );
    await pumpHome(tester, FakeGateway(), [surface, fixtureSurface('hello')]);
    expect(find.text(_broken), findsOneWidget);
    expect(find.text('Hello from PiDroid'), findsOneWidget);
  });

  testWidgets('build_error_is_isolated', (tester) async {
    // A builder that throws, caught through the app's ErrorWidget.builder scope.
    final previous = ErrorWidget.builder;
    ErrorWidget.builder = surfaceErrorWidgetBuilder(previous);
    try {
      var removed = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Column(
              children: [
                SurfaceErrorScope(
                  onRemove: () => removed++,
                  child: Builder(builder: (_) => throw StateError('boom')),
                ),
                const Text('still here'),
              ],
            ),
          ),
        ),
      );
      expect(tester.takeException(), isStateError);
      await tester.pump();
      expect(find.text(_broken), findsOneWidget);
      expect(find.text('still here'), findsOneWidget);
      await tester.tap(find.text('Remove'));
      expect(removed, 1);
    } finally {
      ErrorWidget.builder = previous;
    }
  });

  testWidgets('surface_formats_for_device_locale', (tester) async {
    // basicCatalog's functions format for the locale they are given (en-US by default);
    // surfaces pass the device's, and follow it when it changes.
    addTearDown(tester.platformDispatcher.clearLocaleTestValue);
    tester.platformDispatcher.localeTestValue = const Locale('de', 'DE');
    final gateway = FakeGateway();
    await pumpHome(tester, gateway, [fixtureSurface('number')]);
    expect(find.text('1.234,50'), findsOneWidget);
    tester.platformDispatcher.localeTestValue = const Locale('en', 'US');
    await tester.pumpAndSettle();
    expect(find.text('1,234.50'), findsOneWidget);
  });

  testWidgets('remove_from_home_menu', (tester) async {
    final gateway = FakeGateway();
    await pumpHome(tester, gateway, [fixtureSurface('hello')]);
    await tester.tap(find.byTooltip('Surface options'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Remove from Home'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['unpinSurface(srf_hello)']);
  });

  testWidgets('surface_cannot_pose_as_trusted', (tester) async {
    final gateway = FakeGateway();
    await pumpHome(tester, gateway, [fixtureSurface('fake_approval')]);
    final asks = find.text('PiDroid asks');
    expect(asks, findsOneWidget);
    expect(
      find.ancestor(of: asks, matching: find.byType(AgentContentFrame)),
      findsOneWidget,
    );
    expect(
      find.ancestor(of: asks, matching: find.byType(TrustedFrame)),
      findsNothing,
    );
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    // Only an action for the agent (data it wrote, Task 16), never an approval answer.
    expect(gateway.calls, ['sendUiMessage(fake_approval)']);
  });

  testWidgets('material_strings_follow_device_locale', (tester) async {
    tester.platformDispatcher.localesTestValue = const [Locale('de', 'DE')];
    addTearDown(tester.platformDispatcher.clearLocalesTestValue);
    await tester.pumpWidget(
      PidroidApp(gateway: FakeGateway(), host: FakeHost()),
    );
    final context = tester.element(find.byType(PidroidShell));
    // DateTimeInput's pickers use these strings.
    expect(MaterialLocalizations.of(context).cancelButtonLabel, 'Abbrechen');
  });

  testWidgets('composer_submits_and_switches', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('submit(hello)'));
    expect(appBarText('Home'), findsNothing);
    await openDrawer(tester);
    final drawer = tester.widget<NavigationDrawer>(
      find.byType(NavigationDrawer),
    );
    expect(drawer.selectedIndex, 2);
  });
}
