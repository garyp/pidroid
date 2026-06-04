import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { A2uiActionMessage } from "../ui/a2ui/protocol";
import type { Surface } from "../agent/widgets/surface";
import type { WidgetFactory, OverlayFactory, SlotWidget, Theme } from "../agent/widgets/slot-runtime";
import { Column, Text, Button } from "../agent/widgets/tree";
import { CardWidget } from "../agent/widgets/card-widget";

interface PiDroidSlotExt {
  registerCommand(
    name: string,
    def: { description: string; handler: (args: unknown, ctx: PiDroidSlotCtx) => Promise<void> },
  ): void;
}

interface PiDroidSlotCtx {
  ui: {
    setWidget(
      key: string,
      factory: WidgetFactory | undefined,
      options?: { position?: "aboveEditor" | "belowEditor" | "sidebar" },
    ): void;
    setHeader(factory: WidgetFactory | undefined): void;
    setFooter(factory: WidgetFactory | undefined): void;
    custom<T>(
      factory: OverlayFactory<T>,
      options?: {
        overlay?: boolean;
        overlayOptions?: { width?: string | number; maxHeight?: string | number };
      },
    ): Promise<T>;
  };
}

function makeCounterFactory(label: string): WidgetFactory {
  return (surface: Surface): SlotWidget => {
    let count = 0;

    const buildTree = () =>
      Column({
        children: [
          Text(`${label}: ${count}`),
          Button({
            child: Text("+1"),
            action: { event: { name: "inc" } },
          }),
        ],
      });

    surface.create(buildTree(), { "/count": count });

    return {
      onAction(action: A2uiActionMessage) {
        if (action.name === "inc") {
          count++;
          surface.setData("/count", count);
          surface.setComponents(buildTree());
        }
      },
    };
  };
}

/** Sidebar factory: shows a theme-aware counter. Demonstrates that factories
 *  receive the real app colorScheme as of the moment they are called. */
function makeSidebarFactory(): WidgetFactory {
  return (surface: Surface, theme: Theme): SlotWidget => {
    let count = 0;
    const buildTree = () =>
      Column({
        children: [
          Text(`Sidebar (${theme.colorScheme})`, { variant: "h4" }),
          Text(`Count: ${count}`),
          Button({ child: Text("Increment"), action: { event: { name: "inc" } } }),
        ],
      });
    surface.create(buildTree(), { "/count": count });
    return {
      onAction(action: A2uiActionMessage) {
        if (action.name === "inc") {
          count++;
          surface.setData("/count", count);
          surface.setComponents(buildTree());
        }
      },
    };
  };
}

