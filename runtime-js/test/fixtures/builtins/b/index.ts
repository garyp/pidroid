// Fixture: reports the extension its `pidroid:surface` instance was bound to.
import { ext, update } from "pidroid:surface";

export { ext };
export const hasUpdate = typeof update === "function";
