const notAvailable = (name: string) => (): never => {
  throw new Error(`child_process.${name} is not available in the browser`);
};

export const spawn = notAvailable("spawn");
export const spawnSync = notAvailable("spawnSync");
export const exec = notAvailable("exec");
export const execSync = notAvailable("execSync");
export const execFile = notAvailable("execFile");
export const fork = notAvailable("fork");

export default { spawn, spawnSync, exec, execSync, execFile, fork };
