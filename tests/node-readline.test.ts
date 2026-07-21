// Tests for the readline.createInterface shim added to fix the
// pi-coding-agent 0.80.10 SessionManager.buildSessionInfo() regression:
// upstream now parses session JSONL files via
// `fs.createReadStream(path) + readline.createInterface({input, crlfDelay})`
// followed by `for await (const line of rl)`, instead of 0.75.4's
// `fs/promises.readFile() + string.split("\n")`. This shim only needs to
// support that exact call shape — see src/stubs/node-readline.ts and the
// matching `createReadStream` marker object in src/stubs/node-fs.ts.

import { describe, expect, it } from "vitest";
import { createInterface } from "../src/stubs/node-readline";
import type { OpfsStaticReadStream } from "../src/stubs/node-fs";

async function collect(iterable: AsyncIterable<string>): Promise<string[]> {
  const lines: string[] = [];
  for await (const line of iterable) lines.push(line);
  return lines;
}

function marker(content: string): OpfsStaticReadStream {
  return { __opfsStaticContent: content };
}

describe("createInterface", () => {
  it("splits \\n-terminated content into lines, dropping the trailing empty line", async () => {
    const rl = createInterface({ input: marker("a\nb\nc\n"), crlfDelay: Infinity });
    expect(await collect(rl)).toEqual(["a", "b", "c"]);
  });

  it("keeps a final line that has no trailing newline", async () => {
    const rl = createInterface({ input: marker("a\nb\nc"), crlfDelay: Infinity });
    expect(await collect(rl)).toEqual(["a", "b", "c"]);
  });

  it("preserves a blank line in the middle of content", async () => {
    const rl = createInterface({ input: marker("a\n\nb"), crlfDelay: Infinity });
    expect(await collect(rl)).toEqual(["a", "", "b"]);
  });

  it("handles CRLF line endings", async () => {
    const rl = createInterface({ input: marker("a\r\nb\r\nc\r\n"), crlfDelay: Infinity });
    expect(await collect(rl)).toEqual(["a", "b", "c"]);
  });

  it("yields nothing for empty content", async () => {
    const rl = createInterface({ input: marker(""), crlfDelay: Infinity });
    expect(await collect(rl)).toEqual([]);
  });

  it("round-trips a JSONL session file shape", async () => {
    const header = JSON.stringify({ type: "session", id: "abc" });
    const message = JSON.stringify({ type: "message", message: { role: "user" } });
    const rl = createInterface({ input: marker(`${header}\n${message}\n`), crlfDelay: Infinity });
    expect(await collect(rl)).toEqual([header, message]);
  });

  it("throws when input is not the node-fs.ts createReadStream() marker", () => {
    expect(() => createInterface({ input: "not-a-marker" })).toThrow(
      /input must come from this project's node-fs\.ts createReadStream\(\) shim/,
    );
  });

  it("throws when input is undefined", () => {
    expect(() => createInterface({ input: undefined })).toThrow(
      /input must come from this project's node-fs\.ts createReadStream\(\) shim/,
    );
  });
});
