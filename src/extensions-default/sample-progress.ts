import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { Surface } from "../agent/widgets/surface";
import type { CustomMessageLite, Widget } from "../agent/widgets/widget";
import { ProgressWidget } from "../agent/widgets/progress-widget";
import { Column, Image } from "../agent/widgets/tree";
import type { A2uiActionMessage } from "../ui/a2ui/protocol";

// PiDroid augments ExtensionAPI with registerMessageRenderer (2-arg version)
// and pi.ui toolkit. Cast through unknown to avoid conflicting with the
// upstream 3-arg MessageRenderer<T> signature (which is TUI-specific).
interface PiDroidProgressExt {
  registerMessageRenderer(
    customType: string,
    factory: (message: CustomMessageLite, surface: Surface) => Widget,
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

export function sampleProgressFactory(pi: ExtensionAPI): void {
  const piX = pi as unknown as PiDroidProgressExt;

  // Closure-captured widget instance so the /progress command can drive it
  // after materialize() runs. Reset on each new /progress invocation.
  let currentWidget: ProgressWidget | null = null;

  // Register a renderer that builds a live ProgressWidget for every
  // display:true "progress" message.
  piX.registerMessageRenderer("progress", (_message: CustomMessageLite, _surface: Surface) => {
    const widget = new ProgressWidget({
      title: "Progress",
      iconName: "hourglass_empty",
    });
    currentWidget = widget;
    return widget;
  });

  piX.registerCommand("progress", {
    description: "Display an animated progress bar from 0% to 100%",
    handler: async (_args: unknown, _ctx: unknown) => {
      piX.sendMessage({
        customType: "progress",
        content: "",
        display: true,
      });

      // Yield one microtask tick so materialize() runs and sets currentWidget
      // via the renderer factory above before we start driving the widget.
      await Promise.resolve();

      // Drive the widget from 0→100% in 11 steps (0/10, 1/10, …, 10/10).
      // Access currentWidget through a getter to avoid TypeScript narrowing the
      // closure-captured variable to `null` from a prior assignment in the same scope.
      for (let step = 0; step <= 10; step++) {
        currentWidget?.advance(step / 10);
        if (step < 10) {
          await new Promise<void>((resolve) => setTimeout(resolve, 300));
        }
      }
    },
  });

  // TODO: Remove once Image e2e can be driven via a real extension command (not test scaffolding).
  // Register an imgtest renderer and command for the Image E2E test.
  piX.registerMessageRenderer("imgtest", (_message: CustomMessageLite, _surface: Surface): Widget => {
    // Minimal 1×1 SVG data URL used as the image source so no network request
    // is needed; data: URIs are unaffected by connect-src entirely.
    const svgDataUrl =
      "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='1' height='1'/%3E";

    return {
      render(s: Surface): void {
        const tree = Column({
          children: [
            Image({ url: svgDataUrl, description: "test" }),
          ],
        });
        s.create(tree, {});
      },
      onAction(_action: A2uiActionMessage): void {
        // imgtest widget is display-only; no interactions expected.
      },
    };
  });

  piX.registerCommand("imgtest", {
    description: "Render a test image surface (E2E test scaffolding)",
    handler: async (_args: unknown, _ctx: unknown) => {
      piX.sendMessage({
        customType: "imgtest",
        content: "",
        display: true,
      });
    },
  });
}

export default sampleProgressFactory;
