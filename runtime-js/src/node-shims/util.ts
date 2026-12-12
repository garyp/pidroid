import { unavailable } from "./_u.ts";
const u = unavailable("util");
// Called at module load by @anthropic-ai/sdk (skills.mjs): must be a harmless no-op.
export const promisify = (_fn: unknown) => u;
export default { promisify };
