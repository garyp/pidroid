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
  // Writers as `core/pidroid-core/src/vfs/writers.rs` has them: in place, or for `replace` beside the file until the commit.
  const writers = new Map();
  let nextId = 1;
  const openWriter = ({ path: p, flag }) => {
    const at = real(p);
    const failed = (code, message) => Object.assign(new Error(`${p}: ${message}`), { vfs: code });
    if (fs.statSync(at, { throwIfNoEntry: false })?.isDirectory()) throw failed("is_directory", "is a directory");
    if (flag === "wx" && fs.existsSync(at)) throw failed("invalid", "already exists");
    const id = nextId++;
    const staged = flag === "replace" ? `${root}/staged-${id}` : undefined;
    writers.set(id, { fd: fs.openSync(staged ?? at, staged ? "w" : flag), at, staged, append: flag === "a", path: p });
    return { id, staged: staged !== undefined };
  };
  const readWriter = (w, a) => {
    const b = new Uint8Array(a.length);
    return b.slice(0, fs.readSync(w.fd, b, 0, a.length, a.offset));
  };
  const fns = {
    vfs_info: a => info(a.path),
    vfs_exists: a => fs.existsSync(real(a.path)),
    vfs_list: a => fs.readdirSync(real(a.path)).map(n => info(path.posix.join(a.path, n))),
    vfs_open_reader: a => {
      const id = nextId++;
      fs.readFileSync(real(a.path));
      readers.set(id, real(a.path));
      return { id };
    },
    vfs_open_writer: openWriter,
    vfs_writer_write: a => {
      const w = writers.get(a.id);
      fs.writeSync(w.fd, a.data, 0, a.data.length, w.append ? null : a.offset);
      return {};
    },
    vfs_writer_close: a => {
      const w = writers.get(a.id);
      if (!w) return {};
      writers.delete(a.id);
      fs.closeSync(w.fd);
      if (w.staged && a.commit) fs.renameSync(w.staged, w.at);
      else if (w.staged) fs.rmSync(w.staged);
      return {};
    },
    vfs_reader_info: a => {
      if (writers.has(a.id)) {
        const s = fs.fstatSync(writers.get(a.id).fd);
        return { name: "", path: "", kind: "file", size: s.size, mtimeMs: s.mtimeMs };
      }
      const s = fs.statSync(readers.get(a.id));
      return { name: "", path: "", kind: "file", size: s.size, mtimeMs: s.mtimeMs };
    },
    vfs_reader_read: a => writers.has(a.id) ? readWriter(writers.get(a.id), a) : new Uint8Array(fs.readFileSync(readers.get(a.id)).subarray(a.offset, a.offset + a.length)),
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
        result = { ok: false, error: { code: e.vfs ?? CODES[e.code] ?? "unknown", message: e.message } };
      }
      return encode(result);
    };
  }
  Object.defineProperty(table, "openFiles", { get: () => readers.size + writers.size });
  return table;
}
