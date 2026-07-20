// node:readline shim — minimal, NOT a general readline implementation.
//
// Only supports the exact call shape pi-coding-agent 0.80.10's
// SessionManager.buildSessionInfo() uses to parse session JSONL files:
//   const rl = createInterface({ input: createReadStream(path, {encoding}), crlfDelay });
//   for await (const line of rl) { ... }
// `input` must be the marker object our own node-fs.ts createReadStream()
// shim returns (src/stubs/node-fs.ts) — there is no real Node Readable
// stream backing this. No `.on("line", ...)`, `.question()`, `.close()`, or
// other readline.Interface members are implemented; add them only if a new
// caller genuinely needs them.

import type { OpfsStaticReadStream } from "./node-fs";

interface CreateInterfaceOptions {
  input: unknown;
  crlfDelay?: number;
}

export function createInterface(options: CreateInterfaceOptions): AsyncIterable<string> {
  const input = options.input as Partial<OpfsStaticReadStream> | null | undefined;
  if (typeof input?.__opfsStaticContent !== "string") {
    throw new Error(
      "readline.createInterface: input must come from this project's node-fs.ts createReadStream() shim — no other input source is supported",
    );
  }
  const content = input.__opfsStaticContent;
  // Split on \n, \r\n, or bare \r, matching Node's readline line-splitting
  // behavior, and drop a single trailing empty entry caused by a trailing
  // newline (Node's readline does not emit a final empty line for "a\nb\n").
  const lines = content.split(/\r\n|\r|\n/);
  if (lines.length > 0 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  return {
    async *[Symbol.asyncIterator]() {
      for (const line of lines) yield line;
    },
  };
}

export default { createInterface };
