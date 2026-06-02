import type { ComponentNode, DataBinding } from "../../ui/a2ui/protocol";
import { bind } from "../../ui/a2ui/protocol";

export { bind };
export type { DataBinding };

export interface FunctionCallExpr {
  call: string;
  args: Record<string, unknown>;
  returnType?: string;
}

export function call(
  name: string,
  args: Record<string, unknown>,
  returnType?: string,
): FunctionCallExpr {
  const expr: FunctionCallExpr = { call: name, args };
  if (returnType !== undefined) expr.returnType = returnType;
  return expr;
}

/** Format a date/timestamp using a Unicode TR35 CLDR pattern (e.g. "MMMM d, yyyy"). */
export function formatDate(value: string | DataBinding, format: string): FunctionCallExpr {
  return call("formatDate", { value, format });
}

/**
 * Interpolate `${/path}` placeholders in a template string using the surface
 * data model. The template arg name in the library is `value` (not `template`).
 * Example: formatString("Hello ${/name}!") renders "Hello Alice!" when
 * the data model has { "/name": "Alice" }.
 */
export function formatString(template: string): FunctionCallExpr {
  return call("formatString", { value: template });
}

/** Format a number with optional decimal places and thousands grouping. */
export function formatNumber(
  value: number | DataBinding,
  opts?: { decimals?: number; grouping?: boolean },
): FunctionCallExpr {
  return call("formatNumber", { value, ...(opts ?? {}) });
}

/** Format a number as a currency string (e.g. formatCurrency(bind("/price"), "USD")). */
export function formatCurrency(
  value: number | DataBinding,
  currency: string,
  opts?: { decimals?: number; grouping?: boolean },
): FunctionCallExpr {
  return call("formatCurrency", { value, currency, ...(opts ?? {}) });
}

/**
 * Select a plural form based on CLDR plural categories. `other` is required
 * as the fallback. English typically needs only `one` and `other`.
 */
export function pluralize(
  value: number | DataBinding,
  opts: { other: string; zero?: string; one?: string; two?: string; few?: string; many?: string },
): FunctionCallExpr {
  return call("pluralize", { value, ...opts });
}

// ─── Boolean logic ───────────────────────────────────────────────────────────

/** True when every value in the list is truthy. */
export function and(...values: unknown[]): FunctionCallExpr {
  return call("and", { values }, "boolean");
}

/** True when at least one value in the list is truthy. */
export function or(...values: unknown[]): FunctionCallExpr {
  return call("or", { values }, "boolean");
}

/** Logical negation. */
export function not(value: unknown): FunctionCallExpr {
  return call("not", { value }, "boolean");
}

// ─── Arithmetic ──────────────────────────────────────────────────────────────

export function add(a: number | DataBinding, b: number | DataBinding): FunctionCallExpr {
  return call("add", { a, b }, "number");
}

export function subtract(a: number | DataBinding, b: number | DataBinding): FunctionCallExpr {
  return call("subtract", { a, b }, "number");
}

export function multiply(a: number | DataBinding, b: number | DataBinding): FunctionCallExpr {
  return call("multiply", { a, b }, "number");
}

export function divide(a: number | DataBinding, b: number | DataBinding): FunctionCallExpr {
  return call("divide", { a, b }, "number");
}

// ─── Comparison ──────────────────────────────────────────────────────────────

export function equals(a: unknown, b: unknown): FunctionCallExpr {
  return call("equals", { a, b }, "boolean");
}

/** Registry name is "not_equals" (snake_case per basicCatalog convention). */
export function notEquals(a: unknown, b: unknown): FunctionCallExpr {
  return call("not_equals", { a, b }, "boolean");
}

export function greaterThan(a: number | DataBinding, b: number | DataBinding): FunctionCallExpr {
  return call("greater_than", { a, b }, "boolean");
}

export function lessThan(a: number | DataBinding, b: number | DataBinding): FunctionCallExpr {
  return call("less_than", { a, b }, "boolean");
}

// ─── String predicates ───────────────────────────────────────────────────────

export function contains(string: string | DataBinding, substring: string | DataBinding): FunctionCallExpr {
  return call("contains", { string, substring }, "boolean");
}

/** Registry name is "starts_with". */
export function startsWith(string: string | DataBinding, prefix: string | DataBinding): FunctionCallExpr {
  return call("starts_with", { string, prefix }, "boolean");
}

/** Registry name is "ends_with". */
export function endsWith(string: string | DataBinding, suffix: string | DataBinding): FunctionCallExpr {
  return call("ends_with", { string, suffix }, "boolean");
}

