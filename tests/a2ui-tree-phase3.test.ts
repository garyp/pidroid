import { describe, it, expect } from "vitest";
import {
  CheckBox,
  TextField,
  ChoicePicker,
  DateTimeInput,
  Slider,
  Column,
  bind,
  flatten,
} from "../src/agent/widgets/tree";

describe("Phase 3 tree builders", () => {
  describe("CheckBox", () => {
    it("flattens to { component: 'CheckBox', label, value }", () => {
      const nodes = flatten(CheckBox({ label: "Done", value: false }));
      expect(nodes[0].component).toBe("CheckBox");
      expect((nodes[0] as Record<string, unknown>)["label"]).toBe("Done");
      expect((nodes[0] as Record<string, unknown>)["value"]).toBe(false);
    });

    it("accepts DataBinding for value", () => {
      const nodes = flatten(CheckBox({ label: "Done", value: bind("/done") }));
      expect((nodes[0] as Record<string, unknown>)["value"]).toEqual({ path: "/done" });
    });

    it("accepts DataBinding for label", () => {
      const nodes = flatten(CheckBox({ label: bind("/labelText"), value: bind("/done") }));
      expect((nodes[0] as Record<string, unknown>)["label"]).toEqual({ path: "/labelText" });
    });
  });

  describe("TextField", () => {
    it("flattens to { component: 'TextField', label, value }", () => {
      const nodes = flatten(TextField({ label: "Name", value: "" }));
      expect(nodes[0].component).toBe("TextField");
      expect((nodes[0] as Record<string, unknown>)["label"]).toBe("Name");
    });

    it("includes optional props when provided", () => {
      const nodes = flatten(
        TextField({ label: "Name", value: bind("/name"), variant: "shortText", placeholder: "Enter name" }),
      );
      expect((nodes[0] as Record<string, unknown>)["variant"]).toBe("shortText");
      expect((nodes[0] as Record<string, unknown>)["placeholder"]).toBe("Enter name");
    });

    it("omits optional props when not provided", () => {
      const nodes = flatten(TextField({ label: "Name" }));
      expect((nodes[0] as Record<string, unknown>)["variant"]).toBeUndefined();
      expect((nodes[0] as Record<string, unknown>)["value"]).toBeUndefined();
    });
  });

  describe("ChoicePicker", () => {
    const options = [
      { label: "Low", value: "low" },
      { label: "High", value: "high" },
    ];

    it("flattens to { component: 'ChoicePicker', options, value, variant }", () => {
      const nodes = flatten(
        ChoicePicker({ options, value: ["low"], variant: "mutuallyExclusive" }),
      );
      expect(nodes[0].component).toBe("ChoicePicker");
      expect((nodes[0] as Record<string, unknown>)["variant"]).toBe("mutuallyExclusive");
      expect((nodes[0] as Record<string, unknown>)["options"]).toEqual(options);
    });

    it("accepts DataBinding for value", () => {
      const nodes = flatten(
        ChoicePicker({ options, value: bind("/priority"), variant: "mutuallyExclusive" }),
      );
      expect((nodes[0] as Record<string, unknown>)["value"]).toEqual({ path: "/priority" });
    });

    it("accepts multipleSelection variant", () => {
      const nodes = flatten(
        ChoicePicker({ options, value: bind("/tags"), variant: "multipleSelection" }),
      );
      expect((nodes[0] as Record<string, unknown>)["variant"]).toBe("multipleSelection");
    });
  });

  describe("DateTimeInput", () => {
    it("flattens to { component: 'DateTimeInput', value }", () => {
      const nodes = flatten(DateTimeInput({ value: "2026-06-01T00:00:00Z" }));
      expect(nodes[0].component).toBe("DateTimeInput");
      expect((nodes[0] as Record<string, unknown>)["value"]).toBe("2026-06-01T00:00:00Z");
    });

    it("accepts DataBinding for value", () => {
      const nodes = flatten(DateTimeInput({ value: bind("/date") }));
      expect((nodes[0] as Record<string, unknown>)["value"]).toEqual({ path: "/date" });
    });

    it("includes enableDate and enableTime when provided", () => {
      const nodes = flatten(DateTimeInput({ value: bind("/date"), enableDate: true, enableTime: false }));
      expect((nodes[0] as Record<string, unknown>)["enableDate"]).toBe(true);
      expect((nodes[0] as Record<string, unknown>)["enableTime"]).toBe(false);
    });

    it("omits enableDate/enableTime when not provided", () => {
      const nodes = flatten(DateTimeInput({ value: "" }));
      expect((nodes[0] as Record<string, unknown>)["enableDate"]).toBeUndefined();
    });
  });

  describe("Slider", () => {
    it("flattens to { component: 'Slider', value, max }", () => {
      const nodes = flatten(Slider({ value: 50, max: 100 }));
      expect(nodes[0].component).toBe("Slider");
      expect((nodes[0] as Record<string, unknown>)["value"]).toBe(50);
      expect((nodes[0] as Record<string, unknown>)["max"]).toBe(100);
    });

    it("accepts DataBinding for value", () => {
      const nodes = flatten(Slider({ value: bind("/weight"), max: 100 }));
      expect((nodes[0] as Record<string, unknown>)["value"]).toEqual({ path: "/weight" });
    });

    it("includes min and step when provided", () => {
      const nodes = flatten(Slider({ value: 50, max: 100, min: 0, step: 5 }));
      expect((nodes[0] as Record<string, unknown>)["min"]).toBe(0);
      expect((nodes[0] as Record<string, unknown>)["step"]).toBe(5);
    });

    it("omits min/step when not provided", () => {
      const nodes = flatten(Slider({ value: 50, max: 100 }));
      expect((nodes[0] as Record<string, unknown>)["min"]).toBeUndefined();
      expect((nodes[0] as Record<string, unknown>)["step"]).toBeUndefined();
    });
  });

  describe("composition: Column of mixed inputs", () => {
    it("produces a flat list with Column as root", () => {
      const options = [{ label: "A", value: "a" }];
      const nodes = flatten(
        Column({
          children: [
            TextField({ label: "Name" }),
            CheckBox({ label: "Active", value: bind("/active") }),
            ChoicePicker({ options, value: bind("/choice"), variant: "mutuallyExclusive" }),
            Slider({ value: bind("/weight"), max: 100 }),
          ],
        }),
      );
      expect(nodes.find((n) => n.id === "root")?.component).toBe("Column");
      expect(nodes.some((n) => n.component === "TextField")).toBe(true);
      expect(nodes.some((n) => n.component === "CheckBox")).toBe(true);
      expect(nodes.some((n) => n.component === "ChoicePicker")).toBe(true);
      expect(nodes.some((n) => n.component === "Slider")).toBe(true);
    });
  });
});
