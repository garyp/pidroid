const notAvailable = (name: string) => (): never => {
  throw new Error(`node:fs/promises.${name} is not available — I/O must go through Operations interfaces`);
};

export const readFile = notAvailable("readFile");
export const writeFile = notAvailable("writeFile");
export const mkdir = notAvailable("mkdir");
export const stat = notAvailable("stat");
export const access = notAvailable("access");
export const readdir = notAvailable("readdir");
export const rm = notAvailable("rm");
export const realpath = notAvailable("realpath");
export const open = notAvailable("open");
export const lstat = notAvailable("lstat");
export const rename = notAvailable("rename");
export const readlink = notAvailable("readlink");
export const unlink = notAvailable("unlink");
export const copyFile = notAvailable("copyFile");
export const chmod = notAvailable("chmod");
export const writeFileAtomic = notAvailable("writeFileAtomic");

export default { readFile, writeFile, mkdir, stat, access, readdir, rm, realpath, open, lstat, rename, readlink, unlink, copyFile, chmod };
