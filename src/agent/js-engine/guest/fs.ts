// Guest fs surface — mirrors Node's fs/promises (async-only; Uint8Array, not
// Buffer). One readFile with an encoding option is the whole text-vs-binary
// story (design § 3). All text decode/encode happens here, guest-side; the
// host/Rust path is byte-only.
import { utf8DecodeStrict, utf8Encode } from "./codecs";
import { hostCall, toTightArrayBuffer } from "./host-call";

interface DirEntryMeta {
  name: string;
  isDir: boolean;
  isFile: boolean;
}
interface StatMeta {
  isDir: boolean;
  isFile: boolean;
  size: number;
}

function normalizeEncoding(options: unknown): "utf8" | null {
  const enc =
    typeof options === "string" ? options : (options as { encoding?: unknown } | null | undefined)?.encoding;
  if (enc == null) return null;
  const s = String(enc).toLowerCase();
  if (s === "utf8" || s === "utf-8") return "utf8";
  throw new TypeError('unsupported encoding: ' + String(enc) + ' (only "utf8" is supported)');
}

function dataToBytes(data: unknown): Uint8Array {
  if (typeof data === "string") return utf8Encode(data);
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  throw new TypeError("writeFile data must be a string, Uint8Array, or ArrayBuffer");
}

export const fs = {
  readFile: async (path: string, options?: unknown): Promise<Uint8Array | string> => {
    const encoding = normalizeEncoding(options);
    const { body } = await hostCall("readFile", [path]);
    const bytes = new Uint8Array(body ?? new ArrayBuffer(0));
    return encoding ? utf8DecodeStrict(bytes) : bytes;
  },
  writeFile: async (path: string, data: unknown): Promise<void> => {
    await hostCall("writeFile", [path], toTightArrayBuffer(dataToBytes(data)));
  },
  readdir: async (path: string, options?: unknown): Promise<unknown[]> => {
    const entries = (await hostCall("readdir", [path])).meta as DirEntryMeta[];
    if ((options as { withFileTypes?: unknown } | null | undefined)?.withFileTypes) {
      return entries.map((e) => ({
        name: e.name,
        isDirectory: () => e.isDir,
        isFile: () => e.isFile,
      }));
    }
    return entries.map((e) => e.name);
  },
  stat: async (path: string): Promise<unknown> => {
    const s = (await hostCall("stat", [path])).meta as StatMeta;
    return { size: s.size, isDirectory: () => s.isDir, isFile: () => s.isFile };
  },
  exists: async (path: string): Promise<boolean> => (await hostCall("exists", [path])).meta as boolean,
  // The sandbox driver is create_dir_all, so mkdir is always recursive; the
  // options bag is accepted for Node-shape compatibility.
  mkdir: async (path: string, _options?: unknown): Promise<void> => {
    await hostCall("mkdir", [path]);
  },
  glob: async (pattern: string, cwd?: string): Promise<string[]> =>
    (await hostCall("glob", [pattern, cwd ?? null])).meta as string[],
};
