// PiDroid's charts catalog, the second A2UI catalog (charts design 2026-12-11, item 1; upstream's pattern: "put your
// components in a catalog of their own and register it next to the basic catalog", a2ui_flutter 0.6.0 README,
// "Defining Custom Components"). One component, `Chart`, and two pure renderer functions, `evaluate` and `sample`, which
// the Flutter renderer implements (`ui/lib/charts/`; a Flutter test checks the names against this document).
//
// Written as a catalog document, the format the runtime loads (`InMemoryCatalogProvider`, compile.ts) and the Flutter test
// reads (`dist/a2ui-charts-catalog.json`, written by build.mjs). Unlike the basic catalog it needs no DOM, so the runtime
// bundle could import it directly; it loads the JSON all the same, so both catalogs come from one place.
import { CatalogConfig, InMemoryCatalogProvider } from "@a2ui/agent";

export const CHARTS_CATALOG_ID = "https://pidroid.dev/a2ui/v1_0/catalogs/charts/catalog.json";

const KINDS = ["line", "area", "scatter", "bar", "pie", "radar", "candlestick", "gauge"];
const SCALES = ["linear", "log"];
const REF = "common_types.json#/$defs/";

const INSTRUCTIONS = `Charts draw points; formulas make them. A Slider bound to a data path changes a chart that \
reads that path, in the app, with no turn for you: put the slider's value in the data model, bind it into sample() or \
evaluate(), and the curve and the readout follow the user's finger.

## Chart
Give every Chart a description (what it shows, in a sentence): it is what a screen reader says, and the chart has a table \
of its values under it. At most 4 series, 500 points per series (12 slices in a pie, 3 to 12 axes in a radar); more is cut. \
A value that is not a number (null, or a formula's division by zero) is a gap. series is a list of {label, points}; \
points by kind:
- line, area, scatter: [[x, y], ...]. Usually points: sample(...). area is a line with a fill.
- bar: [[category, y], ...]; categories are text or numbers, in first-seen order, and series are grouped side by side.
- pie: the first series only, [[label, value], ...].
- radar: [[axis label, value], ...]; the axes come from the first series, the other series follow them by position.
- candlestick: the first series only, [[x, open, high, low, close], ...].
- gauge: the first series only, [[value]], on the scale yMin to yMax (default 0 to 100).
Axes scale themselves; set yMin or yMax to fix an end. xScale and yScale are linear (default) or log (line, area and \
scatter: both axes; bar and candlestick: yScale). A log axis draws ticks at powers of ten, and a value of 0 or less is a gap.

## Formulas
evaluate and sample take a formula of at most 200 characters: numbers, names, + - * / ^, unary minus, parentheses, the \
constants pi and e, sin cos tan asin acos atan sqrt abs ln log exp min max floor ceil round (log is base 10), rad() and \
deg() (angles are radians), and if(a < b, then, else) with one comparison (< <= > >= == !=). Names come from vars; sample \
also gives x. An error in the formula (an unknown name, a syntax error) comes back to you as a ui_error; a result that \
is not a number is a gap.`;

const numberOrBinding = { $ref: `${REF}DynamicNumber` };
const stringOrBinding = { $ref: `${REF}DynamicString` };

const document = {
  $schema: "https://json-schema.org/draft/2020-12/schema",
  $id: CHARTS_CATALOG_ID,
  catalogId: CHARTS_CATALOG_ID,
  protocolVersion: "1.0",
  title: "PiDroid Charts Catalog",
  description: "Charts that follow data-bound formulas: the Chart component and the evaluate and sample functions.",
  instructions: INSTRUCTIONS,
  components: {
    Chart: {
      type: "object",
      properties: {
        component: { const: "Chart" },
        kind: { type: "string", enum: KINDS, description: "The chart type." },
        series: {
          $ref: `${REF}DynamicValue`,
          description:
            "A list of {label, points}; points depend on kind (see Chart above). Use sample(...) for a formula's points.",
        },
        description: { ...stringOrBinding, description: "What the chart shows, in one sentence. Required." },
        xLabel: { ...stringOrBinding, description: "The x axis name." },
        yLabel: { ...stringOrBinding, description: "The y axis name." },
        xScale: { type: "string", enum: SCALES, default: "linear", description: "linear or log." },
        yScale: { type: "string", enum: SCALES, default: "linear", description: "linear or log." },
        yMin: { ...numberOrBinding, description: "Fixes the bottom of the y axis (the start of a gauge's scale)." },
        yMax: { ...numberOrBinding, description: "Fixes the top of the y axis (the end of a gauge's scale)." },
        height: { type: "number", description: "Height in pixels (80 to 600). Default 240." },
      },
      required: ["component", "kind", "series", "description"],
    },
  },
  functions: {
    evaluate: {
      type: "object",
      description:
        "The value of a formula, such as evaluate(\"a*sin(b)\", {a: $/a, b: $/b}). A result that is not a number is no value.",
      returnType: "number",
      properties: {
        "@call": { const: "evaluate" },
        args: {
          type: "object",
          properties: {
            expr: { type: "string", maxLength: 200, description: "The formula." },
            vars: {
              type: "object",
              additionalProperties: numberOrBinding,
              description: "The numbers the formula names, usually bound to the data model.",
            },
          },
          required: ["expr"],
          unevaluatedProperties: false,
        },
      },
      required: ["@call", "args"],
    },
    sample: {
      type: "object",
      description:
        "Points [[x, y], ...] of a formula in x, for count values of x from from to to. The points of a line, area, scatter or bar series.",
      returnType: "array",
      properties: {
        "@call": { const: "sample" },
        args: {
          type: "object",
          properties: {
            expr: { type: "string", maxLength: 200, description: "The formula in x." },
            vars: {
              type: "object",
              additionalProperties: numberOrBinding,
              description: "The other numbers the formula names (not x), usually bound to the data model.",
            },
            from: { type: "number", description: "The first x." },
            to: { type: "number", description: "The last x." },
            count: { type: "integer", minimum: 2, maximum: 500, description: "How many points, 2 to 500." },
          },
          required: ["expr", "from", "to", "count"],
          unevaluatedProperties: false,
        },
      },
      required: ["@call", "args"],
    },
  },
  $defs: {
    anyComponent: { oneOf: [{ $ref: "#/components/Chart" }], discriminator: { propertyName: "component" } },
    anyFunction: { oneOf: [{ $ref: "#/functions/evaluate" }, { $ref: "#/functions/sample" }] },
  },
};

/** The charts catalog's JSON document, as build.mjs writes it to `dist/a2ui-charts-catalog.json`. */
export function chartsDocument(): Record<string, unknown> {
  return structuredClone(document);
}

/** The charts catalog, loaded from its document. */
export function chartsCatalog(): CatalogConfig {
  return new CatalogConfig(new InMemoryCatalogProvider(chartsDocument()).load());
}
