// `node:path`, for PiDroid's JS and installed extensions: Node's posix functions (`path-browserify`, Node's own code),
// over VFS paths. There is no process and so no working directory: `resolve` starts at `/` when no argument is
// absolute. Of `win32` only `isAbsolute` is here, a pure string check that `@a2ui/agent` makes of each skill file name.
import browserify from "path-browserify";

export interface ParsedPath {
  root: string;
  dir: string;
  base: string;
  ext: string;
  name: string;
}

export interface PosixPath {
  resolve(...paths: string[]): string;
  join(...paths: string[]): string;
  normalize(path: string): string;
  isAbsolute(path: string): boolean;
  relative(from: string, to: string): string;
  dirname(path: string): string;
  basename(path: string, suffix?: string): string;
  extname(path: string): string;
  parse(path: string): ParsedPath;
  format(path: Partial<ParsedPath>): string;
  readonly sep: "/";
  readonly delimiter: ":";
  readonly posix: PosixPath;
  readonly win32: { isAbsolute(path: string): boolean };
}

const b = browserify as Omit<PosixPath, "posix" | "win32">;

export const resolve = (...paths: string[]): string => b.resolve("/", ...paths);
export const relative = (from: string, to: string): string => b.relative(resolve(from), resolve(to));
export const { join, normalize, isAbsolute, dirname, basename, extname, parse, format } = b;
export const sep = "/";
export const delimiter = ":";
export const win32 = { isAbsolute: (path: string): boolean => /^(?:[\\/]|[A-Za-z]:[\\/])/.test(path) };

const path = {
  resolve, join, normalize, isAbsolute, relative, dirname, basename, extname, parse, format, sep, delimiter, win32,
} as unknown as PosixPath & { posix: PosixPath };
(path as { posix: PosixPath }).posix = path;
export const posix: PosixPath = path;
export default path;
