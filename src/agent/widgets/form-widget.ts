import type { A2uiActionMessage } from "../../ui/a2ui/protocol";
import type { Widget } from "./widget";
import { Surface } from "./surface";
import { Card, Column, Row, Text, CheckBox, TextField, ChoicePicker, DateTimeInput, Slider, Button, bind, required } from "./tree";

export interface FormWidgetInit {
  title: string;
  onSubmit?: (data: Record<string, unknown>) => void;
  /** Field values to seed instead of the built-in defaults (e.g. reconstructed
   *  from a prior submission's persisted snapshot). Missing keys fall back to
   *  the built-in defaults. */
  initialData?: Record<string, unknown>;
  /** True when `initialData` reflects a submission from a prior session bind.
   *  Renders read-only (soft-deleted) immediately instead of re-triggering
   *  onSubmit or allowing a second submission of the same form. */
  submitted?: boolean;
}

export class FormWidget implements Widget {
  private surface: Surface | undefined;

  constructor(private readonly init: FormWidgetInit) {}

  render(surface: Surface): void {
    this.surface = surface;

    const tree = Card({
      child: Column({
        children: [
          Text(this.init.title, { variant: "h3" }),
          TextField({
            value: bind("/name"),
            label: "Name",
            checks: [{ condition: required("/name"), message: "Name is required" }],
          }),
          CheckBox({ label: "Active", value: bind("/active") }),
          ChoicePicker({
            label: "Priority",
            options: [
              { label: "Low", value: "low" },
              { label: "Medium", value: "medium" },
              { label: "High", value: "high" },
            ],
            value: bind("/priority"),
            variant: "mutuallyExclusive",
          }),
          DateTimeInput({ value: bind("/date"), enableDate: true, enableTime: false }),
          Slider({ label: "Weight (0–100)", value: bind("/weight"), min: 0, max: 100, step: 1 }),
          Row({
            children: [
              Button({
                child: Text("Submit"),
                action: { event: { name: "submit" } },
                // TextField checks above show inline validation; button-level checks
                // here actually gate the submit action. Both layers are required.
                checks: [{ condition: required("/name"), message: "Name is required" }],
              }),
            ],
          }),
        ],
      }),
    });

    surface.create(
      tree,
      {
        "/name": "",
        "/active": false,
        "/priority": ["low"],
        "/date": "",
        "/weight": 50,
        ...this.init.initialData,
      },
      { autoCommit: true },
    );

    if (this.init.submitted) {
      // Re-materializing a previously-submitted form: reflect the shielded,
      // read-only end state directly instead of leaving a live, resubmittable
      // form on screen. Deliberately bypasses onSubmit — this isn't a new
      // submission, just restoring the prior one's outcome.
      this.surface.delete();
    }
  }

  onAction(action: A2uiActionMessage): void {
    if (action.name === "$autoCommit") {
      const { path, value } = action.context as { path: string; value: unknown };
      this.surface?.setData(path, value);
      return;
    }
    if (action.name === "submit") {
      this.init.onSubmit?.(this.surface?.snapshot() ?? {});
      this.surface?.delete();
    }
  }
}
