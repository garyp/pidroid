// @vitest-environment jsdom
/**
 * Tests for CustomMessage renderer registry and A2uiSurfaceContainer routing.
 * The legacy <Checklist> component (Checklist.tsx) has been removed; all
 * "checklist" customType messages are now routed through A2uiSurfaceContainer.
 */
import { describe, it, expect } from "vitest";
import { render } from "@testing-library/react";
import { setRpcClientForRenderers } from "../src/ui/renderers/rpc-client-holder";

import { CustomMessage } from "../src/ui/renderers/CustomMessage";
import { registerMessageRenderer } from "../src/ui/message-renderer-registry";

describe("CustomMessage + renderer registry: entryId plumbing", () => {
  it("passes the chat entry's id as the second arg to registered renderers", () => {
    const captured: { data: unknown; entryId: string }[] = [];
    registerMessageRenderer("test-cap", (data, entryId) => {
      captured.push({ data, entryId });
      return <span>ok</span>;
    });
    render(<CustomMessage entryId="entry-abc" type="test-cap" data={{ x: 1 }} />);
    expect(captured).toHaveLength(1);
    expect(captured[0]).toEqual({ data: { x: 1 }, entryId: "entry-abc" });
  });
});

describe("CustomMessage + A2uiSurfaceContainer (registered) integration", () => {
  // Task 7: the "checklist" custom type is now routed to A2uiSurfaceContainer.
  // React no longer knows what a checklist is — rendering is driven by surface_op
  // events from the worker via SurfaceStore. Without any surface_op events the
  // container renders nothing (returns null), which is the correct unit-test
  // behaviour (full interactivity is covered by the E2E suite).
  it("checklist type routes to A2uiSurfaceContainer via hasSurface and renders nothing without surface ops", () => {
    setRpcClientForRenderers(null);
    const { container } = render(
      <CustomMessage
        entryId="entry-xyz"
        type="checklist"
        data={{ items: [{ id: 1, label: "a", done: false }], listId: "list-1" }}
        hasSurface={true}
      />,
    );
    // hasSurface routes to A2uiSurfaceContainer, which renders nothing until a
    // surface_op populates the store — so no checkbox, and no [custom] fallback.
    expect(container.querySelector('input[type="checkbox"]')).toBeNull();
    expect(container.textContent).not.toMatch(/\[custom:/);
  });
});
