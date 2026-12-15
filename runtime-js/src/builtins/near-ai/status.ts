// `near_status`: which NEAR AI models passed verification, and what that does and does not cover. The details are the
// result the user's card shows; there is no badge elsewhere.
import { defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import type { Gateway } from "./gateway.ts";

export function statusTool(gateway: Gateway) {
  return defineTool({
    name: "near_status",
    description:
      "Say which NEAR AI models passed verification (their attested Intel TDX and NVIDIA GPU hardware and the model's " +
      "signing key), when, and with which measurements. A model is verified before its first request; NEAR AI requests " +
      "are encrypted to that key, and each reply's signature is checked against it. The TLS connection to NEAR AI's " +
      "gateway is not bound to the attestation, so the gateway sees metadata (the model, sizes, timing, usage) but not " +
      "the prompt or the answer.",
    parameters: obj({}),
    replay: "safe",
    execute: async () => {
      const { models, failure } = gateway.snapshot();
      type Details = { verified: boolean } & Record<string, string | boolean>;
      const note =
        "Gateway TLS binding is not checked. The code running in the enclave is not checked against a published build: " +
        "the hashes above identify what runs, but nothing here shows they match NEAR AI's source.";
      if (models.length === 0) {
        const reason = failure ?? "no model has been used yet; a model is verified before its first request";
        return { output: [{ type: "text" as const, text: `No NEAR AI model is verified: ${reason}. ${note}` }], details: { verified: false, reason, tlsBinding: "not checked", codeProvenance: "not checked" } as Details, isError: failure !== undefined };
      }
      const lines = models.flatMap(m => [
        `${m.model}: key ${m.key}, checked ${m.checkedAt}`,
        `  Intel TCB ${m.tcbStatus}, advisories: ${m.advisoryIds.length === 0 ? "none" : m.advisoryIds.join(", ")}`,
        `  os image ${m.osImageHash ?? "not reported"}, compose ${m.composeHash ?? "not reported"}`,
      ]);
      const details: Details = {
        verified: true,
        models: models.map(m => m.model).join(", "),
        keys: models.map(m => m.key).join(", "),
        tcbStatus: [...new Set(models.map(m => m.tcbStatus))].join(", "),
        advisoryIds: [...new Set(models.flatMap(m => m.advisoryIds))].join(", "),
        osImageHashes: models.map(m => `${m.model}=${m.osImageHash ?? "none"}`).join(", "),
        composeHashes: models.map(m => `${m.model}=${m.composeHash ?? "none"}`).join(", "),
        codeProvenance: "not checked",
        checkedAt: models.map(m => m.checkedAt).sort().at(-1)!,
        tlsBinding: "not checked",
      };
      return { output: [{ type: "text" as const, text: `Verified NEAR AI models:\n${lines.join("\n")}\n${note}` }], details };
    },
  });
}
