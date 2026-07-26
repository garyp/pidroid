import { describe, it, expect } from "vitest";
import {
  createResponseTextScanner,
  STOP_MARKERS,
  THINKING_CLOSE_MARKERS,
  THINKING_OPEN_MARKERS,
  type ScannedSegment,
} from "../src/agent/local-llm/response-text-scanner";

/** Pushes every chunk through the scanner and concatenates the segments. */
function pushAll(scanner: ReturnType<typeof createResponseTextScanner>, chunks: string[]): ScannedSegment[] {
  const segments: ScannedSegment[] = [];
  for (const chunk of chunks) segments.push(...scanner.push(chunk).segments);
  return segments;
}

/** Collapses adjacent same-channel segments so tests assert on meaning, not chunking. */
function merge(segments: ScannedSegment[]): ScannedSegment[] {
  const out: ScannedSegment[] = [];
  for (const segment of segments) {
    const last = out[out.length - 1];
    if (last && last.channel === segment.channel) last.text += segment.text;
    else out.push({ ...segment });
  }
  return out;
}

describe("createResponseTextScanner — plain text", () => {
  it("passes text with no markers through unchanged on the text channel", () => {
    const scanner = createResponseTextScanner();
    const segments = pushAll(scanner, ["Hello, ", "world!"]);
    segments.push(...scanner.flush().segments);
    expect(merge(segments)).toEqual([{ channel: "text", text: "Hello, world!" }]);
  });

  it("emits a held-back partial-marker tail once it turns out not to be a marker", () => {
    const scanner = createResponseTextScanner();
    // "<thi" is a proper prefix of "<think>", so it must not be emitted yet...
    const first = scanner.push("a<thi");
    expect(merge(first.segments)).toEqual([{ channel: "text", text: "a" }]);
    // ...but once the next chunk disproves it, the whole thing is plain text.
    const second = scanner.push("s is fine");
    expect(merge([...first.segments, ...second.segments])).toEqual([
      { channel: "text", text: "a<this is fine" },
    ]);
  });

  it("flush() emits a trailing partial-marker tail rather than swallowing it", () => {
    const scanner = createResponseTextScanner();
    const pushed = scanner.push("done <|end");
    const flushed = scanner.flush();
    expect(merge([...pushed.segments, ...flushed.segments])).toEqual([
      { channel: "text", text: "done <|end" },
    ]);
  });
});

describe("createResponseTextScanner — thinking segmentation", () => {
  it("routes text between <think> and </think> to the thinking channel", () => {
    const scanner = createResponseTextScanner();
    const segments = pushAll(scanner, ["<think>reasoning here</think>the answer"]);
    segments.push(...scanner.flush().segments);
    expect(merge(segments)).toEqual([
      { channel: "thinking", text: "reasoning here" },
      { channel: "text", text: "the answer" },
    ]);
  });

  it("segments thinking correctly when the open tag is split across deltas", () => {
    const scanner = createResponseTextScanner();
    const segments = pushAll(scanner, ["<th", "ink>", "why", "</thi", "nk>", "answer"]);
    segments.push(...scanner.flush().segments);
    expect(merge(segments)).toEqual([
      { channel: "thinking", text: "why" },
      { channel: "text", text: "answer" },
    ]);
  });

  it("keeps an unclosed <think> block on the thinking channel through flush()", () => {
    const scanner = createResponseTextScanner();
    const segments = pushAll(scanner, ["<think>never closed"]);
    segments.push(...scanner.flush().segments);
    expect(merge(segments)).toEqual([{ channel: "thinking", text: "never closed" }]);
  });
});

describe("createResponseTextScanner — stop markers", () => {
  it("truncates at <|endoftext|> and reports stopped", () => {
    const scanner = createResponseTextScanner();
    const result = scanner.push("the answer<|endoftext|>garbage after");
    expect(merge(result.segments)).toEqual([{ channel: "text", text: "the answer" }]);
    expect(result.stopped).toBe(true);
  });

  it("drops everything pushed after a stop marker", () => {
    const scanner = createResponseTextScanner();
    scanner.push("answer<|endoftext|>");
    const after = scanner.push("**read**\n**write**\n**javascript**");
    expect(after.segments).toEqual([]);
    expect(after.stopped).toBe(true);
    expect(scanner.flush().segments).toEqual([]);
  });

  it("never leaks a stop marker that arrives split across deltas", () => {
    const scanner = createResponseTextScanner();
    const first = scanner.push("answer<|end");
    expect(first.stopped).toBe(false);
    const second = scanner.push("oftext|>trailing");
    const all = merge([...first.segments, ...second.segments]);
    expect(all).toEqual([{ channel: "text", text: "answer" }]);
    expect(second.stopped).toBe(true);
  });

  it("stops inside an unclosed thinking block, keeping the partial reasoning", () => {
    const scanner = createResponseTextScanner();
    const result = scanner.push("<think>half a thought<|endoftext|>noise");
    expect(merge(result.segments)).toEqual([{ channel: "thinking", text: "half a thought" }]);
    expect(result.stopped).toBe(true);
  });

  it.each(STOP_MARKERS)("treats %s as end-of-turn", (marker) => {
    const scanner = createResponseTextScanner();
    const result = scanner.push(`answer${marker}trailing garbage`);
    expect(merge(result.segments)).toEqual([{ channel: "text", text: "answer" }]);
    expect(result.stopped).toBe(true);
  });
});

describe("marker tables", () => {
  it("covers the Qwen3 end-of-turn tokens that motivated this scanner", () => {
    // litert-community/Qwen3-* emit these; the .litertlm stop-token set does
    // not always include them, so they reach us as literal text.
    expect(STOP_MARKERS).toContain("<|endoftext|>");
    expect(STOP_MARKERS).toContain("<|im_end|>");
  });

  it("declares matching thinking open/close tag families", () => {
    expect(THINKING_OPEN_MARKERS).toContain("<think>");
    expect(THINKING_CLOSE_MARKERS).toContain("</think>");
    expect(THINKING_OPEN_MARKERS.length).toBe(THINKING_CLOSE_MARKERS.length);
  });
});
