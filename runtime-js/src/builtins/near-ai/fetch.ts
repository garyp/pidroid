// The `fetch` the NEAR AI SDK and its quote verifier call. `@nearai/inference-sdk` (GPU evidence: the NVIDIA
// attestation service and its key set) and `@phala/dcap-qvl` (Intel's quote collateral) call the global `fetch`
// directly and take no fetch to use instead. The build gives exactly those two modules this one in the global's place
// (`build-config.json` `patches`), so their requests carry the provider tag egress needs (`pidroid:model`) and the
// global `fetch` itself, which the rest of the runtime uses, is left alone.
import { providerFetch } from "pidroid:model";

/** The provider's id, as `package.json` `pidroid.providers` declares it. */
export const NEAR_AI_ID = "ext-near-ai";

const tagged = providerFetch(NEAR_AI_ID);

/** `fetch`, tagged as the NEAR AI provider's request. */
export const fetch: typeof globalThis.fetch = (input, init) => tagged(input, init);
