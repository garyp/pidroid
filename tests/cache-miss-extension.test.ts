import { describe, it, expect, vi } from "vitest";
import { cacheMissNoticesFactory } from "../src/extensions-default/cache-miss-notices";

function makePi() {
  let messageEndHandler: ((event: any, ctx: any) => void) | undefined;
  const appendEntry = vi.fn();
  const registerMessageRenderer = vi.fn();
  const pi = {
    on: (event: string, handler: any) => { if (event === "message_end") messageEndHandler = handler; },
    appendEntry,
    registerMessageRenderer,
  } as any;
  return { pi, appendEntry, registerMessageRenderer, fire: (event: any, ctx: any) => messageEndHandler!(event, ctx) };
}
function asst(input: number, cacheRead: number, cacheWrite: number, timestamp: number, stopReason = "stop") {
  return {
    role: "assistant", provider: "anthropic", model: "claude-haiku-4-5", timestamp, stopReason,
    usage: { input, output: 0, cacheRead, cacheWrite, totalTokens: input + cacheRead + cacheWrite, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } },
  };
}
function entry(m: any) { return { type: "message", id: "e", parentId: null, timestamp: "t", message: m }; }
function ctxWith(entries: any[]) {
  return { sessionManager: { getEntries: () => entries }, modelRegistry: { find: () => undefined } } as any;
}

describe("cache-miss-notices extension", () => {
  it("appends a cache_miss_notice on a significant miss", () => {
    const { pi, appendEntry, fire } = makePi();
    cacheMissNoticesFactory(pi);
    const prev = entry(asst(10000, 0, 15000, 1000));      // promptTokens 25000
    const missMsg = asst(25000, 0, 0, 2000);              // missedTokens 25000 >= 20000
    fire({ type: "message_end", message: missMsg }, ctxWith([prev]));
    expect(appendEntry).toHaveBeenCalledTimes(1);
    expect(appendEntry).toHaveBeenCalledWith("cache_miss_notice", expect.objectContaining({ missedTokens: 25000, modelChanged: false }));
  });

  it("does NOT append for an insignificant miss (below 20k tokens / $0.10)", () => {
    const { pi, appendEntry, fire } = makePi();
    cacheMissNoticesFactory(pi);
    const prev = entry(asst(5000, 0, 5000, 1000));        // promptTokens 10000
    const smallMiss = asst(9500, 0, 0, 2000);             // missedTokens 9500 < 20000, $0
    fire({ type: "message_end", message: smallMiss }, ctxWith([prev]));
    expect(appendEntry).not.toHaveBeenCalled();
  });

  it("ignores non-assistant messages", () => {
    const { pi, appendEntry, fire } = makePi();
    cacheMissNoticesFactory(pi);
    fire({ type: "message_end", message: { role: "user", content: "hi", timestamp: 1 } }, ctxWith([]));
    expect(appendEntry).not.toHaveBeenCalled();
  });

  it("skips aborted/errored turns", () => {
    const { pi, appendEntry, fire } = makePi();
    cacheMissNoticesFactory(pi);
    const prev = entry(asst(10000, 0, 15000, 1000));
    const aborted = asst(25000, 0, 0, 2000, "aborted");
    fire({ type: "message_end", message: aborted }, ctxWith([prev]));
    expect(appendEntry).not.toHaveBeenCalled();
  });

  it("registers a widget factory that builds a cache-miss Text notice", () => {
    let factory: any;
    const pi = {
      on: () => {},
      appendEntry: () => {},
      registerMessageRenderer: (type: string, f: any) => { if (type === "cache_miss_notice") factory = f; },
    } as any;
    cacheMissNoticesFactory(pi);
    expect(factory).toBeDefined();
    const created: any[] = [];
    const surface = { create: (tree: any) => created.push(tree) } as any;
    const widget = factory({ entryId: "e", customType: "cache_miss_notice", display: true, content: "", details: { missedTokens: 25000, missedCost: 0.12, idleMs: 100, modelChanged: false } }, surface);
    widget.render(surface);
    expect(JSON.stringify(created[0])).toMatch(/cache miss/i);
    expect(JSON.stringify(created[0])).toMatch(/25k/);
  });
});
