// Guest-side spec-subset WHATWG FormData: an ordered list of (name, value,
// filename?) entries, plus multipart/form-data serialization to bytes for
// fetch() request bodies (messages.ts's bodyInitToBytes / Content-Type
// defaulting call into formDataContentType/formDataToBytes below). Unit-
// tested in Node (tests/fetch-guest-formdata.test.ts) and bundled for QuickJS
// via the ?guest esbuild plugin. See docs/superpowers/plans/2026-05-17-
// pidroid-phases-overview.md Phase 2C task 5.
import { concatBytes } from "./bytes";
import { utf8Encode } from "./codecs";
import { Blob, File } from "./blob";

type FormDataValue = string | Blob;

interface FormDataEntry {
  name: string;
  value: FormDataValue;
  filename?: string;
}

function toEntry(name: unknown, value: unknown, filename?: unknown): FormDataEntry {
  const n = String(name);
  if (value instanceof Blob) {
    return { name: n, value, filename: filename !== undefined ? String(filename) : undefined };
  }
  // Spec note (not enforced here): per WebIDL, the 3-arg
  // append(name, value, filename) overload only exists for a Blob value — a
  // string value with a filename argument isn't a valid overload and a strict
  // implementation would throw. This spec-subset just ignores the extra
  // argument for a string value rather than throwing.
  return { name: n, value: String(value) };
}

export class FormData {
  _entries: FormDataEntry[];
  // Boundary is generated lazily and memoized on the FormData instance itself
  // (not per-serialize call): messages.ts computes the Content-Type header —
  // which embeds the boundary — at Request/Response construction time, while
  // entry.ts's fetch() serializes the actual multipart bytes later, when the
  // request is actually sent (bodyInitToBytes is called from fetch(), not the
  // constructor). Both computations MUST agree on the same boundary, so the
  // first of the two calls generates it and the other reuses the cached value
  // via boundaryFor() below — never re-derive a fresh boundary in more than
  // one place for the same FormData.
  _boundary?: string;

  constructor() {
    // No HTMLFormElement constructor arg — the guest has no DOM, so FormData
    // always starts empty (unlike the browser's `new FormData(formEl)`).
    this._entries = [];
  }

  append(name: unknown, value: unknown, filename?: unknown): void {
    this._entries.push(toEntry(name, value, filename));
  }

  set(name: unknown, value: unknown, filename?: unknown): void {
    const n = String(name);
    const entry = toEntry(name, value, filename);
    let replaced = false;
    const next: FormDataEntry[] = [];
    for (const e of this._entries) {
      if (e.name !== n) {
        next.push(e);
      } else if (!replaced) {
        next.push(entry);
        replaced = true;
      }
      // else: drop — set() replaces ALL existing entries for this name.
    }
    if (!replaced) next.push(entry);
    this._entries = next;
  }

  get(name: unknown): FormDataValue | null {
    const n = String(name);
    const e = this._entries.find((e) => e.name === n);
    return e ? e.value : null;
  }

  getAll(name: unknown): FormDataValue[] {
    const n = String(name);
    return this._entries.filter((e) => e.name === n).map((e) => e.value);
  }

  has(name: unknown): boolean {
    const n = String(name);
    return this._entries.some((e) => e.name === n);
  }

  delete(name: unknown): void {
    const n = String(name);
    this._entries = this._entries.filter((e) => e.name !== n);
  }

  forEach(cb: (value: FormDataValue, key: string, parent: FormData) => void, thisArg?: unknown): void {
    for (const e of this._entries) cb.call(thisArg, e.value, e.name, this);
  }

  *entries(): IterableIterator<[string, FormDataValue]> {
    for (const e of this._entries) yield [e.name, e.value];
  }
  *keys(): IterableIterator<string> {
    for (const e of this._entries) yield e.name;
  }
  *values(): IterableIterator<FormDataValue> {
    for (const e of this._entries) yield e.value;
  }
  [Symbol.iterator](): IterableIterator<[string, FormDataValue]> {
    return this.entries();
  }
}

let boundaryCounter = 0;

function generateBoundary(): string {
  if (typeof Math !== "undefined" && typeof Math.random === "function") {
    // High-entropy boundary. Probed directly in the QuickJS release-sync
    // guest VM (see task-5-report.md): Math.random IS available there. Four
    // random base-36 segments give comfortably enough entropy that a part's
    // own bytes colliding with the literal boundary line is not a realistic
    // concern.
    let s = "";
    for (let i = 0; i < 4; i++) s += Math.random().toString(36).slice(2);
    return "PiDroidFormBoundary" + s;
  }
  // Fallback for a hypothetical future guest build without Math.random: a
  // monotonic counter plus a fixed prefix. Collision risk is real but low —
  // it only bites if a part's bytes happen to contain this exact literal
  // boundary line, which a counter (vs. random entropy) cannot rule out as
  // confidently. No timers/crypto are available to do better without one.
  return "PiDroidFormBoundaryCounter" + boundaryCounter++;
}

function boundaryFor(fd: FormData): string {
  if (fd._boundary === undefined) fd._boundary = generateBoundary();
  return fd._boundary;
}

/** The Content-Type header value (with boundary) for a FormData request body. */
export function formDataContentType(fd: FormData): string {
  return "multipart/form-data; boundary=" + boundaryFor(fd);
}

// Per the multipart/form-data serialization algorithm (WHATWG, "Returning
// submitted form data"): normalize CR/LF to CRLF, then percent-encode CRLF
// and double-quote so a part's name/filename can't break out of the
// Content-Disposition quoted-string or inject a spurious boundary line.
function escapeMultipartValue(value: string): string {
  return value.replace(/\r\n|\r|\n/g, "\r\n").replace(/\r\n/g, "%0D%0A").replace(/"/g, "%22");
}

/** Serializes a FormData to multipart/form-data bytes, using its memoized boundary. */
export function formDataToBytes(fd: FormData): Uint8Array {
  const boundary = boundaryFor(fd);
  const chunks: Uint8Array[] = [];
  const push = (s: string): void => {
    chunks.push(utf8Encode(s));
  };
  for (const e of fd._entries) {
    push("--" + boundary + "\r\n");
    if (e.value instanceof Blob) {
      const filename =
        e.filename !== undefined ? e.filename : e.value instanceof File ? e.value.name : "blob";
      push(
        'Content-Disposition: form-data; name="' +
          escapeMultipartValue(e.name) +
          '"; filename="' +
          escapeMultipartValue(filename) +
          '"\r\n',
      );
      if (e.value.type) push("Content-Type: " + e.value.type + "\r\n");
      push("\r\n");
      chunks.push(e.value._bytes);
      push("\r\n");
    } else {
      push('Content-Disposition: form-data; name="' + escapeMultipartValue(e.name) + '"\r\n\r\n');
      push(e.value);
      push("\r\n");
    }
  }
  push("--" + boundary + "--\r\n");
  return concatBytes(chunks);
}
