import { describe, it, expect } from "vitest";
import {
  Card, Image, Icon, Divider,
  ProgressBar as ProgressBarNode,  // disambiguated from React component
  Column, Text, bind, flatten,
} from "../src/agent/widgets/tree";

describe("Phase 2 tree builders", () => {
  describe("Card", () => {
    it("flattens to { component: 'Card', child: '<childId>' } (single id, not array)", () => {
      const nodes = flatten(Card({ child: Text("hello") }));
      const card = nodes.find((n) => n.id === "root");
      expect(card?.component).toBe("Card");
      // single child prop — not a children array:
      expect(typeof (card as { child?: unknown }).child).toBe("string");
      expect(Array.isArray((card as { children?: unknown }).children)).toBe(false);
    });

    it("registers the child node in the flat list", () => {
      const nodes = flatten(Card({ child: Text("inside") }));
      expect(nodes.some((n) => n.component === "Text")).toBe(true);
      expect(nodes).toHaveLength(2); // Card + Text
    });
  });

  describe("Image", () => {
    it("flattens to { component: 'Image', url, description }", () => {
      // NOTE: the A2UI Image prop is `url` (not `src`) and `description` (not `alt`).
      // basicCatalog ImageApi uses `description` for accessibility text → HTML alt.
      const nodes = flatten(Image({ url: "data:image/png;base64,abc", description: "test" }));
      expect(nodes[0].component).toBe("Image");
      expect((nodes[0] as { url?: string }).url).toBe("data:image/png;base64,abc");
      expect((nodes[0] as { description?: string }).description).toBe("test");
    });

    it("accepts a data binding for url", () => {
      const nodes = flatten(Image({ url: bind("/imageUrl") }));
      expect((nodes[0] as { url?: unknown }).url).toEqual({ path: "/imageUrl" });
    });
  });

  describe("Icon", () => {
    it("flattens to { component: 'Icon', name }", () => {
      const nodes = flatten(Icon({ name: "check_circle" }));
      expect(nodes[0].component).toBe("Icon");
      expect((nodes[0] as { name?: string }).name).toBe("check_circle");
    });

    it("accepts a data binding for name", () => {
      const nodes = flatten(Icon({ name: bind("/iconName") }));
      expect((nodes[0] as { name?: unknown }).name).toEqual({ path: "/iconName" });
    });
  });

  describe("Divider", () => {
    it("flattens to { component: 'Divider' } with no required props", () => {
      const nodes = flatten(Divider());
      expect(nodes[0].component).toBe("Divider");
    });

    it("accepts optional axis prop", () => {
      // NOTE: the A2UI Divider prop is `axis` (not `orientation`)
      const nodes = flatten(Divider({ axis: "horizontal" }));
      expect((nodes[0] as { axis?: string }).axis).toBe("horizontal");
    });
  });

  describe("ProgressBar builder (ProgressBarNode)", () => {
    it("flattens to { component: 'ProgressBar', value, label }", () => {
      const nodes = flatten(ProgressBarNode({ value: 0.5, label: "Loading" }));
      expect(nodes[0].component).toBe("ProgressBar");
      expect((nodes[0] as { value?: number }).value).toBe(0.5);
      expect((nodes[0] as { label?: string }).label).toBe("Loading");
    });

    it("accepts a data binding for value", () => {
      const nodes = flatten(ProgressBarNode({ value: bind("/progress") }));
      expect((nodes[0] as { value?: unknown }).value).toEqual({ path: "/progress" });
    });
  });

  describe("composition: Card with Column children including ProgressBar", () => {
    it("produces a flat list with ids rooted at 'root'", () => {
      const nodes = flatten(
        Card({
          child: Column({
            children: [
              Icon({ name: "schedule" }),
              Text("Working..."),
              Divider(),
              ProgressBarNode({ value: bind("/progress") }),
            ],
          }),
        }),
      );
      const ids = nodes.map((n) => n.id);
      expect(ids).toContain("root");       // Card
      expect(ids).toContain("root.0");     // Column (the Card's child)
      expect(nodes.find((n) => n.id === "root")!.component).toBe("Card");
      expect(nodes.find((n) => n.id === "root.0")!.component).toBe("Column");
      expect(nodes.some((n) => n.component === "ProgressBar")).toBe(true);
    });
  });
});
