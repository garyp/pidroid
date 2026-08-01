/**
 * Streaming scanner for on-device model output text.
 *
 * Sits between the plugin's wire `text_delta` events and `event-adapter.ts`'s
 * pi-ai event emission, and does two things a hosted provider's HTTP API would
 * have done for us server-side:
 *
 *  1. **Segments inline thinking.** Thinking models in the catalog (Qwen3)
 *     express thinking as literal `<think>…</think>` text on the SAME channel
 *     as the answer when the `.litertlm` artifact's template is stripped — it
 *     then routes no separate thought channel. Without this split, the
 *     chain-of-thought renders as the assistant's final answer. (A
 *     jinja-preserving artifact instead surfaces a native `thinking_delta`
 *     event, handled in `event-adapter.ts` without this scanner.)
 *  2. **Enforces stop markers.** LiteRT-LM's decode terminates on the stop-token
 *     set baked into the `.litertlm` artifact. When that set doesn't match the
 *     tokens the model actually emits, the token is detokenized into the text
 *     stream verbatim and generation keeps running past the end of the turn —
 *     which is exactly what `litert-community/Qwen3-0.6B` does with
 *     `<|endoftext|>` (Qwen3's `eos_token` moved from `<|im_end|>` to
 *     `<|endoftext|>` between tokenizer revisions, so conversions built against
 *     one revision mis-declare the other). The user-visible result was a stray
 *     `<|endoftext|>` followed by a run-on continuation. LiteRT-LM 0.14.0's
 *     `SamplerConfig` exposes only topK/topP/temperature/seed — there is no
 *     stop-sequence knob to set — so the stop has to be enforced here.
 *
 * **Why this lives in the app and not in `LiteRtLmEngineHost.kt`.** Both plugins
 * under `src-tauri/plugins/` are deliberately model-agnostic and structured for
 * extraction into standalone repos: "Anything PiDroid-specific (the model
 * catalog, Settings UI, the worker provider, capability grants) lives in the
 * app, never in a plugin" (`docs/architecture/local-llm.md`). A table of
 * per-model-family chat-template tokens is exactly that kind of knowledge, so it
 * belongs on this side of the wire.
 *
 * Pure and synchronous: no Tauri imports, no globals, no I/O. Stopping the
 * native decode when `stopped` goes true is the caller's job (see
 * `event-adapter.ts`'s `onEarlyStop`).
 *
 * ---------------------------------------------------------------------------
 * Streaming correctness: a marker can arrive split across any number of wire
 * deltas (`"<|end"` + `"oftext|>"`), so text whose tail is a proper prefix of
 * some marker is HELD BACK rather than emitted. That hold-back is released the
 * moment the next chunk disproves the match, and `flush()` releases whatever is
 * still pending at end-of-stream — so no output is ever swallowed, only
 * delayed. This is the standard stop-sequence buffering rule; getting it wrong
 * in either direction is a visible bug (a leaked `<|endof` fragment, or a
 * dropped trailing `<`).
 */

/**
 * Chat-template tokens that mean "this turn is over", matched as literal text.
 *
 * These reach us as text only when the artifact's own stop-token set failed to
 * catch them (see the module doc comment) — on a correctly-declared model this
 * table never fires, which is why enforcing it costs nothing.
 *
 * Coverage is the template families in `src/local-llm/catalog.ts`:
 *  - ChatML / Qwen3: `<|im_end|>`, `<|endoftext|>` — and `<|im_start|>`,
 *    because a model that runs on past its own turn boundary opens the NEXT
 *    turn header rather than stopping, and everything from there on is the
 *    model role-playing the conversation, not its answer.
 *  - Gemma: `<end_of_turn>` / `<start_of_turn>`, same reasoning.
 *  - Llama-family (`<|eot_id|>`, `<|end_of_text|>`) is included because these
 *    conversions are cheap to guard and the tokens are unambiguous — no
 *    catalog entry uses them today.
 */
export const STOP_MARKERS: readonly string[] = [
  "<|endoftext|>",
  "<|im_end|>",
  "<|im_start|>",
  "<end_of_turn>",
  "<start_of_turn>",
  "<|eot_id|>",
  "<|end_of_text|>",
];

