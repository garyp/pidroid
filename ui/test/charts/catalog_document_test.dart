import 'dart:convert';
import 'dart:io';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:flutter/services.dart' show rootBundle;
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/charts/chart_functions.dart';
import 'package:pidroid/charts/chart_spec.dart';
import 'package:pidroid/charts/formula.dart';
import 'package:pidroid/charts/charts_catalog.dart';

const documentPath = '../runtime-js/src/builtins/a2ui/charts/catalog.json';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('the_bundled_asset_is_the_document', () async {
    // The asset is a symlink to the document; rootBundle must serve the document's own bytes.
    expect(
      await rootBundle.loadString(chartsCatalogAsset),
      File(documentPath).readAsStringSync(),
    );
    expect(
      FileSystemEntity.isLinkSync('assets/a2ui/charts-catalog.json'),
      isTrue,
    );
  });

  test('every_definition_has_an_implementation_and_vice_versa', () {
    final catalog = chartsCatalog();
    final api = Catalog.fromJson(
      jsonDecode(File(documentPath).readAsStringSync()) as Map<String, Object?>,
    );
    expect(catalog.id, chartsCatalogId);
    expect(chartComponentBuilders.keys, unorderedEquals(api.components.keys));
    expect(chartFunctionBodies.keys, unorderedEquals(api.functions.keys));
    expect(
      catalog.components.keys,
      unorderedEquals(chartComponentBuilders.keys),
    );
    expect(catalog.functions.keys, unorderedEquals(chartFunctionBodies.keys));
  });

  Map<String, Object?> doc() =>
      jsonDecode(File(documentPath).readAsStringSync()) as Map<String, Object?>;

  test('an_unknown_component_or_function_in_the_document_is_an_error', () {
    final extraComponent = doc();
    (extraComponent['components']! as Map)['Other'] = {
      'type': 'object',
      'properties': {
        'component': {'const': 'Other'},
      },
      'required': ['component'],
    };
    (((extraComponent[r'$defs']! as Map)['anyComponent']! as Map)['oneOf']!
            as List)
        .add({r'$ref': '#/components/Other'});
    expect(
      () => chartsCatalogFrom(jsonEncode(extraComponent)),
      throwsA(isA<StateError>()),
    );
    final noFunction = doc();
    (noFunction['functions']! as Map).remove('sample');
    (((noFunction[r'$defs']! as Map)['anyFunction']! as Map)['oneOf']! as List)
        .removeLast();
    expect(
      () => chartsCatalogFrom(jsonEncode(noFunction)),
      throwsA(isA<StateError>()),
    );
    expect(() => chartsCatalogFrom('[]'), throwsA(isA<StateError>()));
    expect(() => chartsCatalogFrom('{'), throwsFormatException);
  });

  test('the_built_catalog_is_the_document', () {
    final doc = jsonDecode(
      File('../runtime-js/src/builtins/a2ui/charts/catalog.json')
          .readAsStringSync(),
    ) as Map<String, Object?>;
    final catalog = chartsCatalog();
    expect(catalog.id, doc['catalogId']);
    expect(catalog.instructions, doc['instructions']);
    expect(
      catalog.components.keys,
      unorderedEquals((doc['components']! as Map).keys),
    );
    expect(
      catalog.functions.keys,
      unorderedEquals((doc['functions']! as Map).keys),
    );
  });

  test('the_built_catalog_writes_the_document', () {
    // Upstream's strong check (a2ui_core basic_catalog_test.dart): toJson is the document.
    expect(jsonDecode(jsonEncode(chartsCatalog().toJson())), equals(doc()));
  });

  test('the_document_matches_the_constants_that_enforce_it', () {
    final d = doc();
    final chart =
        ((d['components']! as Map)['Chart']! as Map)['properties']! as Map;
    expect((chart['kind'] as Map)['enum'], [
      for (final k in ChartKind.values) k.name,
    ]);
    for (final axis in ['xScale', 'yScale']) {
      expect((chart[axis] as Map)['enum'], [
        for (final k in AxisScale.values) k.name,
      ]);
    }
    final fns = d['functions']! as Map;
    final sample =
        ((fns['sample']! as Map)['properties']! as Map)['args']! as Map;
    final props = sample['properties']! as Map;
    expect((props['count'] as Map)['maximum'], maxSamples);
    expect((props['expr'] as Map)['maxLength'], Formula.maxLength);
    final evalProps =
        ((((fns['evaluate']! as Map)['properties']! as Map)['args']!
                as Map)['properties']!
            as Map);
    expect((evalProps['expr'] as Map)['maxLength'], Formula.maxLength);
  });
}
