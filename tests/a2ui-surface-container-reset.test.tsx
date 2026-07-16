// @vitest-environment jsdom
/**
 * Investigates a candidate bug from code review: A2uiSurfaceContainer's
 * processedCountRef is reset only when the memoized processor's identity
 * changes (keyed on surfaceId), with no dependency on surface_reset. If a
 * component instance survives a surface_reset without unmounting (same
 * surfaceId reused), does the stale processedCountRef cause new post-reset
 * messages to be silently skipped (messages.slice(staleCount) on a
 * freshly-shrunk array)?
 */
import { afterEach, describe, expect, it } from "vitest";
import { act, cleanup, render } from "@testing-library/react";

import { A2uiSurfaceContainer } from "../src/ui/renderers/A2uiSurfaceContainer";
import { surfaceStore } from "../src/ui/a2ui/surface-store";
import { setRpcClientForRenderers } from "../src/ui/renderers/rpc-client-holder";
import type { PiRpcClient } from "../src/pi-rpc/client";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import { Surface } from "../src/agent/widgets/surface";
import { Card, Column, Text } from "../src/agent/widgets/tree";

function fakeStoreClient() {
  let handler: ((e: PiRpcEvent) => void) | undefined;
  return {
    subscribe(h: (e: PiRpcEvent) => void) {
      handler = h;
      return () => {
        handler = undefined;
      };
    },
    emit(e: PiRpcEvent) {
      handler?.(e);
    },
  };
}

afterEach(() => {
  cleanup();
  surfaceStore.detach();
  setRpcClientForRenderers(null);
});

describe("A2uiSurfaceContainer surviving a surface_reset without unmounting", () => {
  it("still renders the re-materialized surface after reset, without needing a remount", async () => {
    const surfaceId = "surface-reset-survives";
    setRpcClientForRenderers({
      sendSurfaceAction: () => {},
      sendSurfaceError: () => {},
    } as unknown as PiRpcClient);

    const client = fakeStoreClient();
    surfaceStore.attach(client as unknown as Pick<PiRpcClient, "subscribe">);

    render(<A2uiSurfaceContainer surfaceId={surfaceId} />);

    // First materialization: 3 ops (createSurface, updateComponents, no data model).
    const surfaceA = new Surface(surfaceId, (message) =>
      act(() => client.emit({ type: "surface_op", surfaceId, message } as PiRpcEvent)),
    );
    surfaceA.create(Card({ child: Column({ children: [Text("before reset")] }) }), {});

    expect(document.body.textContent).toContain("before reset");

    // Simulate a session rebind: the worker sends surface_reset, then
    // re-materializes the SAME surfaceId from scratch — WITHOUT the React
    // component unmounting (this is the scenario under test).
    act(() => {
      client.emit({ type: "surface_reset" } as PiRpcEvent);
    });

    const surfaceB = new Surface(surfaceId, (message) =>
      act(() => client.emit({ type: "surface_op", surfaceId, message } as PiRpcEvent)),
    );
    surfaceB.create(Card({ child: Column({ children: [Text("after reset")] }) }), {});

    // If processedCountRef is stale (still pointing past the end of the
    // freshly-reset, shorter message array), this assertion fails: the
    // container would still show "before reset" (or nothing), because the
    // re-materialized ops were silently skipped by messages.slice(staleCount).
    expect(document.body.textContent).toContain("after reset");
    expect(document.body.textContent).not.toContain("before reset");
  });
});
