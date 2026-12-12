import { unavailable } from "./_u.ts";
const u = unavailable("path");
// Pure string checks, not file system calls: `@a2ui/agent`'s `Skill` constructor validates each skill file name with
// `path.posix.isAbsolute` and `path.win32.isAbsolute` (`validateSkillFilename`), and the a2ui built-in generates its skill
// in the runtime (`describeDerived().skills`, Phase 7 Task 8a). Node's own definitions.
const posixIsAbsolute = (p: string): boolean => p.length > 0 && p.charCodeAt(0) === 47;
const win32IsAbsolute = (p: string): boolean => /^(?:[\\/]|[A-Za-z]:[\\/])/.test(p);
export const join = u;
export const dirname = u;
export const resolve = u;
export const isAbsolute = posixIsAbsolute;
export const basename = u;
export const relative = u;
export const sep = "/";
export const delimiter = ":";
export const posix = { isAbsolute: posixIsAbsolute };
export const win32 = { isAbsolute: win32IsAbsolute };
export default { join, dirname, resolve, isAbsolute, basename, relative, sep, delimiter, posix, win32 };
