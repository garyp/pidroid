// fetch-page: a tool that reads a web page as plain text, with nothing but the standard `fetch`.
//
// What it shows:
// - no approval code and no declared capability: the request passes the call's signal
//   (`fetch(url, { signal: context.abortSignal })`), which tells PiDroid which call it belongs to. PiDroid then asks
//   the user on that call's card for the page, and again for each redirect it follows that no answer covers, while
//   the request waits. Allow lets it go on; Deny makes `fetch` reject with `CapabilityDenied`;
// - `pidroid:html`, which turns the page's HTML into text outside the runtime.
//
// A tool-only extension needs nothing of PiDroid's own, so it is a plain Pi Durable extension exported by name. One with
// commands, UI slots, taps, providers or computed permissions default-exports `definePiDroidExtension` instead (see
// ../plan-notes/).
//
// The built-in `web_fetch` does the same with more care (other content types, charsets, a tool view); this is the
// shortest form of the pattern.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { obj, str } from "@earendil-works/pi-schema";
import { toText } from "pidroid:html";

/** The most bytes of the page read, and of text returned. */
export const MAX_PAGE_BYTES = 512 * 1024;
export const MAX_TEXT_BYTES = 16 * 1024;

function failed(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

/** The body's first `max` bytes: a page is untrusted, so never more is kept. */
async function firstBytes(res: Response, max: number): Promise<Uint8Array> {
  const buf = new Uint8Array(max);
  let n = 0;
  const reader = res.body?.getReader();
  while (reader !== undefined && n < max) {
    const { done, value } = await reader.read();
    if (done) break;
    const take = Math.min(value.length, max - n);
    buf.set(value.subarray(0, take), n);
    n += take;
  }
  await reader?.cancel().catch(() => {});
  return buf.subarray(0, n);
}

const fetchPage = defineTool({
  name: "fetch_page",
  description:
    "Fetch a web page with HTTP GET and return it as plain text (at most 16 KB). " +
    "The user approves the page, and each redirect, on a card in the chat while the call waits.",
  parameters: obj({ url: str({ description: "The http or https URL of the page" }) }),
  // Reading a page changes nothing: after a restart the call runs again, and its identical request reuses the answer.
  replay: "safe",
  execute: async (args, _api, context: Context) => {
    if (!/^https?:\/\//.test(args.url)) return failed(`Only http and https URLs can be fetched: ${args.url}`);
    let res: Response;
    try {
      res = await fetch(args.url, { signal: context.abortSignal });
    } catch (e) {
      // Stop: the call ends as stopped, not as a failed fetch.
      if (context.abortSignal?.aborted) throw e;
      return failed(`The fetch failed: ${e instanceof Error ? e.message : String(e)}`);
    }
    const converted = await toText(await firstBytes(res, MAX_PAGE_BYTES), MAX_TEXT_BYTES);
    if ("error" in converted) return failed(converted.error);
    return { output: [{ type: "text", text: `HTTP ${res.status} ${res.url}\n\n${converted.text}` }] };
  },
});

export const FetchPage = defineExtension({ name: "fetch-page", tools: [fetchPage] });
