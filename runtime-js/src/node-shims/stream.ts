import { unavailable } from "./_u.ts";
const u = unavailable("stream");
export const Readable = { fromWeb: u };
export const promises = { pipeline: u };
export default { Readable, promises };
