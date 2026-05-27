// tests/helpers/opfs-shim.ts
//
// In-memory async-OPFS shim for unit tests. Vitest's node env doesn't ship
// with OPFS; we install a Map-backed substitute that satisfies the subset
// of the async DOM API the migration uses.

type Tree = Map<string, Uint8Array | Tree>;

const ROOT: Tree = new Map();

export function installOpfsTestShim(): void {
  ROOT.clear();
  const navAny = globalThis.navigator ??= {} as Navigator;
  (navAny as any).storage = {
    async getDirectory() {
      return makeDirHandle(ROOT, []);
    },
    async persist() { return true; },
  };
}

function pathParts(path: string): string[] {
  return path.replace(/^\/+/, "").split("/").filter(Boolean);
}

function lookup(parts: string[]): Uint8Array | Tree | undefined {
  let node: Uint8Array | Tree = ROOT;
  for (const p of parts) {
    if (!(node instanceof Map)) return undefined;
    const next = node.get(p);
    if (next === undefined) return undefined;
    node = next;
  }
  return node;
}

function ensureDir(parts: string[]): Tree {
  let node: Tree = ROOT;
  for (const p of parts) {
    let next = node.get(p);
    if (!next) {
      next = new Map();
      node.set(p, next);
    }
    if (!(next instanceof Map)) {
      throw new Error(`opfs-shim: ${p} exists as file, not dir`);
    }
    node = next;
  }
  return node;
}

function makeDirHandle(node: Tree, prefix: string[]): any {
  return {
    kind: "directory",
    async getDirectoryHandle(name: string, opts?: { create?: boolean }) {
      let next = node.get(name);
      if (!next) {
        if (!opts?.create) throw new DOMException("NotFoundError", "NotFoundError");
        next = new Map();
        node.set(name, next);
      }
      if (!(next instanceof Map)) throw new DOMException("TypeMismatchError", "TypeMismatchError");
      return makeDirHandle(next, [...prefix, name]);
    },
    async getFileHandle(name: string, opts?: { create?: boolean }) {
      let entry = node.get(name);
      if (!entry) {
        if (!opts?.create) throw new DOMException("NotFoundError", "NotFoundError");
        entry = new Uint8Array(0);
        node.set(name, entry);
      }
      if (entry instanceof Map) throw new DOMException("TypeMismatchError", "TypeMismatchError");
      return makeFileHandle(node, name);
    },
    async removeEntry(name: string) {
      if (!node.has(name)) throw new DOMException("NotFoundError", "NotFoundError");
      node.delete(name);
    },
    async *entries() {
      for (const [name, child] of node) {
        yield [name, child instanceof Map ? makeDirHandle(child, [...prefix, name]) : makeFileHandle(node, name)];
      }
    },
  };
}

function makeFileHandle(parent: Tree, name: string): any {
  return {
    kind: "file",
    async getFile() {
      const data = parent.get(name) as Uint8Array;
      return { arrayBuffer: async () => data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) };
    },
    async createWritable() {
      let buf = new Uint8Array(0);
      return {
        async write(chunk: BufferSource | string) {
          const bytes = typeof chunk === "string"
            ? new TextEncoder().encode(chunk)
            : chunk instanceof ArrayBuffer ? new Uint8Array(chunk)
            : new Uint8Array(chunk.buffer as ArrayBuffer, chunk.byteOffset, chunk.byteLength);
          buf = bytes;
        },
        async close() {
          parent.set(name, buf);
        },
      };
    },
  };
}

export async function opfsWrite(path: string, bytes: Uint8Array): Promise<void> {
  const parts = pathParts(path);
  const dir = ensureDir(parts.slice(0, -1));
  dir.set(parts[parts.length - 1]!, bytes);
}

export async function opfsRead(path: string): Promise<Uint8Array> {
  const node = lookup(pathParts(path));
  if (!node || node instanceof Map) throw new Error(`opfs-shim: not a file: ${path}`);
  return node;
}

export async function opfsExists(path: string): Promise<boolean> {
  return lookup(pathParts(path)) !== undefined;
}
