import 'dart:convert';
import 'dart:io';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/catalog.dart';
import 'package:pidroid/home/surface_view.dart';

import 'no_network.dart';
import 'surfaces.dart';

void main() {
  testWidgets('catalog_media_never_fetch', (tester) async {
    await withoutNetwork(() async {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: SurfaceView(surface: fixtureSurface('beacon')),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(find.byType(MediaPlaceholder), findsNWidgets(3));
      expect(find.text('tracking pixel'), findsOneWidget);
      expect(find.text('Video'), findsOneWidget);
      expect(find.text('voice note'), findsOneWidget);
      expect(find.byType(Image), findsNothing);
      expect(find.text("This surface can't be shown."), findsNothing);
    });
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
    final catalog = pidroidCatalog();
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
    final catalog = pidroidCatalog();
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
      'DateTimeInput',
      'Button',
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
