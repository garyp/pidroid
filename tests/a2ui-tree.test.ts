import { describe, it, expect } from "vitest";
import { Text, Row, Column, Button, List, bind, flatten } from "../src/agent/widgets/tree";

describe("tree builders", () => {
  it("Button requires an explicit child and action", () => {
    // @ts-expect-error missing action
    expect(() => Button({ child: Text("Hi") })).toThrow(/action/i);
    // @ts-expect-error missing child
    expect(() => Button({ action: { event: { name: "x" } } })).toThrow(/child/i);
  });

  it("flatten assigns root id 'root' and emits a flat instance list", () => {
    const nodes = flatten(Column({ children: [Text("A"), Text("B")] }));
    const root = nodes.find((n) => n.id === "root");
    expect(root).toBeDefined();
    expect(root!.component).toBe("Column");
    // flat instances: discriminator + props are siblings, never wrapped
    expect(nodes.every((n) => typeof n.component === "string")).toBe(true);
    // Column.children references child ids, not nested objects
    expect(Array.isArray((root as { children?: unknown }).children)).toBe(true);
  });

  it("List flattens to a ChildList template { componentId, path }", () => {
    const nodes = flatten(
      Column({
        children: [List({ path: "/items", itemTemplate: Row({ children: [Text(bind("label"))] }) })],
      }),
    );
    // The Column's children is the template object when its sole child is a List.
    const hasTemplate = nodes.some(
      (n) =>
        (n as { children?: { path?: string } }).children &&
        (n as { children?: { path?: string } }).children!.path === "/items",
    );
    expect(hasTemplate).toBe(true);
  });

  it("Button emits a singular child prop (not children array)", () => {
    const nodes = flatten(Button({
      child: Text("Label"),
      action: { event: { name: "click" } },
    }));
    const button = nodes.find(n => n.component === "Button");
    expect(button).toBeDefined();
    expect((button as Record<string, unknown>).child).toBeDefined();
    expect((button as Record<string, unknown>).children).toBeUndefined();
  });

  it("bind produces a JSON-Pointer data binding", () => {
    expect(bind("/x")).toEqual({ path: "/x" });
    expect(bind("label")).toEqual({ path: "label" });
  });
});
