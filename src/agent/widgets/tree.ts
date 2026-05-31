import type { ComponentNode, DataBinding } from "../../ui/a2ui/protocol";
import { bind } from "../../ui/a2ui/protocol";

export { bind };
export type { DataBinding };

export interface TreeNode {
  component: string;
  props: Record<string, unknown>;
  children?: TreeNode[];
  list?: { path: string; itemTemplate: TreeNode };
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
  };
}

export function List(opts: { path: string; itemTemplate: TreeNode }): TreeNode {
  return { component: "__list__", props: {}, list: { path: opts.path, itemTemplate: opts.itemTemplate } };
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
