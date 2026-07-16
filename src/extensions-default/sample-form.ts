import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { Surface } from "../agent/widgets/surface";
import type { CustomMessageLite } from "../agent/widgets/widget";
import { FormWidget } from "../agent/widgets/form-widget";
import { reconstructForm } from "../agent/widgets/form/reconstruct";

interface FormMessageDetails {
  formId?: string;
}

// PiDroid augments ExtensionAPI with registerMessageRenderer (2-arg version)
// and pi.ui toolkit. Cast through unknown to avoid conflicting with the
// upstream 3-arg MessageRenderer<T> signature (which is TUI-specific).
interface PiDroidFormExt {
  registerMessageRenderer(
    customType: string,
    factory: (message: CustomMessageLite, surface: Surface) => FormWidget,
  ): void;
  registerCommand(
    name: string,
    def: { description: string; handler: (args: unknown, ctx: unknown) => Promise<void> },
  ): void;
  sendMessage(message: {
    customType: string;
    content: string;
    display: boolean;
    details?: unknown;
  }): void;
  ui: {
    history: () => unknown[];
  };
}

export function sampleFormFactory(pi: ExtensionAPI): void {
  const piX = pi as unknown as PiDroidFormExt;

  // Register a renderer that builds a live FormWidget for every
  // display:true "form" message. The widget handles autoCommit updates
  // and delivers a snapshot to onSubmit when the user submits.
  //
  // reconstructForm prefers the most recent display:false submission
  // snapshot so that a form already submitted in a prior session bind
  // re-renders read-only (shielded) instead of live and resubmittable —
  // history is replayed from scratch on every session (re-)bind, so
  // without this the form would otherwise reappear fully interactive.
  piX.registerMessageRenderer("form", (message, _surface) => {
    const details = (message.details as FormMessageDetails | null) ?? {};
    const formId = details.formId ?? "";
    const submittedFields = formId ? reconstructForm(piX.ui.history(), formId) : undefined;
    return new FormWidget({
      title: "Sample Form",
      initialData: submittedFields,
      submitted: submittedFields !== undefined,
      onSubmit: (data) => {
        piX.sendMessage({
          customType: "form",
          content: `Form submitted: ${JSON.stringify(data)}`,
          display: false,
          details: { formId, fields: data },
        });
      },
    });
  });

  piX.registerCommand("form", {
    description: "Display an interactive multi-input form",
    handler: async (_args: unknown) => {
      const formId = `form-${Date.now()}`;
      piX.sendMessage({
        customType: "form",
        content: "Form",
        display: true,
        details: { formId },
      });
    },
  });
}

export default sampleFormFactory;
