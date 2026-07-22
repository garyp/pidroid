import { describe, it, expect, vi, beforeEach } from "vitest";
import { ExecutionEnvAdapter } from "../src/agent/execution-env-adapter";
import type { LayerDispatcher } from "../src/agent/mount/layer-dispatcher";

function makeFakeDispatcher() {
  return {
    readFile: vi.fn(),
    writeFile: vi.fn(),
    exists: vi.fn(),
    stat: vi.fn(),
    readdir: vi.fn(),
    mkdir: vi.fn(),
  };
}

describe("ExecutionEnvAdapter routes through LayerDispatcher", () => {
  let fakeDispatcher: ReturnType<typeof makeFakeDispatcher>;
  let adapter: ExecutionEnvAdapter;

  beforeEach(() => {
    fakeDispatcher = makeFakeDispatcher();
    adapter = new ExecutionEnvAdapter(fakeDispatcher as unknown as LayerDispatcher);
  });

  describe("writeOps.writeFile", () => {
    it("calls dispatcher.writeFile with the path and UTF-8-encoded content bytes", async () => {
      fakeDispatcher.writeFile.mockResolvedValue(undefined);
      await adapter.writeOps.writeFile("/home/user/.pi/resources/extensions/x.js", "code");
      expect(fakeDispatcher.writeFile).toHaveBeenCalledTimes(1);
      const [path, bytes] = fakeDispatcher.writeFile.mock.calls[0] as [string, Uint8Array];
      expect(path).toBe("/home/user/.pi/resources/extensions/x.js");
      expect(new TextDecoder().decode(bytes)).toBe("code");
    });
  });

  describe("readOps.readFile", () => {
    it("decodes/returns what dispatcher.readFile resolves", async () => {
      fakeDispatcher.readFile.mockResolvedValue(new TextEncoder().encode("hello"));
      const buf = await adapter.readOps.readFile("/src/foo.ts");
      expect(fakeDispatcher.readFile).toHaveBeenCalledWith("/src/foo.ts");
      expect(buf.toString()).toBe("hello");
    });
  });
});
