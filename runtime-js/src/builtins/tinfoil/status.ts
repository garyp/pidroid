// `tinfoil_status`: whether the Tinfoil enclave passed verification, and which one it is. The details are the result
// the user's card shows; there is no badge elsewhere.
import { defineTool } from "@earendil-works/pi-durable";
import { obj } from "@earendil-works/pi-schema";
import type { Enclave } from "./enclave.ts";

export function statusTool(enclave: Enclave) {
  return defineTool({
    name: "tinfoil_status",
    description:
      "Say whether the Tinfoil model provider's enclave passed verification (its attested hardware and the code release " +
      "it runs), and which enclave: the measurement, the release and when it was checked. Checks now if it has not been " +
      "checked yet. Tinfoil requests are sent encrypted to that enclave only.",
    parameters: obj({}),
    replay: "safe",
    execute: async () => {
      const status = await enclave.status();
      const text = status.verified
        ? `Tinfoil's enclave is verified: release ${status.release}, measurement ${status.measurement}, checked ${status.checkedAt}.`
        : `Tinfoil's enclave is not verified: ${status.reason}`;
      return { output: [{ type: "text" as const, text }], details: status, ...(status.verified ? {} : { isError: true }) };
    },
  });
}
