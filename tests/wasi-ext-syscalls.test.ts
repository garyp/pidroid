import { describe, it, expect, beforeEach, vi } from "vitest";
import { handleExtendedSyscall, registerExtSyscall } from "../src/agent/wasi-ext-syscalls";

describe("handleExtendedSyscall", () => {
  beforeEach(() => {
    // No teardown — registrations persist; OK for our scope since we
    // register unique test names below.
  });

  it("returns ERRNO_NOTSUP (58) for unknown commands", async () => {
    const ctx = {
      writeOutput: vi.fn(),
      memory: new WebAssembly.Memory({ initial: 1 }),
      processState: { pid: 1, cwd: "/work", env: new Map() },
    };
    const result = await handleExtendedSyscall({ command: "totally-unknown-syscall-3c-test" }, ctx);
    expect(result).toBe(58);
    expect(ctx.writeOutput).not.toHaveBeenCalled();
  });

  it("dispatches to a registered handler and returns its errno", async () => {
    registerExtSyscall("test-success", async (_p, ctx) => {
      ctx.writeOutput(new TextEncoder().encode("hello"));
      return 0;
    });
    const ctx = {
      writeOutput: vi.fn(),
      memory: new WebAssembly.Memory({ initial: 1 }),
      processState: { pid: 1, cwd: "/work", env: new Map() },
    };
    const result = await handleExtendedSyscall({ command: "test-success" }, ctx);
    expect(result).toBe(0);
    expect(ctx.writeOutput).toHaveBeenCalledOnce();
  });
});
