// Guest-side spec-subset WHATWG FormData: an ordered list of (name, value,
// filename?) entries, plus multipart/form-data serialization to bytes for
// fetch() request bodies (messages.ts's bodyInitToBytes / Content-Type
// defaulting call into formDataContentType/formDataToBytes below). Unit-
// tested in Node (tests/fetch-guest-formdata.test.ts) and bundled for QuickJS
// via the ?guest esbuild plugin. See docs/superpowers/plans/2026-05-17-
// pidroid-phases-overview.md Phase 2C task 5.
import { concatBytes } from "./bytes";
import { utf8Decode, utf8Encode } from "./codecs";
import { Blob, File } from "./blob";

type FormDataValue = string | Blob;

interface FormDataEntry {
  name: string;
  value: FormDataValue;
  filename?: string;
}

// entries()/keys()/values() iterator shape, mirroring guest/headers.ts's
// %IteratorPrototype%-derived approach exactly (see that file's header
// comment for the WPT rationale: a plain generator's returned object has an
// extra GeneratorPrototype hop in its prototype chain that a native
// iterable<> IDL binding does not have — headers-basic.any.js's
// checkIteratorProperties asserts against precisely that extra hop). No
// vendored FormData WPT file exercises this in this repo yet, but there's no
// reason for FormData's iterators to have a different shape than Headers'.
type FormDataIterKind = "key" | "value" | "entry";

interface FormDataIteratorState {
  _form: FormData;
  _kind: FormDataIterKind;
  _index: number;
}

const FORMDATA_ITERATOR_PROTOTYPE = Object.create(
  Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]())),
);
Object.defineProperty(FORMDATA_ITERATOR_PROTOTYPE, "next", {
  value: function next(this: FormDataIteratorState): IteratorResult<string | FormDataValue | [string, FormDataValue]> {
    // Reads `_form._entries` fresh on every call (not a snapshot captured at
    // iterator-creation time) — same "observe current state" intent as
    // headers.ts's `_sortedEntries()` recompute.
    const entries = this._form._entries;
    if (this._index >= entries.length) return { value: undefined, done: true };
    const e = entries[this._index++];
    const value: string | FormDataValue | [string, FormDataValue] =
      this._kind === "key" ? e.name : this._kind === "value" ? e.value : [e.name, e.value];
    return { value, done: false };
  },
  writable: true,
  enumerable: true,
  configurable: true,
});

function makeFormDataIterator(
  form: FormData,
  kind: FormDataIterKind,
): IterableIterator<string | FormDataValue | [string, FormDataValue]> {
  const it = Object.create(FORMDATA_ITERATOR_PROTOTYPE) as FormDataIteratorState;
  it._form = form;
  it._kind = kind;
  it._index = 0;
  return it as unknown as IterableIterator<string | FormDataValue | [string, FormDataValue]>;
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

  entries(): IterableIterator<[string, FormDataValue]> {
    return makeFormDataIterator(this, "entry") as unknown as IterableIterator<[string, FormDataValue]>;
  }
  keys(): IterableIterator<string> {
    return makeFormDataIterator(this, "key") as unknown as IterableIterator<string>;
  }
  values(): IterableIterator<FormDataValue> {
    return makeFormDataIterator(this, "value") as unknown as IterableIterator<FormDataValue>;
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

// ---- Parsing (the Body.formData() consume path in messages.ts) ----
//
// The WHATWG "parse a body" step for FormData branches on the owner's
// Content-Type: `application/x-www-form-urlencoded` -> the url-encoded parser,
// `multipart/form-data` -> the multipart parser, anything else -> throw
// TypeError. Both parsers here are the guest-subset inverse of the
// serialization above; they REJECT (throw TypeError) rather than best-effort on
// malformed input, matching native fetch (e.g. an empty body with a multipart
// Content-Type has no boundary occurrence and throws).

/** Extract the `boundary` parameter from a multipart/form-data Content-Type (quoted or bare); null if absent. */
export function boundaryFromContentType(ct: string): string | null {
  const m = /boundary\s*=\s*("([^"]*)"|([^";,\s]+))/i.exec(ct);
  if (!m) return null;
  return m[2] !== undefined ? m[2] : m[3];
}

