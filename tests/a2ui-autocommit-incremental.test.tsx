// @vitest-environment jsdom
/**
 * Regression test for the nightly Android flake in a2ui-phase3 SC3
 * ("TextField autoCommit round-trip"): user input never produced a
 * $autoCommit op because the autoCommit subscription was never wired up.
 *
 * Root cause: A2uiSurfaceContainer derived the surface's bound data paths once,
 * memoised on [autoCommit, surfaceId]. `autoCommit` flips true the moment the
 * createSurface message is processed, but the updateDataModel messages that
 * carry the bound paths can land in a LATER store flush (on Android the Wry
 * MessagePort delivers worker→main surface_op events in separate tasks, so React
 * renders incrementally). When that happened, getDataPaths() was still empty at
 * the render where autoCommit became true, the empty array was frozen forever,
 * and the subscription effect permanently early-returned. Typing into the field
 * then never fired $autoCommit. Playwright/in-process batched all messages into
 * one render, so it never reproduced there — only the real device flaked.
 *
 * This test reproduces the split delivery deterministically by feeding each wire
 * message to the store in its own React act() flush, then asserts that editing
 * the field still produces a $autoCommit action.
 */
import { afterEach, describe, expect, it } from "vitest";
import { act, cleanup, fireEvent, render } from "@testing-library/react";

import { A2uiSurfaceContainer } from "../src/ui/renderers/A2uiSurfaceContainer";
import { surfaceStore } from "../src/ui/a2ui/surface-store";
import { setRpcClientForRenderers } from "../src/ui/renderers/rpc-client-holder";
import type { PiRpcClient } from "../src/pi-rpc/client";
import type { PiRpcEvent } from "../src/pi-rpc/types";
import type { A2uiActionMessage } from "../src/ui/a2ui/protocol";
import { Surface } from "../src/agent/widgets/surface";
import { Card, Column, TextField, bind } from "../src/agent/widgets/tree";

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

describe("A2uiSurfaceContainer autoCommit with incremental surface_op delivery", () => {
  it("wires the autoCommit subscription even when updateDataModel arrives in a later flush", async () => {
    const surfaceId = "surface-autocommit-incremental";

    // Build the wire messages the worker would emit for a single-field
    // autoCommit form, using the real worker-side Surface + tree builders so
    // the messages are structurally valid.
    const emitted: PiRpcEvent[] = [];
    const surface = new Surface(surfaceId, (message) =>
      emitted.push({ type: "surface_op", surfaceId, message } as PiRpcEvent),
    );
    surface.create(
      Card({ child: Column({ children: [TextField({ value: bind("/name"), label: "Name" })] }) }),
      { "/name": "" },
      { autoCommit: true },
    );
    // create() emits createSurface, updateComponents, then updateDataModel(/name).
    expect(emitted.length).toBe(3);

    const actions: A2uiActionMessage[] = [];
    setRpcClientForRenderers({
      sendSurfaceAction: (action: A2uiActionMessage) => actions.push(action),
      sendSurfaceError: () => {},
    } as unknown as PiRpcClient);

    const client = fakeStoreClient();
    surfaceStore.attach(client as unknown as Pick<PiRpcClient, "subscribe">);

    render(<A2uiSurfaceContainer surfaceId={surfaceId} />);

    // Deliver each surface_op in its OWN flush — this is the split delivery that
    // froze the empty path set before the fix. createSurface (which flips
    // autoCommit true) lands a render before updateDataModel (which carries the
    // /name path).
    for (const event of emitted) {
      act(() => {
        client.emit(event);
      });
    }

    // The form's text input should be present now.
    const input = document.querySelector('input[type="text"]') as HTMLInputElement | null;
    expect(input, "form text input should render after surface ops").not.toBeNull();

    // Editing the field must produce a $autoCommit action carrying the new value.
    await act(async () => {
      fireEvent.change(input!, { target: { value: "Bob" } });
      await Promise.resolve();
    });

    const autoCommit = actions.find(
      (a) =>
        a.name === "$autoCommit" &&
        (a.context as { path?: string }).path === "/name" &&
        (a.context as { value?: unknown }).value === "Bob",
    );
    expect(
      autoCommit,
      `expected a $autoCommit action for /name=Bob; got ${JSON.stringify(actions)}`,
    ).toBeTruthy();
  });
});
