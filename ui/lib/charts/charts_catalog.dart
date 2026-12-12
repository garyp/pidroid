import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import 'chart_functions.dart';
import 'charts_catalog.g.dart';
import 'chart_spec.dart';
import 'chart_view.dart';

export 'charts_catalog.g.dart' show chartsCatalogId;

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

/// PiDroid's charts catalog: the generated definitions (`charts_catalog.g.dart`, from the catalog
/// document) with the widget builders and function implementations attached by name.
CatalogImplementation chartsCatalog() => chartsCatalogOf([
  for (final api in chartsComponents())
    ComponentImplementation(
      name: api.name,
      schema: api.schema,
      allowedParents: api.allowedParents,
      allowedChildren: api.allowedChildren,
      builder: chartComponentBuilders[api.name]!,
    ),
], chartFunctions());
