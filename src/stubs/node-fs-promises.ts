// node:fs/promises shim — delegates the methods that pi-coding-agent's
// SessionManager.list() actually uses to the OPFS-backed sync stub, wrapped
// in a promise. Everything else throws an actionable error so genuine
// unhandled I/O surfaces loudly.

import * as fsSync from "./node-fs";

const notAvailable = (name: string) => (): never => {
  throw new Error(`node:fs/promises.${name} is not available — I/O must go through Operations interfaces`);
};

export async function readFile(path: string, options?: { encoding?: string } | string): Promise<Uint8Array | string> {
  return fsSync.readFileSync(path, options as never) as Uint8Array | string;
}

export async function writeFile(
  path: string,
  data: string | Uint8Array,
  options?: { encoding?: string },
): Promise<void> {
  fsSync.writeFileSync(path, data, options as never);
}

export async function mkdir(
  path: string,
  options?: { recursive?: boolean; mode?: number },
): Promise<void> {
  fsSync.mkdirSync(path, options as never);
}

export async function readdir(
  path: string,
  options?: { withFileTypes?: boolean },
): Promise<unknown[]> {
  return fsSync.readdirSync(path, options as never) as unknown[];
}

export async function stat(path: string): Promise<unknown> {
  return fsSync.statSync(path);
}

export async function unlink(path: string): Promise<void> {
  fsSync.unlinkSync(path);
}

export async function rm(path: string, options?: { recursive?: boolean; force?: boolean }): Promise<void> {
  fsSync.rmSync(path, options as never);
}

export async function realpath(path: string): Promise<string> {
  return fsSync.realpathSync(path);
}

export const access = notAvailable("access");
export const open = notAvailable("open");
export const lstat = notAvailable("lstat");
export const rename = notAvailable("rename");
export const readlink = notAvailable("readlink");
export const copyFile = notAvailable("copyFile");
export const chmod = notAvailable("chmod");
export const writeFileAtomic = notAvailable("writeFileAtomic");

export default { readFile, writeFile, mkdir, stat, access, readdir, rm, realpath, open, lstat, rename, readlink, unlink, copyFile, chmod };
