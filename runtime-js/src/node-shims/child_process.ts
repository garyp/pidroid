import { unavailable } from "./_u.ts";
const u = unavailable("child_process");
export const spawn = u;
export const spawnSync = u;
export const execFile = u;
export default { spawn, spawnSync, execFile };
