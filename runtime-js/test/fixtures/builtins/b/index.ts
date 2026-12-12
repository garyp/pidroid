// Fixture: reports the extension its `pidroid:surface` instance was bound to.
import { apply, ext, update } from "pidroid:surface";

export { apply, ext };
export const hasUpdate = typeof update === "function";