export interface TreeNode {
  component: string;
  props: Record<string, unknown>;
  children?: TreeNode[];
  list?: { path: string; itemTemplate: TreeNode };
  /**
   * When set, `flatten` emits the child id(s) under this prop name instead of
   * the default "children". Used for components whose A2UI API spec defines a
   * singular `child` prop (e.g. ButtonApi.child) rather than a `children` list.
   */
  childPropKey?: string;
}

type TextValue = string | DataBinding | FunctionCallExpr;

export function Text(value: TextValue, props: Record<string, unknown> = {}): TreeNode {
  return { component: "Text", props: { text: value, ...props } };
}

export function Row(opts: { children: TreeNode[]; props?: Record<string, unknown> }): TreeNode {
  return { component: "Row", props: { ...(opts.props ?? {}) }, children: opts.children };
}

export function Column(opts: { children: TreeNode[]; props?: Record<string, unknown> }): TreeNode {
  return { component: "Column", props: { ...(opts.props ?? {}) }, children: opts.children };
}

export type ButtonAction =
  | { event: { name: string; context?: Record<string, DataBinding | string | number | boolean> } }
  | { functionCall: { call: string; args: Record<string, unknown>; returnType?: string } };

export function Button(opts: {
  child: TreeNode;
  action: ButtonAction;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  if (!opts || opts.child === undefined) {
    throw new Error("[a2ui] Button requires an explicit `child` node (no label-to-Text synthesis).");
  }
  if (opts.action === undefined) {
    throw new Error("[a2ui] Button requires an explicit `action`.");
  }
  if ("event" in opts.action && !opts.action.event.name) {
    throw new Error("[a2ui] Button event action requires action.event.name (no default event name).");
  }
  return {
    component: "Button",
    props: {
      action: opts.action,
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
    children: [opts.child],
    // ButtonApi uses `child` (singular ComponentId) not `children` (ChildList).
    // flatten uses childPropKey to emit the child id under "child" not "children".
    childPropKey: "child",
  };
}

/**
 * Create a Button action that opens a URL locally — window.open(url, '_blank').
 * The worker does not receive a surface_action for this click.
 */
export function openUrl(url: string): ButtonAction {
  return { functionCall: { call: "openUrl", args: { url }, returnType: "void" } };
}

export function List(opts: { path: string; itemTemplate: TreeNode }): TreeNode {
  return { component: "__list__", props: {}, list: { path: opts.path, itemTemplate: opts.itemTemplate } };
}

// ─── Phase 2 display-catalog additions ────────────────────────────────────────

/**
 * Card: Container with a single child.
 * Wire shape: { component: "Card", child: "<childId>" } — singular string, not array.
 * Uses the same childPropKey mechanism as Button.
 */
export function Card(opts: { child: TreeNode; props?: Record<string, unknown> }): TreeNode {
  return {
    component: "Card",
    props: { ...(opts.props ?? {}) },
    children: [opts.child],
    // CardApi uses `child` (singular ComponentId) not `children` (ChildList).
    // flatten uses childPropKey to emit the child id under "child" not "children".
    childPropKey: "child",
  };
}

/**
 * Image: Renders an <img>.
 * `url` may be a literal URL/data-URI or a data binding.
 * `description` maps to the basicCatalog ImageApi `description` prop, which
 * becomes the HTML `alt` attribute. Do NOT pass `alt` — the upstream API
 * uses `description` for accessibility text.
 */
export function Image(opts: {
  url: string | DataBinding;
  /** Accessibility text — rendered as the HTML alt attribute via ImageApi. */
  description?: string;
  width?: string | number;
  height?: string | number;
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "Image",
    props: {
      url: opts.url,
      ...(opts.description !== undefined && { description: opts.description }),
      ...(opts.width !== undefined && { width: opts.width }),
      ...(opts.height !== undefined && { height: opts.height }),
      ...(opts.props ?? {}),
    },
  };
}

/**
 * Icon: Named icon glyph.
 * Uses Material Symbols Outlined font (requires font loaded in index.html).
 * `name` is a Material Symbols icon name (e.g. "check_circle", "schedule").
 */
export function Icon(opts: {
  name: string | DataBinding;
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "Icon",
    props: {
      name: opts.name,
      ...(opts.props ?? {}),
    },
  };
}

/** Divider: Visual separator. No required props; optional `axis` ("horizontal" | "vertical"). */
export function Divider(props?: Record<string, unknown>): TreeNode {
  return { component: "Divider", props: { ...(props ?? {}) } };
}

/**
 * ProgressBar builder. When imported alongside the React component of the same name,
 * use an alias: `import { ProgressBar as ProgressBarNode } from "./widgets/tree"`.
 * `value` is 0–1; A2UI resolves `{ path }` data bindings before calling the React component.
 */
export function ProgressBar(opts: {
  value: number | DataBinding;
  label?: string | DataBinding;
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "ProgressBar",
    props: {
      value: opts.value,
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.props ?? {}),
    },
  };
}

// ─── Phase 3 interactive input additions ──────────────────────────────────────

export interface FunctionCallCondition {
  call: string;
  args: Record<string, unknown>;
  returnType?: "boolean";
}

export type CheckCondition = boolean | DataBinding | FunctionCallCondition;

export interface CheckRule {
  condition: CheckCondition;
  message: string;
}

export function required(path: string): FunctionCallCondition {
  return {
    call: "required",
    args: { value: { path } },
    returnType: "boolean",
  };
}

export function CheckBox(opts: {
  label: string | DataBinding;
  value: boolean | DataBinding;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "CheckBox",
    props: {
      label: opts.label,
      value: opts.value,
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}

/** TextField: Single- or multi-line text input. label is required per A2UI schema. */
export function TextField(opts: {
  label: string;
  value?: string | DataBinding;
  variant?: "longText" | "number" | "shortText" | "obscured";
  placeholder?: string;
  validationRegexp?: string;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "TextField",
    props: {
      label: opts.label,
      ...(opts.value !== undefined && { value: opts.value }),
      ...(opts.variant !== undefined && { variant: opts.variant }),
      ...(opts.placeholder !== undefined && { placeholder: opts.placeholder }),
      ...(opts.validationRegexp !== undefined && { validationRegexp: opts.validationRegexp }),
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}

/** Shape of a single option in a ChoicePicker. */
export interface ChoiceOption {
  label: string;
  value: string;
}

/**
 * ChoicePicker: Single- or multi-select from a static list.
 * A2UI always uses string[] for value — mutuallyExclusive uses a single-element array.
 */
export function ChoicePicker(opts: {
  options: ChoiceOption[];
  value: string[] | DataBinding;
  variant: "mutuallyExclusive" | "multipleSelection";
  label?: string;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "ChoicePicker",
    props: {
      options: opts.options,
      value: opts.value,
      variant: opts.variant,
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}

/** DateTimeInput: Date and/or time picker. value is ISO-8601. */
export function DateTimeInput(opts: {
  value: string | DataBinding;
  enableDate?: boolean;
  enableTime?: boolean;
  label?: string;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "DateTimeInput",
    props: {
      value: opts.value,
      ...(opts.enableDate !== undefined && { enableDate: opts.enableDate }),
      ...(opts.enableTime !== undefined && { enableTime: opts.enableTime }),
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}

/**
 * Slider: Interactive numeric range input. max is REQUIRED per A2UI schema.
 * Unlike the display-only ProgressBar, a Slider is an input — drags fire
 * "$autoCommit" to the worker when autoCommit is enabled.
 */
export function Slider(opts: {
  value: number | DataBinding;
  max: number | DataBinding;
  min?: number;
  step?: number;
  label?: string;
  checks?: CheckRule[];
  props?: Record<string, unknown>;
}): TreeNode {
  return {
    component: "Slider",
    props: {
      value: opts.value,
      max: opts.max,
      ...(opts.min !== undefined && { min: opts.min }),
      ...(opts.step !== undefined && { step: opts.step }),
      ...(opts.label !== undefined && { label: opts.label }),
      ...(opts.checks !== undefined && { checks: opts.checks }),
      ...(opts.props ?? {}),
    },
  };
}

export function flatten(rootBuilder: TreeNode): ComponentNode[] {
  const out: ComponentNode[] = [];

  function visit(node: TreeNode, id: string): string {
    if (node.list) {
      throw new Error("[a2ui] List must be a child of a container, not a root or standalone node.");
    }
    const instance: ComponentNode = { id, component: node.component, ...node.props };

    if (node.children && node.children.length > 0) {
      if (node.children.length === 1 && node.children[0].list) {
        const { path, itemTemplate } = node.children[0].list!;
        const templateId = `${id}.tmpl`;
        visit(itemTemplate, templateId);
        (instance as Record<string, unknown>).children = { componentId: templateId, path };
      } else if (node.childPropKey) {
        // Components with a singular `child` prop (e.g. ButtonApi.child): emit the
        // first child id under the specified prop key as a plain string, not an array.
        const childId = visit(node.children[0]!, `${id}.0`);
        (instance as Record<string, unknown>)[node.childPropKey] = childId;
      } else {
        const childIds = node.children.map((c, i) => visit(c, `${id}.${i}`));
        (instance as Record<string, unknown>).children = childIds;
      }
    }
    out.push(instance);
    return id;
  }

  visit(rootBuilder, "root");
  return out;
}
