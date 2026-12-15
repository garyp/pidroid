// Host functions `vfs_*` (what `VfsExecutionEnv` calls) answered from a Node directory: the VFS path `/files/x` is
// `<root>/files/x`. Only the calls an isomorphic-git round trip needs are implemented. Results use the host's
// `{ ok, value | error }` shape; byte buffers cross as `boundary.ts` encodes them.
import fs from "node:fs";
import path from "node:path";
import { decode, encode } from "../../src/boundary.ts";

const CODES = { ENOENT: "not_found", ENOTDIR: "not_directory", EISDIR: "is_directory", EACCES: "permission_denied" };

export function vfsHostOver(root) {
  const real = p => path.join(root, p);
  const info = p => {
    const s = fs.statSync(real(p));
    return { name: path.basename(p), path: p, kind: s.isDirectory() ? "directory" : "file", size: s.size, mtimeMs: s.mtimeMs };
  };
  const readers = new Map();
  let nextId = 1;
  const fns = {
    vfs_info: a => info(a.path),
    vfs_exists: a => fs.existsSync(real(a.path)),
    vfs_list: a => fs.readdirSync(real(a.path)).map(n => info(path.posix.join(a.path, n))),
    vfs_open_reader: a => {
      const id = nextId++;
      readers.set(id, real(a.path));
      fs.readFileSync(real(a.path));
      return { id };
    },
    vfs_reader_info: a => {
      const s = fs.statSync(readers.get(a.id));
      return { name: "", path: "", kind: "file", size: s.size, mtimeMs: s.mtimeMs };
    },
    vfs_reader_read: a => new Uint8Array(fs.readFileSync(readers.get(a.id)).subarray(a.offset, a.offset + a.length)),
    vfs_reader_close: a => (readers.delete(a.id), {}),
    vfs_write: a => (fs[a.append ? "appendFileSync" : "writeFileSync"](real(a.path), a.data), {}),
    vfs_mkdir: a => (fs.mkdirSync(real(a.path), { recursive: a.recursive }), {}),
    vfs_remove: a => (fs.rmSync(real(a.path), { recursive: a.recursive, force: a.force }), {}),
  };
  const table = {};
  for (const [name, f] of Object.entries(fns)) {
    table[name] = async (json, bufs) => {
      let result;
      try {
        result = { ok: true, value: f(decode(json, bufs)) };
      } catch (e) {
        result = { ok: false, error: { code: CODES[e.code] ?? "unknown", message: e.message } };
      }
      return encode(result);
    };
  }
  return table;
}
