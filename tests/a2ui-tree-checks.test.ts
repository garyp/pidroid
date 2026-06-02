import { describe, it, expect } from "vitest";
import {
  CheckBox,
  TextField,
  ChoicePicker,
  DateTimeInput,
  Slider,
  required,
  flatten,
  bind,
} from "../src/agent/widgets/tree";
import type { CheckRule } from "../src/agent/widgets/tree";

describe("CheckRule type + checks prop", () => {
  const nameRequired: CheckRule = {
    condition: required("/name"),
    message: "Name is required",
  };

  describe("required() helper", () => {
    it("produces a FunctionCallCondition with call='required' and the given path", () => {
      const cond = required("/name");
      expect((cond as { call?: string }).call).toBe("required");
      expect((cond as { args?: { value?: unknown } }).args?.value).toEqual({ path: "/name" });
    });

    it("accepts DataBinding path (bind() output) as argument", () => {
      const cond = required("/email");
      expect((cond as { args?: { value?: unknown } }).args?.value).toEqual({ path: "/email" });
    });
  });

  describe("TextField.checks", () => {
    it("flattens checks array into the component node props", () => {
      const nodes = flatten(
        TextField({ label: "Name", value: bind("/name"), checks: [nameRequired] }),
      );
      const node = nodes[0] as { checks?: CheckRule[] };
      expect(Array.isArray(node.checks)).toBe(true);
      expect(node.checks).toHaveLength(1);
      expect(node.checks![0]).toEqual(nameRequired);
    });

    it("omits checks when not provided", () => {
      const nodes = flatten(TextField({ label: "Name", value: bind("/name") }));
      expect((nodes[0] as { checks?: unknown }).checks).toBeUndefined();
    });

    it("accepts a literal boolean condition", () => {
      const nodes = flatten(
        TextField({
          label: "x",
          value: "",
          checks: [{ condition: false, message: "always fails" }],
        }),
      );
      const node = nodes[0] as { checks?: CheckRule[] };
      expect(node.checks![0]!.condition).toBe(false);
    });

    it("accepts a DataBinding condition", () => {
      const nodes = flatten(
        TextField({
          label: "x",
          value: "",
          checks: [{ condition: bind("/isValid"), message: "invalid" }],
        }),
      );
      const node = nodes[0] as { checks?: CheckRule[] };
      expect(node.checks![0]!.condition).toEqual({ path: "/isValid" });
    });
  });

  describe("CheckBox.checks", () => {
    it("flattens checks array", () => {
      const nodes = flatten(
        CheckBox({ label: "Agree", value: bind("/agreed"), checks: [nameRequired] }),
      );
      const node = nodes[0] as { checks?: CheckRule[] };
      expect(node.checks).toHaveLength(1);
    });

    it("omits checks when not provided", () => {
      const nodes = flatten(CheckBox({ label: "x", value: false }));
      expect((nodes[0] as { checks?: unknown }).checks).toBeUndefined();
    });
  });

  describe("ChoicePicker.checks", () => {
    const opts = [{ label: "A", value: "a" }];
    it("flattens checks array", () => {
      const nodes = flatten(
        ChoicePicker({
          options: opts,
          value: bind("/choice"),
          variant: "mutuallyExclusive",
          checks: [nameRequired],
        }),
      );
      expect((nodes[0] as { checks?: unknown[] }).checks).toHaveLength(1);
    });
  });

  describe("DateTimeInput.checks", () => {
    it("flattens checks array", () => {
      const nodes = flatten(
        DateTimeInput({ value: bind("/date"), checks: [nameRequired] }),
      );
      expect((nodes[0] as { checks?: unknown[] }).checks).toHaveLength(1);
    });
  });

  describe("Slider.checks", () => {
    it("flattens checks array", () => {
      const nodes = flatten(
        Slider({ value: bind("/weight"), max: 100, checks: [nameRequired] }),
      );
      expect((nodes[0] as { checks?: unknown[] }).checks).toHaveLength(1);
    });
  });
});
