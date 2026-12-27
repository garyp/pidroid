// The `tinfoil` built-in: the Tinfoil model provider (provider.ts), `tinfoil_status`, and the deferred `web_search` and
// `tinfoil_web_fetch` tools (websearch.ts). The provider is the one in the object's `providers`; `pidroid.providers`
// in `package.json` declares its id, key and origins, and Rust confines the provider's traffic and key to them: the
// inference origin is the model route, the web-search origin a tool origin (`toolOrigins`) that holds the key but is no
// model route. The extension's prompt section mentions the web tools only while the key is stored (create.ts).
import { definePiDroidExtension } from "pidroid:extension";
import { createTinfoil } from "./create.ts";

export { createTinfoil } from "./create.ts";

const built = createTinfoil();
export const tinfoil = built.provider;
export const Tinfoil = built.extension;
export const permissions = built.permissions;

export default definePiDroidExtension({ ...built.extension, providers: [built.provider], permissions: built.permissions });
