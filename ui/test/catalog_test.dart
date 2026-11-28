import 'dart:convert';
import 'dart:io';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/catalog.dart';
import 'package:pidroid/home/surface_view.dart';
import 'package:pidroid/media/pidroid_image.dart' show MediaPlaceholder;

import 'fake_gateway.dart';
import 'no_network.dart';
import 'surfaces.dart';

CatalogImplementation testCatalog() =>
    pidroidCatalog(openUrl: (_) {}, gateway: FakeGateway(), locale: 'en-US');

void main() {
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
      same(basicCatalog().components['DateTimeInput']),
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
    for (final name in ['Image', 'Video', 'AudioPlayer', 'Modal', 'Button']) {
      final mine = catalog.components[name]!;
      final theirs = basic.components[name]!;
      expect(mine, isNot(same(theirs)));
      expect(mine.schema, same(theirs.schema));
      expect(mine.allowedParents, theirs.allowedParents);
      expect(mine.allowedChildren, theirs.allowedChildren);
    }
  });
}
