// `tinfoil_status`: whether the Tinfoil enclaves passed verification, and which ones they are: the inference enclave
// models run in, and the web-search enclave `web_search` and `tinfoil_web_fetch` use. The details are the result the user's card
// shows; there is no badge elsewhere.
import { defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import { EXPIRED, NOT_CHECKED, type Enclave, type Status } from "./enclave.ts";

/** One enclave's verification as a sentence. */
function sentence(name: string, status: Status): string {
  if (!status.verified && status.reason === NOT_CHECKED) return `Tinfoil's ${name} enclave has not been checked yet: the first use checks it.`;
  if (!status.verified && status.reason === EXPIRED) return `Tinfoil's ${name} enclave's last check has expired: the next use checks it again.`;
  if (!status.verified) return `Tinfoil's ${name} enclave is not verified: ${status.reason}`;
  return `Tinfoil's ${name} enclave is verified: ${status.repo} release ${status.release}, measurement ${status.measurement}, checked ${status.checkedAt}, valid until ${status.freshUntil}. Requests are sealed to it with ${status.encryption}.`;
}

export function statusTool(enclave: Enclave, websearch: Enclave) {
  return defineTool({
    name: "tinfoil_status",
    description:
      "Say whether the Tinfoil model provider's enclave and its web-search enclave passed verification (their attested " +
      "hardware and the code release they run), and which enclaves: the measurement, the release, when each was " +
      "checked, until when that holds and the encryption used. Checks each enclave now if it has not been checked yet or its check has expired (the user is asked before the web-search enclave's attestation is fetched, unless they have allowed it). Tinfoil requests are sent encrypted to those enclaves only.",
    parameters: obj({}),
    replay: "safe",
    execute: async (_args, _api, context) => {
      // Checking the web-search enclave is a request to its host, which asks the user; the call's signal names the call.
      const signal = context?.abortSignal;
      const [inference, search] = await Promise.all([enclave.status(signal), websearch.status(signal)]);
      type Details = { verified: boolean } & Record<string, string | boolean | Record<string, string | boolean>>;
      const strip = (status: Status): Record<string, string | boolean> => {
        if (!status.verified) return status;
        const { repo: _repo, ...rest } = status;
        return rest;
      };
      // The model enclave's facts are the details' own; the web-search enclave's are under `websearch`. `verified` holds
      // only when both passed.
      const details: Details = { ...strip(inference), verified: inference.verified && search.verified, websearch: strip(search) };
      // An enclave not checked yet, or due to be checked again, is no failure.
      const failed = [inference, search].some(x => !x.verified && x.reason !== NOT_CHECKED && x.reason !== EXPIRED);
      const text = `${sentence("model", inference)}\n${sentence("web-search", search)}`;
      return { output: [{ type: "text" as const, text }], details, ...(failed ? { isError: true } : {}) };
    },
  });
}
