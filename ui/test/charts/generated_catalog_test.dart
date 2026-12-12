import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/charts/chart_functions.dart';
import 'package:pidroid/charts/chart_spec.dart';
import 'package:pidroid/charts/formula.dart';
import 'package:pidroid/charts/charts_catalog.dart';
import 'package:pidroid/charts/charts_catalog.g.dart';

import '../../tool/generate_charts_catalog.dart' as codegen;

void main() {
  test('generated_catalog_matches_the_document', () async {
    // The check mode of `dart run tool/generate_charts_catalog.dart`, as upstream's
    // basic_catalog_test.dart does for the basic catalog.
    final generated = await codegen.generate();
    expect(
      File(codegen.output).readAsStringSync(),
      generated,
      reason: 'run `dart run tool/generate_charts_catalog.dart`',
    );
  });

  test('every_generated_definition_has_an_implementation_and_vice_versa', () {
    final catalog = chartsCatalog();
    expect(catalog.id, chartsCatalogId);
    expect(
      chartComponentBuilders.keys,
      unorderedEquals([for (final c in chartsComponents()) c.name]),
    );
    expect(
      chartFunctionBodies.keys,
      unorderedEquals([for (final f in chartsFunctionSignatures()) f.name]),
    );
    expect(
      catalog.components.keys,
      unorderedEquals(chartComponentBuilders.keys),
    );
    expect(catalog.functions.keys, unorderedEquals(chartFunctionBodies.keys));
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

  Map<String, Object?> doc() => jsonDecode(
    File('../runtime-js/src/builtins/a2ui/charts/catalog.json')
        .readAsStringSync(),
  ) as Map<String, Object?>;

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
