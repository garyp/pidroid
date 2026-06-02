import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { Surface } from "../agent/widgets/surface";
import type { Widget, CustomMessageLite } from "../agent/widgets/widget";
import type { A2uiActionMessage } from "../ui/a2ui/protocol";
import {
  Button,
  Card,
  Column,
  Divider,
  Row,
  Text,
  bind,
  formatNumber,
  openUrl,
} from "../agent/widgets/tree";

interface PiDroidFormattingExt {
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

class FormattingWidget implements Widget {
  render(surface: Surface): void {
    const tree = Card({
      child: Column({
        children: [
          Text("Data Formatting Demo", { variant: "h3" }),
          Divider(),
          Text(formatNumber(bind("/count"), { grouping: true })),
          Row({
            children: [
              Button({
                child: Text("Open A2UI Docs"),
                action: openUrl("https://a2ui.org"),
              }),
            ],
          }),
        ],
      }),
    });

    surface.create(tree, { "/count": 1234 });
  }

  // openUrl is handled locally by the renderer; this method is required by the
  // Widget interface but will never be called for the openUrl button.
  onAction(_action: A2uiActionMessage): void {}
}

export function sampleFormattingFactory(pi: ExtensionAPI): void {
  const piX = pi as unknown as PiDroidFormattingExt;

  piX.registerMessageRenderer("formatting", (_message, _surface) => {
    return new FormattingWidget();
  });

  piX.registerCommand("format", {
    description: "Show a data formatting demo surface (Phase 5)",
    handler: async (_args: unknown) => {
      piX.sendMessage({
        customType: "formatting",
        content: "Formatting Demo",
        display: true,
        details: {},
      });
    },
  });
}

export default sampleFormattingFactory;
