import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { Surface } from "../agent/widgets/surface";
import type { CustomMessageLite } from "../agent/widgets/widget";
import { FormWidget } from "../agent/widgets/form-widget";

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
}

export function sampleFormFactory(pi: ExtensionAPI): void {
  const piX = pi as unknown as PiDroidFormExt;

  // Register a renderer that builds a live FormWidget for every
  // display:true "form" message. The widget handles autoCommit updates
  // and delivers a snapshot to onSubmit when the user submits.
  piX.registerMessageRenderer("form", (_message, _surface) => {
    return new FormWidget({
      title: "Sample Form",
      onSubmit: (data) => {
        piX.sendMessage({
          customType: "form",
          content: `Form submitted: ${JSON.stringify(data)}`,
          display: false,
          details: data,
        });
      },
    });
  });

  piX.registerCommand("form", {
    description: "Display an interactive multi-input form",
    handler: async (_args: unknown) => {
      piX.sendMessage({
        customType: "form",
        content: "Form",
        display: true,
        details: {},
      });
    },
  });
}

export default sampleFormFactory;
