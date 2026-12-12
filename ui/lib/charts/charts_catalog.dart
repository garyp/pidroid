import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:json_schema_builder/json_schema_builder.dart';

import 'chart_functions.dart';
import 'chart_spec.dart';
import 'chart_view.dart';

/// The id of PiDroid's charts catalog, registered next to the basic catalog (upstream's
/// "Defining Custom Components", a2ui_flutter 0.6.0 README). A surface's components and calls
/// name it with `@catalogId`/`catalogId`.
const chartsCatalogId =
    'https://pidroid.dev/a2ui/v1_0/catalogs/charts/catalog.json';

/// The default height of a chart, in logical pixels.
const defaultChartHeight = 240.0;

ComponentImplementation _chart() => ComponentImplementation(
  name: 'Chart',
  schema: Schema.object(
    properties: {
      'kind': Schema.string(
        description:
            'line, area, scatter, bar, pie, radar, candlestick or gauge.',
        enumValues: [for (final k in ChartKind.values) k.name],
      ),
      'series': CommonSchemasV1.dynamicValue,
      'description': CommonSchemasV1.dynamicString,
      'xLabel': CommonSchemasV1.dynamicString,
      'yLabel': CommonSchemasV1.dynamicString,
      'xScale': Schema.string(
        description: 'linear (default) or log.',
        enumValues: [for (final s in AxisScale.values) s.name],
      ),
      'yScale': Schema.string(
        description: 'linear (default) or log.',
        enumValues: [for (final s in AxisScale.values) s.name],
      ),
      'yMin': CommonSchemasV1.dynamicNumber,
      'yMax': CommonSchemasV1.dynamicNumber,
      'height': Schema.number(description: 'Pixels, default 240.'),
    },
    required: ['kind', 'series', 'description'],
  ),
  builder: (context, node, props, buildChild) {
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
  },
);

/// PiDroid's charts catalog: the `Chart` component and the `evaluate` and `sample` functions.
CatalogImplementation chartsCatalog() => CatalogImplementation(
  id: chartsCatalogId,
  protocolVersion: A2uiProtocolVersion.v1_0,
  components: [_chart()],
  functions: chartFunctions(),
);
