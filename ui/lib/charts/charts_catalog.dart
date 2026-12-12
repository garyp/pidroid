import 'dart:convert';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart' show rootBundle;

import 'chart_functions.dart';
import 'chart_spec.dart';
import 'chart_view.dart';

/// The default height of a chart, in logical pixels.
const defaultChartHeight = 240.0;

Widget _buildChart(
  BuildContext context,
  ComponentNode<ComponentImplementation> node,
  ComponentProps props,
  ChildWidgetBuilder buildChild,
) {
  final spec = ChartSpec.parse({
    'kind': props.string('kind'),
    'series': props.value('series'),
    'description': props.string('description'),
    'xLabel': props.string('xLabel'),
    'yLabel': props.string('yLabel'),
    'xScale': props.string('xScale'),
    'yScale': props.string('yScale'),
    'yMin': props.number('yMin'),
    'yMax': props.number('yMax'),
  });
  if (spec == null) {
    return const Text("This chart can't be shown.");
  }
  return ChartView(
    spec: spec,
    height: (props.number('height') ?? defaultChartHeight).clamp(80, 600),
  );
}

/// The widget builder of each component of the charts catalog, by name.
final Map<String, ComponentWidgetBuilder> chartComponentBuilders = {
  'Chart': _buildChart,
};

/// The Flutter asset holding the catalog document: a symlink to the one checked-in document,
/// `runtime-js/src/builtins/a2ui/charts/catalog.json`, which the JS runtime reads too.
const chartsCatalogAsset = 'assets/a2ui/charts-catalog.json';

/// The id of PiDroid's charts catalog (the document's `catalogId`).
const chartsCatalogId =
    'https://pidroid.dev/a2ui/v1_0/catalogs/charts/catalog.json';

/// Reads the charts catalog [document] (`Catalog.fromJson`, a2ui_core) and attaches the widget
/// builders and function implementations by name. Throws [StateError] (or upstream's
/// `A2uiCatalogError`) when the document is invalid, declares a component or function with no
/// implementation, or lacks one that has an implementation, or when the built catalog does not
/// write the document back.
CatalogImplementation chartsCatalogFrom(String document) {
  final json = jsonDecode(document);
  if (json is! Map<String, Object?>) {
    throw StateError('The charts catalog document is not a JSON object');
  }
  final api = Catalog.fromJson(json, expectedCatalogId: chartsCatalogId);
  final unused = chartComponentBuilders.keys.where(
    (n) => !api.components.containsKey(n),
  );
  if (unused.isNotEmpty) {
    throw StateError(
      'The charts catalog document does not declare the component(s) '
      '${unused.join(', ')}',
    );
  }
  final withMetadata = [
    for (final c in api.components.values)
      if (c.metadata != null) c.name,
  ];
  if (withMetadata.isNotEmpty) {
    throw StateError(
      'The charts catalog document gives component(s) ${withMetadata.join(', ')} '
      'a metadata, which PiDroid does not carry (ComponentImplementation has no '
      'metadata field)',
    );
  }
  final catalog = CatalogImplementation(
    id: api.id,
    schemaId: api.schemaId,
    schemaDialect: api.schemaDialect,
    title: api.title,
    description: api.description,
    instructions: api.instructions,
    protocolVersion: api.protocolVersion,
    themeSchema: api.themeSchema,
    definitions: api.definitions,
    components: [
      for (final c in api.components.values)
        ComponentImplementation(
          name: c.name,
          schema: c.schema,
          allowedParents: c.allowedParents,
          allowedChildren: c.allowedChildren,
          builder:
              chartComponentBuilders[c.name] ??
              (throw StateError(
                'The charts catalog document declares the component '
                '"${c.name}", which has no implementation',
              )),
        ),
    ],
    functions: chartFunctions(api.functions.values),
  );
  if (!_jsonEquals(catalog.toJson(), json)) {
    throw StateError(
      'The charts catalog built from the document does not write the '
      'document back: a field was not carried over',
    );
  }
  return catalog;
}

bool _jsonEquals(Object? a, Object? b) =>
    jsonEncode(_sorted(a)) == jsonEncode(_sorted(b));

Object? _sorted(Object? v) => switch (v) {
  Map() => {for (final k in v.keys.toList()..sort()) k: _sorted(v[k])},
  List() => [for (final e in v) _sorted(e)],
  _ => v,
};

CatalogImplementation? _chartsCatalog;

/// Loads the charts catalog from its asset, once. Call it (and await it) at startup, before a
/// surface is shown. A missing or invalid asset throws.
Future<void> loadChartsCatalog([AssetBundle? bundle]) async {
  installChartsCatalog(
    await (bundle ?? rootBundle).loadString(chartsCatalogAsset),
  );
}

/// Builds the charts catalog from its [document] and installs it as [chartsCatalog]. Tests use it
/// to load the catalog without a binding (and so without an asset bundle).
void installChartsCatalog(String document) {
  _chartsCatalog = chartsCatalogFrom(document);
}

/// PiDroid's charts catalog, built from the document by [loadChartsCatalog].
CatalogImplementation chartsCatalog() =>
    _chartsCatalog ??
    (throw StateError(
      'The charts catalog is not loaded: await loadChartsCatalog() at startup',
    ));
