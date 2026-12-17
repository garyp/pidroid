// The one Tinfoil the runtime uses: `index.ts` exports its provider and status extension (a built-in's entry exports one
// extension), and the harness offers its web tools for installing while a key is stored (keyed-tools.ts).
import { createTinfoil } from "./create.ts";

const built = createTinfoil();
export const TinfoilProvider = built.provider;
export const TinfoilStatus = built.extension;
export const TinfoilWeb = built.webExtension;
