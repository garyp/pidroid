// Fixture: reports the extension its `pidroid:db` instance was bound to.
import { ext, open } from "pidroid:db";

export { ext };
export const hasOpen = typeof open === "function";
