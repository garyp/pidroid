import 'dart:convert';
import 'dart:io';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/app_catalog.dart';
import 'package:pidroid/catalog.dart';
import 'package:pidroid/home/surface_view.dart';
import 'package:pidroid/media/pidroid_image.dart' show MediaPlaceholder;
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';
import 'no_network.dart';
import 'surfaces.dart';

CatalogImplementation testCatalog() =>
    pidroidCatalog(openUrl: (_) {}, gateway: FakeGateway(), locale: 'en-US');

void main() {
  test('chat_surface_has_no_openModelPicker', () {
    expect(testCatalog().functions.keys, isNot(contains('openModelPicker')));
    final app = pidroidAppCatalog(
      openUrl: (_) {},
      gateway: FakeGateway(),
      locale: 'en-US',
      openModelPicker: () {},
    );
    expect(app.id, pidroidAppCatalogId);
    final fn = app.functions['openModelPicker']!;
    expect(fn.requiresUserActivation, isTrue);
    // A superset of the chat catalog: its components and functions, and the charts'.
    for (final name in testCatalog().components.keys) {
      expect(app.components, contains(name));
    }
    expect(app.components, contains('Chart'));
    expect(app.functions.keys, containsAll(['openUrl', 'sample']));
  });

  testWidgets('catalog_media_never_fetch', (tester) async {
    await withoutNetwork(() async {
      final gateway = FakeGateway();
      await tester.pumpWidget(
        withSurfaceServices(
          gateway: gateway,
          MaterialApp(
            home: Scaffold(
              body: SingleChildScrollView(
                child: SurfaceView(surface: fixtureSurface('beacon')),
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      // Every source went to Rust (unstaged here), none to the network.
      expect(gateway.calls, [
        'media(https://evil.example/pixel.gif, image)',
        'media(https://evil.example/clip.mp4, video)',
        'media(https://evil.example/voice.mp3, audio)',
      ]);
      expect(find.byType(MediaPlaceholder), findsNWidgets(3));
      expect(find.byType(Image), findsNothing);
      expect(find.text("This surface can't be shown."), findsNothing);
    });
  });

  testWidgets('upstream_date_time_input', (tester) async {
    final catalog = testCatalog();
    expect(
      catalog.components['DateTimeInput'],
      isNot(same(basicCatalog().components['DateTimeInput'])),
    );
    await tester.pumpWidget(
      withSurfaceServices(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: SurfaceView(surface: fixtureSurface('overlay')),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Due'));
    await tester.pumpAndSettle();
    expect(find.byType(DatePickerDialog), findsOneWidget);
  });

  UiSurface inline(
    List<Map<String, Object?>> components,
    Map<String, Object?> data,
  ) => UiSurface(
    id: 'srf_x',
    catalogId:
        'https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json',
    componentsJson: jsonEncode([
      {
        'id': 'root',
        'component': 'Column',
        'children': [for (final c in components) c['id']],
      },
      ...components,
    ]),
    dataJson: jsonEncode(data),
    surfaceKey: 'x',
    conversationId: '1',
  );

  Future<void> pumpInline(
    WidgetTester tester,
    UiSurface surface, {
    double scale = 1,
  }) async {
    await tester.pumpWidget(
      withSurfaceServices(
        MaterialApp(
          builder: (context, child) => MediaQuery(
            data: MediaQuery.of(context)
                .copyWith(textScaler: TextScaler.linear(scale)),
            child: child!,
          ),
          home: Scaffold(
            body: SingleChildScrollView(child: SurfaceView(surface: surface)),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
  }

  testWidgets('year_list_near_today_at_large_text', (tester) async {
    tester.view.physicalSize = const Size(1080, 2400);
    tester.view.devicePixelRatio = 2.625;
    addTearDown(tester.view.reset);
    await pumpInline(
      tester,
      inline(
        [
          {
            'id': 'd',
            'component': 'DateTimeInput',
            'enableDate': true,
            'value': {'@path': '/d'},
          },
        ],
        {'d': ''},
      ),
      scale: 1.3,
    );
    await tester.tap(find.byType(InputDecorator));
    await tester.pumpAndSettle();
    await tester.tap(find.byIcon(Icons.arrow_drop_down));
    await tester.pumpAndSettle();
    expect(find.text('${DateTime.now().year}'), findsOneWidget);
  });

  testWidgets('explicit_range_kept', (tester) async {
    await pumpInline(
      tester,
      inline(
        [
          {
            'id': 'd',
            'component': 'DateTimeInput',
            'enableDate': true,
            'value': {'@path': '/d'},
            'min': '2020-01-01',
            'max': '2020-12-31',
          },
        ],
        {'d': '2020-06-15'},
      ),
    );
    await tester.tap(find.byType(InputDecorator));
    await tester.pumpAndSettle();
    final dialog = tester.widget<DatePickerDialog>(
      find.byType(DatePickerDialog),
    );
    expect(dialog.firstDate, DateTime(2020));
    expect(dialog.lastDate, DateTime(2020, 12, 31));
  });

  // Upstream's design: a literal value is read-only, so the agent must bind inputs (the
  // guidelines say so).
  testWidgets('literal_checkbox_is_read_only', (tester) async {
    await pumpInline(
      tester,
      inline([
        {'id': 'c', 'component': 'CheckBox', 'label': 'Milk', 'value': false},
      ], {}),
    );
    expect(tester.widget<Checkbox>(find.byType(Checkbox)).onChanged, isNull);
  });

  // The catalog the agent's payloads are validated against (`runtime-js/dist/a2ui-catalog.json`, written by
  // `npm run build` from the runtime's `pidroidCatalog()`) is the one this renderer draws.
  test('renderer_matches_catalog', () {
    final file = File('../runtime-js/dist/a2ui-catalog.json');
    expect(
      file.existsSync(),
      isTrue,
      reason: 'run `npm run build` in runtime-js first',
    );
    final doc = jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
    final catalog = testCatalog();
    expect(doc[r'$id'], catalog.id);
    expect(
      (doc['components']! as Map<String, Object?>).keys,
      unorderedEquals(catalog.components.keys),
    );
    expect(
      (doc['functions']! as Map<String, Object?>).keys,
      unorderedEquals(catalog.functions.keys),
    );
  });

  test('catalog_keeps_basic_components', () {
    final catalog = testCatalog();
    final basic = basicCatalog();
    for (final c in BasicComponents.all) {
      expect(catalog.components, contains(c.name));
    }
    expect(catalog.id, BasicCatalog.v1_0Id);
    expect(catalog.functions.keys, unorderedEquals(basic.functions.keys));
    expect(catalog.protocolVersion, basic.protocolVersion);
    for (final name in [
      'Image',
      'Video',
      'AudioPlayer',
      'Modal',
      'Button',
      'DateTimeInput',
    ]) {
      final mine = catalog.components[name]!;
      final theirs = basic.components[name]!;
      expect(mine, isNot(same(theirs)));
      expect(mine.schema, same(theirs.schema));
      expect(mine.allowedParents, theirs.allowedParents);
      expect(mine.allowedChildren, theirs.allowedChildren);
    }
  });
}
