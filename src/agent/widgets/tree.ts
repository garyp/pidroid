import type { ComponentNode, DataBinding } from "../../ui/a2ui/protocol";
import { bind } from "../../ui/a2ui/protocol";

export { bind };
export type { DataBinding };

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

type TextValue = string | DataBinding;

export function Text(value: TextValue, props: Record<string, unknown> = {}): TreeNode {
  return { component: "Text", props: { text: value, ...props } };
}

export function Row(opts: { children: TreeNode[]; props?: Record<string, unknown> }): TreeNode {
  return { component: "Row", props: { ...(opts.props ?? {}) }, children: opts.children };
}

export function Column(opts: { children: TreeNode[]; props?: Record<string, unknown> }): TreeNode {
  return { component: "Column", props: { ...(opts.props ?? {}) }, children: opts.children };
}

export interface ButtonAction {
  event: { name: string; context?: Record<string, DataBinding | string | number | boolean> };
}

export function Button(opts: {
  child: TreeNode;
  action: ButtonAction;
  props?: Record<string, unknown>;
}): TreeNode {
  if (!opts || opts.child === undefined) {
    throw new Error("[a2ui] Button requires an explicit `child` node (no label-to-Text synthesis).");
  }
  if (opts.action === undefined || opts.action.event === undefined || !opts.action.event.name) {
    throw new Error("[a2ui] Button requires an explicit `action` with event.name (no default action).");
  }
  return {
    component: "Button",
    props: { action: opts.action, ...(opts.props ?? {}) },
    children: [opts.child],
    // ButtonApi uses `child` (singular ComponentId) not `children` (ChildList).
    // flatten uses childPropKey to emit the child id under "child" not "children".
    childPropKey: "child",
  };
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
