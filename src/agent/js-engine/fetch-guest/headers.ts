// Guest-side WHATWG Headers: case-insensitive, combine-on-append, sorted-by-name
// iteration, with an iterator whose prototype chain is exactly
// custom -> %IteratorPrototype% (one hop), matching what a native iterable<> IDL
// binding produces (WPT headers-basic.any.js's checkIteratorProperties asserts
// this precisely; a generator's returned object has an extra GeneratorPrototype
// hop and fails it). Moved verbatim from the original injected source; types
// added. Unit-tested in Node (tests/fetch-guest-headers.test.ts) and bundled for
// QuickJS via the ?guest esbuild plugin.

type HeaderEntry = [string, string];
type IterKind = "key" | "value" | "entry";

interface HeadersIteratorState {
  _headers: Headers;
  _kind: IterKind;
  _index: number;
}

// %IteratorPrototype% has no public name in the guest; derive it once from a
// built-in array iterator, exactly the way the WPT test derives it.
const ITERATOR_PROTOTYPE = Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()));
const HEADERS_ITERATOR_PROTOTYPE = Object.create(ITERATOR_PROTOTYPE);
Object.defineProperty(HEADERS_ITERATOR_PROTOTYPE, "next", {
  value: function next(this: HeadersIteratorState): IteratorResult<string | HeaderEntry> {
    const sorted = this._headers._sortedEntries();
    if (this._index >= sorted.length) return { value: undefined, done: true };
    const [k, v] = sorted[this._index++];
    const value: string | HeaderEntry = this._kind === "key" ? k : this._kind === "value" ? v : [k, v];
    return { value, done: false };
  },
  writable: true,
  enumerable: true,
  configurable: true,
});

function makeHeadersIterator(headers: Headers, kind: IterKind): IterableIterator<string | HeaderEntry> {
  const it = Object.create(HEADERS_ITERATOR_PROTOTYPE) as HeadersIteratorState;
  it._headers = headers;
  it._kind = kind;
  it._index = 0;
  return it as unknown as IterableIterator<string | HeaderEntry>;
}

export class Headers {
  _m: Map<string, string>; // lowercased name -> combined value

  constructor(init?: unknown) {
    this._m = new Map();
    if (init === undefined) return;
    if (
      init !== null &&
      typeof init === "object" &&
      typeof (init as Record<symbol, unknown>)[Symbol.iterator] === "function"
    ) {
      for (const pair of init as Iterable<HeaderEntry>) {
        const [k, v] = pair;
        this.append(k, v);
      }
      return;
    }
    if (init !== null && typeof init === "object") {
      const rec = init as Record<string, string>;
      for (const k of Object.keys(rec)) this.append(k, rec[k]);
      return;
    }
    // Matches the WebIDL (sequence<sequence<ByteString>> or
    // record<ByteString, ByteString>) union conversion: neither alternative
    // accepts a non-object (or null), so it throws.
    throw new TypeError(
      "Failed to construct 'Headers': The provided value is not of type '(sequence<sequence<ByteString>> or record<ByteString, ByteString>)'",
    );
  }

  append(name: string, value: string): void {
    const k = String(name).toLowerCase(),
      v = String(value);
    this._m.set(k, this._m.has(k) ? this._m.get(k)! + ", " + v : v);
  }
  set(name: string, value: string): void {
    this._m.set(String(name).toLowerCase(), String(value));
  }
  get(name: string): string | null {
    const v = this._m.get(String(name).toLowerCase());
    return v === undefined ? null : v;
  }
  has(name: string): boolean {
    return this._m.has(String(name).toLowerCase());
  }
  delete(name: string): void {
    this._m.delete(String(name).toLowerCase());
  }
  forEach(cb: (value: string, key: string, parent: Headers) => void, thisArg?: unknown): void {
    for (const [k, v] of this._sortedEntries()) cb.call(thisArg, v, k, this);
  }
  // Freshly recomputed on every call (not cached) — the WPT
  // mutation-during-iteration tests rely on each iterator step observing the
  // *current* sorted header list, so append/delete calls made from inside a
  // for...of loop over this Headers are visible to later steps.
  _sortedEntries(): HeaderEntry[] {
    return Array.from(this._m.entries()).sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
  }
  entries(): IterableIterator<HeaderEntry> {
    return makeHeadersIterator(this, "entry") as unknown as IterableIterator<HeaderEntry>;
  }
  keys(): IterableIterator<string> {
    return makeHeadersIterator(this, "key") as unknown as IterableIterator<string>;
  }
  values(): IterableIterator<string> {
    return makeHeadersIterator(this, "value") as unknown as IterableIterator<string>;
  }
  [Symbol.iterator](): IterableIterator<HeaderEntry> {
    return makeHeadersIterator(this, "entry") as unknown as IterableIterator<HeaderEntry>;
  }
}

const KNOWN = new Set(["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS", "CONNECT", "TRACE"]);

export function normMethod(m: unknown): string {
  const u = String(m || "GET").toUpperCase();
  return KNOWN.has(u) ? u : String(m);
}
