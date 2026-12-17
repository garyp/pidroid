// The `tinfoil` built-in: the Tinfoil model provider (provider.ts), `tinfoil_status`, and the `web_search` and
// `tinfoil_web_fetch` tools (websearch.ts). The provider is the one `Provider` this entry exports; `pidroid.providers`
// in `package.json` declares its id, key and origins, and Rust confines the provider's traffic and key to them: the
// inference origin is the model route, the web-search origin a tool origin (`toolOrigins`) that holds the key but is no
// model route. The web tools need the key, so the extension offers them while it is stored and withdraws them when it
// is removed (`onKeyChange`, `setTools`).
import { onKeyChange, setTools } from "pidroid:model";
import { TINFOIL_ID } from "./provider.ts";
import { createTinfoil } from "./create.ts";

export { createTinfoil } from "./create.ts";

const built = createTinfoil();
onKeyChange(TINFOIL_ID, hasKey => setTools(hasKey ? built.webTools : []));

export const tinfoil = built.provider;
export const Tinfoil = built.extension;