// Reverse of escapeMultipartValue's %0D%0A / %22 encoding of a part's
// name/filename (the only two escapes the serializer emits).
function unescapeMultipartValue(value: string): string {
  return value.replace(/%0D%0A/g, "\r\n").replace(/%22/g, '"');
}

/** First index of `needle` in `haystack` at or after `from`, or -1. */
function indexOfBytes(haystack: Uint8Array, needle: Uint8Array, from: number): number {
  const last = haystack.length - needle.length;
  outer: for (let i = from; i <= last; i++) {
    for (let j = 0; j < needle.length; j++) {
      if (haystack[i + j] !== needle[j]) continue outer;
    }
    return i;
  }
  return -1;
}

/** Parse `application/x-www-form-urlencoded` bytes into a FormData (empty input -> empty FormData). */
export function parseUrlencoded(input: string): FormData {
  const fd = new FormData();
  const decode = (s: string): string => {
    try {
      return decodeURIComponent(s.replace(/\+/g, " "));
    } catch {
      // Per the url-encoded parser, an undecodable %-sequence is left as-is
      // rather than throwing (the whole parse must not fail on one bad byte).
      return s.replace(/\+/g, " ");
    }
  };
  for (const pair of input.split("&")) {
    if (pair === "") continue;
    const eq = pair.indexOf("=");
    const name = eq < 0 ? pair : pair.slice(0, eq);
    const value = eq < 0 ? "" : pair.slice(eq + 1);
    fd.append(decode(name), decode(value));
  }
  return fd;
}

// Parse the Content-Disposition line's name= / filename= parameters for one part.
function parsePartDisposition(headerText: string): { name: string; filename?: string } {
  for (const line of headerText.split("\r\n")) {
    if (!/^content-disposition\s*:/i.test(line)) continue;
    const nameMatch = /;\s*name="([^"]*)"/i.exec(line);
    if (!nameMatch) break;
    const filenameMatch = /;\s*filename="([^"]*)"/i.exec(line);
    return {
      name: unescapeMultipartValue(nameMatch[1]),
      filename: filenameMatch ? unescapeMultipartValue(filenameMatch[1]) : undefined,
    };
  }
  throw new TypeError("Could not parse content as FormData: part missing a Content-Disposition name");
}

/**
 * Parse `multipart/form-data` bytes into a FormData. Throws TypeError if the
 * boundary is never found (e.g. an empty body) or a part is malformed — the
 * native "parse a body" failure mode WPT (response/request-consume-empty)
 * asserts for a multipart Content-Type over an absent/empty body.
 */
export function parseMultipart(bytes: Uint8Array, boundary: string): FormData {
  const fd = new FormData();
  const delim = utf8Encode("--" + boundary);
  let pos = indexOfBytes(bytes, delim, 0);
  if (pos < 0) throw new TypeError("Could not parse content as FormData: boundary not found");
  pos += delim.length;
  const sep = utf8Encode("\r\n\r\n");
  for (;;) {
    // Directly after a delimiter: a closing "--" ends the body; otherwise a
    // CRLF precedes the next part's headers.
    if (bytes[pos] === 0x2d && bytes[pos + 1] === 0x2d) break;
    if (bytes[pos] === 0x0d && bytes[pos + 1] === 0x0a) pos += 2;
    const next = indexOfBytes(bytes, delim, pos);
    if (next < 0) throw new TypeError("Could not parse content as FormData: unterminated part");
    // The CRLF immediately before the next "--boundary" belongs to the
    // delimiter, not the part body — strip it.
    let partEnd = next;
    if (partEnd >= 2 && bytes[partEnd - 2] === 0x0d && bytes[partEnd - 1] === 0x0a) partEnd -= 2;
    const part = bytes.subarray(pos, partEnd);
    const headerEnd = indexOfBytes(part, sep, 0);
    if (headerEnd < 0) throw new TypeError("Could not parse content as FormData: malformed part");
    const { name, filename } = parsePartDisposition(utf8Decode(part.subarray(0, headerEnd)));
    const body = part.subarray(headerEnd + sep.length);
    if (filename !== undefined) {
      fd.append(name, new File([body], filename), filename);
    } else {
      fd.append(name, utf8Decode(body));
    }
    pos = next + delim.length;
  }
  return fd;
}
