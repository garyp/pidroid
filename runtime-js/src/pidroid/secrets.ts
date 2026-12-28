// `pidroid:secrets`: scrubbing saved secret values (API keys, tokens) out of a text before it is shown to the model,
// over the Rust `redact_text` host function, which holds the values; they never enter JavaScript. It catches a key
// the user once typed or a tool once printed. It is no security boundary.
import { hostCall } from "../host.ts";

/** The most text one call takes, in UTF-16 units. */
export const MAX_REDACT_CHARS = 256 * 1024;

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * `text` with every whole saved secret value replaced by `[redacted]`; at most `MAX_REDACT_CHARS` units. `cut`: the
   * text was cut off, so the start of a key at its very end is replaced too.
   */
  redactSecrets(text: string, options?: { cut?: true }): Promise<string>;
} {
  return {
    ext,
    redactSecrets: async (text, options) =>
      (await hostCall<{ text: string }>("redact_text", { text, ...(options?.cut ? { cut: true } : {}) })).text,
  };
}
