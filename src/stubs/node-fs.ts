const notAvailable = (name: string) => (): never => {
  throw new Error(`node:fs.${name} is not available — I/O must go through Operations interfaces`);
};

export const readFileSync = notAvailable("readFileSync");
export const writeFileSync = notAvailable("writeFileSync");
export const mkdirSync = notAvailable("mkdirSync");
export const existsSync = notAvailable("existsSync");
export const readdirSync = notAvailable("readdirSync");
export const statSync = notAvailable("statSync");
export const lstatSync = notAvailable("lstatSync");
export const rmSync = notAvailable("rmSync");
export const copyFileSync = notAvailable("copyFileSync");
export const accessSync = notAvailable("accessSync");
export const createWriteStream = notAvailable("createWriteStream");
export const createReadStream = notAvailable("createReadStream");
export const readFile = notAvailable("readFile");
export const writeFile = notAvailable("writeFile");
export const mkdir = notAvailable("mkdir");
export const stat = notAvailable("stat");
export const lstat = notAvailable("lstat");
export const access = notAvailable("access");
export const readdir = notAvailable("readdir");
export const rm = notAvailable("rm");
export const realpathSync = Object.assign(notAvailable("realpathSync"), {
  native: notAvailable("realpathSync.native"),
});
export const chmodSync = notAvailable("chmodSync");
export const renameSync = notAvailable("renameSync");
export const open = notAvailable("open");
export const watch = notAvailable("watch");
// fs.constants — used for file access mode checks (F_OK, R_OK, W_OK, X_OK)
export const constants = { F_OK: 0, R_OK: 4, W_OK: 2, X_OK: 1 };
export const promises = {
  readFile: notAvailable("promises.readFile"),
  writeFile: notAvailable("promises.writeFile"),
  mkdir: notAvailable("promises.mkdir"),
  stat: notAvailable("promises.stat"),
  access: notAvailable("promises.access"),
  readdir: notAvailable("promises.readdir"),
  rm: notAvailable("promises.rm"),
};
export default {
  readFileSync, writeFileSync, mkdirSync, existsSync, readdirSync, statSync,
  lstatSync, rmSync, copyFileSync, accessSync, createWriteStream, createReadStream,
  readFile, writeFile, mkdir, stat, lstat, access, readdir, rm, realpathSync,
  chmodSync, renameSync, open, watch, constants, promises,
};