/** Opening delimiters for inline thinking. Index-paired with [THINKING_CLOSE_MARKERS]. */
export const THINKING_OPEN_MARKERS: readonly string[] = ["<think>", "<thinking>"];

/** Closing delimiters for inline thinking. Index-paired with [THINKING_OPEN_MARKERS]. */
export const THINKING_CLOSE_MARKERS: readonly string[] = ["</think>", "</thinking>"];

/** Which pi-ai content channel a run of scanned text belongs on. */
export type ScannedChannel = "text" | "thinking";

export interface ScannedSegment {
  channel: ScannedChannel;
  text: string;
}

export interface ScanResult {
  /** Ready-to-emit runs, in order. Never contains an empty-text segment. */
  segments: ScannedSegment[];
  /** True once a stop marker has been consumed; the scanner emits nothing further. */
  stopped: boolean;
}

export interface ResponseTextScanner {
  /** Feeds one wire `text_delta`. */
  push(delta: string): ScanResult;
  /**
   * Releases any text held back as a possible partial marker. Call once when
   * the wire stream terminates (`done`/`error`) — never mid-stream, or a real
   * split marker would leak.
   */
  flush(): ScanResult;
}

interface MarkerMatch {
  index: number;
  marker: string;
}

/**
 * Earliest occurrence of any marker; ties broken by longest match so a marker
 * that is a prefix of another can never shadow it.
 */
function findEarliestMarker(text: string, markers: readonly string[]): MarkerMatch | null {
  let best: MarkerMatch | null = null;
  for (const marker of markers) {
    const index = text.indexOf(marker);
    if (index === -1) continue;
    if (best === null || index < best.index || (index === best.index && marker.length > best.marker.length)) {
      best = { index, marker };
    }
  }
  return best;
}

/**
 * Length of the suffix of `text` that must be withheld because it is a proper
 * prefix of some marker — i.e. it may yet complete into one on the next delta.
 * Returns the LONGEST such suffix (scanning from the earliest candidate start),
 * since withholding too little is what leaks a split marker.
 */
function heldBackLength(text: string, markers: readonly string[]): number {
  const longestMarker = markers.reduce((max, marker) => Math.max(max, marker.length), 0);
  const start = Math.max(0, text.length - (longestMarker - 1));
  for (let i = start; i < text.length; i++) {
    const tail = text.slice(i);
    if (markers.some((marker) => marker.length > tail.length && marker.startsWith(tail))) {
      return text.length - i;
    }
  }
  return 0;
}

export function createResponseTextScanner(): ResponseTextScanner {
  // Text seen but not yet emitted: either not yet scanned, or withheld as a
  // possible partial marker.
  let buffer = "";
  let channel: ScannedChannel = "text";
  let stopped = false;

  function push(segments: ScannedSegment[], text: string): void {
    if (text.length > 0) segments.push({ channel, text });
  }

  return {
    push(delta: string): ScanResult {
      if (stopped) return { segments: [], stopped: true };
      buffer += delta;

      const segments: ScannedSegment[] = [];
      for (;;) {
        // Only the delimiter that can legally close the CURRENT channel is in
        // play: a `<think>` inside a thinking block is literal text, not a
        // nested block.
        const delimiters = channel === "thinking" ? THINKING_CLOSE_MARKERS : THINKING_OPEN_MARKERS;
        const active = [...STOP_MARKERS, ...delimiters];

        const match = findEarliestMarker(buffer, active);
        if (match === null) {
          const hold = heldBackLength(buffer, active);
          push(segments, buffer.slice(0, buffer.length - hold));
          buffer = hold === 0 ? "" : buffer.slice(buffer.length - hold);
          break;
        }

        push(segments, buffer.slice(0, match.index));
        buffer = buffer.slice(match.index + match.marker.length);

        if (STOP_MARKERS.includes(match.marker)) {
          stopped = true;
          buffer = "";
          break;
        }
        channel = channel === "thinking" ? "text" : "thinking";
      }

      return { segments, stopped };
    },

    flush(): ScanResult {
      if (stopped) return { segments: [], stopped: true };
      const segments: ScannedSegment[] = [];
      push(segments, buffer);
      buffer = "";
      return { segments, stopped: false };
    },
  };
}