export function sampleSlotWidgetFactory(pi: ExtensionAPI): void {
  const piX = pi as unknown as PiDroidSlotExt;

  piX.registerCommand("slot-demo", {
    description: "Demo slot widget: /slot-demo [above|below|header|footer|sidebar|card|clear]",
    handler: async (args: unknown, ctx: PiDroidSlotCtx) => {
      const arg = typeof args === "string" ? args.trim() : "";

      if (arg === "above" || arg === "") {
        ctx.ui.setWidget("demo", makeCounterFactory("Above"), { position: "aboveEditor" });
      } else if (arg === "below") {
        ctx.ui.setWidget("demo", makeCounterFactory("Below"), { position: "belowEditor" });
      } else if (arg === "header") {
        ctx.ui.setHeader(makeCounterFactory("Header"));
      } else if (arg === "footer") {
        ctx.ui.setFooter(makeCounterFactory("Footer"));
      } else if (arg === "sidebar") {
        ctx.ui.setWidget("sidebar-demo", makeSidebarFactory(), { position: "sidebar" });
      } else if (arg === "card") {
        // Demo: instantiate CardWidget directly — not exposed on pi.widgets.
        const widget = new CardWidget({
          title: "PhaseCard",
          body: "Rendered via CardWidget — no tree building required.",
          actions: [{ label: "Dismiss", event: "dismiss" }],
          onAction: (event) => {
            if (event === "dismiss") {
              ctx.ui.setWidget("card-demo", undefined, { position: "aboveEditor" });
            }
          },
        });
        ctx.ui.setWidget("card-demo", (surface: Surface) => {
          widget.render(surface);
          return widget;
        }, { position: "aboveEditor" });
      } else if (arg === "clear") {
        ctx.ui.setWidget("demo", undefined);
        ctx.ui.setWidget("sidebar-demo", undefined, { position: "sidebar" });
        ctx.ui.setWidget("card-demo", undefined);
        ctx.ui.setHeader(undefined);
        ctx.ui.setFooter(undefined);
      }
    },
  });

  piX.registerCommand("set-sidebar", {
    description: "Demo sidebar slot widget (narrow viewport toggle)",
    handler: async (_args: unknown, ctx: PiDroidSlotCtx) => {
      ctx.ui.setWidget("sidebar-main", makeCounterFactory("Sidebar"), { position: "sidebar" });
    },
  });

  piX.registerCommand("overlay-demo", {
    description: "Demo overlay: shows a modal with Confirm / Cancel buttons",
    handler: async (_args: unknown, ctx: PiDroidSlotCtx) => {
      const result = await ctx.ui.custom<"confirmed" | "cancelled">(
        (surface: Surface, _theme, done): SlotWidget => {
          surface.create(
            Column({
              children: [
                Text("Are you sure?"),
                Button({ child: Text("Confirm"), action: { event: { name: "confirm" } } }),
                Button({ child: Text("Cancel"), action: { event: { name: "cancel" } } }),
              ],
            }),
            {},
          );
          return {
            onAction(action: A2uiActionMessage) {
              if (action.name === "confirm") done("confirmed");
              else if (action.name === "cancel") done("cancelled");
            },
          };
        },
        { overlay: true },
      );
      console.log(`[overlay-demo] result: ${result}`);
    },
  });

  piX.registerCommand("overlay-wide", {
    description: "Demo overlay with custom width (600px) via OverlayOptions",
    handler: async (_args: unknown, ctx: PiDroidSlotCtx) => {
      const result = await ctx.ui.custom<"confirmed" | "cancelled">(
        (surface: Surface, _theme, done): SlotWidget => {
          surface.create(
            Column({
              children: [
                Text("Wide overlay (600px)"),
                Button({ child: Text("Confirm"), action: { event: { name: "confirm" } } }),
                Button({ child: Text("Cancel"), action: { event: { name: "cancel" } } }),
              ],
            }),
            {},
          );
          return {
            onAction(action: A2uiActionMessage) {
              if (action.name === "confirm") done("confirmed");
              else if (action.name === "cancel") done("cancelled");
            },
          };
        },
        { overlay: true, overlayOptions: { width: "600px" } },
      );
      console.log(`[overlay-wide] result: ${result}`);
    },
  });

  piX.registerCommand("overlay-default", {
    description: "Demo overlay using default OverlayOptions dimensions",
    handler: async (_args: unknown, ctx: PiDroidSlotCtx) => {
      const result = await ctx.ui.custom<"confirmed" | "cancelled">(
        (surface: Surface, _theme, done): SlotWidget => {
          surface.create(
            Column({
              children: [
                Text("Default overlay"),
                Button({ child: Text("Confirm"), action: { event: { name: "confirm" } } }),
                Button({ child: Text("Cancel"), action: { event: { name: "cancel" } } }),
              ],
            }),
            {},
          );
          return {
            onAction(action: A2uiActionMessage) {
              if (action.name === "confirm") done("confirmed");
              else if (action.name === "cancel") done("cancelled");
            },
          };
        },
      );
      console.log(`[overlay-default] result: ${result}`);
    },
  });
}

export default sampleSlotWidgetFactory;
