// The `tinfoil` built-in: the Tinfoil model provider (provider.ts) and `tinfoil_status`. The provider is the one `Provider`
// this entry exports; `pidroid.providers` in `package.json` declares its id, key and origins, and Rust confines the
// provider's traffic and key to them: the inference origin is the model route, the web-search origin a tool origin
// (`toolOrigins`) that holds the key but is no model route. The `web_search` and `tinfoil_web_fetch` tools are a second
// extension (`tinfoil-web`, from `instance.ts`), kept out of this entry because a built-in's entry exports exactly one
// extension; they are installed while a key is stored (keyed-tools.ts).
import { TinfoilProvider, TinfoilStatus } from "./instance.ts";

export { createTinfoil } from "./create.ts";
export const tinfoil = TinfoilProvider;
export const Tinfoil = TinfoilStatus;
