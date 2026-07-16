/**
 * Unit tests for the sample-form extension (A2UI surface-driven pattern).
 *
 * Regression coverage: history is replayed from scratch on every session
 * (re-)bind (materializeFromHistory + surface_reset), so without
 * reconstruction a previously-submitted form would reappear live and
 * resubmittable instead of read-only. reconstructForm reads the latest
 * display:false submission snapshot so the renderer can pass it back to
 * FormWidget as already-submitted.
 */
import { describe, it, expect, vi } from "vitest";
import { sampleFormFactory } from "../src/extensions-default/sample-form";
import { Surface } from "../src/agent/widgets/surface";

function buildPi() {
  const commands: Record<string, (args: unknown, ctx: unknown) => Promise<void>> = {};
  let rendererFactory: ((message: unknown, surface: unknown) => unknown) | null = null;

  const sendMessage = vi.fn();
  const pi = {
    registerCommand: vi.fn((name: string, def: { handler: typeof commands[string] }) => {
      commands[name] = def.handler;
    }),
    registerMessageRenderer: vi.fn(
      (
        _customType: string,
        factory: (message: unknown, surface: unknown) => unknown,
      ) => {
        rendererFactory = factory;
      },
    ),
    sendMessage,
    ui: {
      history: vi.fn(() => [] as unknown[]),
    },
  };

  return {
    pi,
    commands,
    getRendererFactory: () => rendererFactory,
    sendMessage,
  };
}

describe("sample-form (A2UI)", () => {
  it("registers /form slash command", () => {
    const { pi, commands } = buildPi();
    sampleFormFactory(pi as never);
    expect(commands["form"]).toBeDefined();
  });

  it("/form emits a display:true anchor message with a formId", async () => {
    const { pi, commands } = buildPi();
    sampleFormFactory(pi as never);
    await commands["form"]!(undefined, {});
    expect(pi.sendMessage).toHaveBeenCalledTimes(1);
    const msg = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls[0]![0] as {
      customType: string;
      display: boolean;
      details: { formId: string };
    };
    expect(msg.customType).toBe("form");
    expect(msg.display).toBe(true);
    expect(msg.details.formId).toMatch(/^form-\d+$/);
  });

  it("message renderer returns a FormWidget when history has no prior submission", () => {
    const { pi, getRendererFactory } = buildPi();
    sampleFormFactory(pi as never);

    const factory = getRendererFactory()!;
    const message = {
      entryId: "e1",
      customType: "form",
      display: true,
      content: "Form",
      details: { formId: "form-1" },
    };
    const surface = new Surface("surface-e1", () => {});
    const result = factory(message, surface) as { onAction?: unknown };
    expect(result).toBeDefined();
    expect(typeof (result as { onAction?: unknown }).onAction).toBe("function");
  });

  it("onSubmit persists a display:false snapshot keyed by formId with the submitted fields", () => {
    const { pi, getRendererFactory } = buildPi();
    sampleFormFactory(pi as never);

    const factory = getRendererFactory()!;
    const message = {
      entryId: "e1",
      customType: "form",
      display: true,
      content: "Form",
      details: { formId: "form-2" },
    };
    const surface = new Surface("surface-e1", () => {});
    const widget = factory(message, surface) as {
      render: (s: Surface) => void;
      onAction: (action: unknown) => void;
    };
    widget.render(surface);
    widget.onAction({
      name: "$autoCommit",
      surfaceId: "surface-e1",
      sourceComponentId: "c",
      timestamp: "t",
      context: { path: "/name", value: "Carol" },
    });
    widget.onAction({
      name: "submit",
      surfaceId: "surface-e1",
      sourceComponentId: "btn",
      timestamp: "t",
      context: {},
    });

    const persistCall = (pi.sendMessage as ReturnType<typeof vi.fn>).mock.calls.find(
      (call) => (call[0] as { display: boolean }).display === false,
    );
    expect(persistCall).toBeDefined();
    const persisted = persistCall![0] as { details: { formId: string; fields: Record<string, unknown> } };
    expect(persisted.details.formId).toBe("form-2");
    expect(persisted.details.fields["/name"]).toBe("Carol");
  });

  it("re-rendering after a submission snapshot exists in history reconstructs as already-submitted (no resubmission window)", () => {
    const { pi, getRendererFactory } = buildPi();

    const mockHistory: unknown[] = [
      {
        role: "custom",
        customType: "form",
        display: true,
        details: { formId: "form-3" },
      },
      {
        role: "custom",
        customType: "form",
        display: false,
        details: { formId: "form-3", fields: { "/name": "Dana", "/active": true } },
      },
    ];
    (pi.ui.history as ReturnType<typeof vi.fn>).mockReturnValue(mockHistory);

    sampleFormFactory(pi as never);
    const factory = getRendererFactory()!;
    const message = {
      entryId: "e-hist",
      customType: "form",
      display: true,
      content: "Form",
      details: { formId: "form-3" },
    };
    const ops: { deleteSurface?: unknown }[] = [];
    const surface = new Surface("surface-e-hist", (m) => ops.push(m as { deleteSurface?: unknown }));
    const widget = factory(message, surface) as { render: (s: Surface) => void };

    widget.render(surface);

    // Reconstructed as already-submitted: the surface must be (soft-)deleted
    // immediately on render, not left live and resubmittable.
    const deleted = ops.some((m) => m.deleteSurface !== undefined);
    expect(deleted).toBe(true);
  });

  it("falls back to a fresh, non-deleted form when history has only the anchor (not yet submitted)", () => {
    const { pi, getRendererFactory } = buildPi();

    const mockHistory: unknown[] = [
      {
        role: "custom",
        customType: "form",
        display: true,
        details: { formId: "form-4" },
      },
    ];
    (pi.ui.history as ReturnType<typeof vi.fn>).mockReturnValue(mockHistory);

    sampleFormFactory(pi as never);
    const factory = getRendererFactory()!;
    const message = {
      entryId: "e-anchor",
      customType: "form",
      display: true,
      content: "Form",
      details: { formId: "form-4" },
    };
    const ops: { deleteSurface?: unknown }[] = [];
    const surface = new Surface("surface-e-anchor", (m) => ops.push(m as { deleteSurface?: unknown }));
    const widget = factory(message, surface) as { render: (s: Surface) => void };

    widget.render(surface);

    const deleted = ops.some((m) => m.deleteSurface !== undefined);
    expect(deleted).toBe(false);
  });
});
