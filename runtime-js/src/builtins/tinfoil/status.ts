// `tinfoil_status`: whether the Tinfoil enclaves passed verification, and which ones they are: the inference enclave
// models run in, and the web-search enclave `web_search` and `tinfoil_web_fetch` use. The details are the result the user's card
// shows; there is no badge elsewhere.
import { defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import type { Enclave, Status } from "./enclave.ts";

/** One enclave's verification as a sentence. */
function sentence(name: string, status: Status): string {
  if (!status.verified) return `Tinfoil's ${name} enclave is not verified: ${status.reason}`;
  return `Tinfoil's ${name} enclave is verified: ${status.repo} release ${status.release}, measurement ${status.measurement}, checked ${status.checkedAt}.`;
}

export function statusTool(enclave: Enclave, websearch: Enclave) {
  return defineTool({
    name: "tinfoil_status",
    description:
      "Say whether the Tinfoil model provider's enclave and its web-search enclave passed verification (their attested " +
      "hardware and the code release they run), and which enclaves: the measurement, the release and when each was " +
      "checked. Checks now if one has not been checked yet. Tinfoil requests are sent encrypted to those enclaves only.",
    parameters: obj({}),
    replay: "safe",
    execute: async () => {
      const [inference, search] = await Promise.all([enclave.status(), websearch.status()]);
      type Details = { verified: boolean } & Record<string, string | boolean | Record<string, string | boolean>>;
      const strip = (status: Status): Record<string, string | boolean> => {
        if (!status.verified) return status;
        const { repo: _repo, ...rest } = status;
        return rest;
      };
      // The model enclave's facts are the details' own; the web-search enclave's are under `websearch`. `verified` holds
      // only when both passed.
      const details: Details = { ...strip(inference), verified: inference.verified && search.verified, websearch: strip(search) };
      const text = `${sentence("model", inference)}\n${sentence("web-search", search)}`;
      return { output: [{ type: "text" as const, text }], details, ...(details.verified ? {} : { isError: true }) };
    },
  });
}
