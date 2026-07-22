// @vitest-environment jsdom
/**
 * Unit tests for CustomMessage's hasSurface-gated A2UI rendering.
 *
 * When a custom entry's type has a registered widget factory, pi-rpc-server
 * sets hasSurface:true on the custom_entry_appended event and materializes a
 * surface. CustomMessage must then render the A2UI surface container instead
 * of the `[custom: type]` fallback tag.
 *
 * A2uiSurfaceContainer returns null until a surface_op has actually populated
 * the SurfaceStore for its surfaceId (see A2uiSurfaceContainer.tsx: `if
 * (!surface) return null;`). In this unit test no surface_op has been
 * dispatched, so the container itself renders nothing. The key behavior we
 * can assert without wiring the whole store is: hasSurface => the [custom]
 * fallback tag is NOT rendered (CustomMessage took the surface-container
 * branch instead of the fallback branch).
 */
import { describe, it, expect, afterEach } from "vitest";
import { render, cleanup } from "@testing-library/react";
import { CustomMessage } from "../src/ui/renderers/CustomMessage";

afterEach(cleanup);

describe("CustomMessage hasSurface", () => {
  it("does not render the [custom: type] fallback when hasSurface is true", () => {
    const { container } = render(
      <CustomMessage entryId="e1" type="cache_miss_notice" data={{}} hasSurface={true} />,
    );
    // The [custom] fallback tag must NOT be shown — CustomMessage took the
    // A2uiSurfaceContainer branch instead.
    expect(container.textContent).not.toMatch(/\[custom:/);
  });

  it("falls back to the [custom: type] tag when hasSurface is false", () => {
    const { container } = render(
      <CustomMessage entryId="e2" type="undo_checkpoint" data={{ action: "undo" }} hasSurface={false} />,
    );
    expect(container.textContent).toMatch(/\[custom: undo_checkpoint\]/);
  });

  it("falls back to the [custom: type] tag when hasSurface is omitted", () => {
    const { container } = render(
      <CustomMessage entryId="e3" type="redo_checkpoint" data={{ action: "redo" }} />,
    );
    expect(container.textContent).toMatch(/\[custom: redo_checkpoint\]/);
  });
});
