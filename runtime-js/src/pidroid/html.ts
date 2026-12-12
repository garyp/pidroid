// `pidroid:html` (plan 2c Task 5): HTML to plain text, over the Rust `html_text` host function, which converts outside
// the runtime and the core: html2text in the converter's own process, which Rust kills after a deadline
// (core/pidroid-core/src/html_text.rs). Rust returns at most `maxBytes` of text (capped at its own limit), or a short
// error when the page is too complex to convert in time. It needs no capability: it reads only the bytes it is given.
// Each extension imports its own instance (build-plugin.mjs; Rust's loader for installed ones).
import { hostCall } from "../host.ts";

/** What `toText` resolves with: the text and whether it was cut at `maxBytes`, or why it could not be converted. */
export type HtmlText = { text: string; cut: boolean } | { error: string };

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * Converts the HTML document `html` (UTF-8 bytes) to plain text of at most `maxBytes` bytes. A document Rust cannot
   * convert in time resolves `{ error }`, a text the caller can show; bad arguments (more HTML than Rust takes)
   * reject.
   */
  toText(html: Uint8Array, maxBytes: number): Promise<HtmlText>;
} {
  return {
    ext,
    toText: (html, maxBytes) => hostCall<HtmlText>("html_text", { html, maxBytes }),
  };
}
