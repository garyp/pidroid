// `pako` as isomorphic-git gets it (build-config.json `shims`), with a cap on what one object inflates to. A pack says
// how large each object is and isomorphic-git holds it to that, but nothing bounds what it says: a few hundred KB from
// a hostile server can name an object larger than the runtime's heap, or one that takes it past its CPU budget to
// inflate, and either ends the runtime. isomorphic-git 1.45.16 inflates everything it reads through pako: its
// `DecompressionStream` path is never taken.
//
// `applyDelta` builds an object from a delta without pako, so a patch of it asks `checkObjectSize` first.
import pako from "pako/index.js";

/** The most bytes one object may inflate to. */
export const MAX_INFLATED_BYTES = 16 << 20;

export class ObjectTooLargeError extends Error {
  override name = "ObjectTooLargeError";
  constructor() {
    super(`A file in the repository is over ${MAX_INFLATED_BYTES >> 20} MB, too large for PiDroid to read.`);
  }
}

/** Refuses an object of `size` bytes, for what isomorphic-git builds without pako (build-config.json `patches`). */
export function checkObjectSize(size: number): void {
  if (size > MAX_INFLATED_BYTES) throw new ObjectTooLargeError();
}

/** pako's `Inflate`, which refuses to emit more than [`MAX_INFLATED_BYTES`], whatever `onData` it is given. */
class Inflate extends pako.Inflate {
  constructor(options?: object) {
    super(options);
    let produced = 0;
    let sink = this.onData;
    const capped = (chunk: Uint8Array) => {
      produced += chunk.length;
      if (produced > MAX_INFLATED_BYTES) throw new ObjectTooLargeError();
      sink.call(this, chunk);
    };
    // The caller assigns `onData` after construction; the cap stays in front of it.
    Object.defineProperty(this, "onData", { get: () => capped, set: next => void (sink = next) });
  }
}

/** pako's one-shot `inflate`, under the same cap. */
function inflate(input: Uint8Array, options?: object) {
  const inflator = new Inflate(options);
  inflator.push(input, true);
  if (inflator.err) throw inflator.msg || `zlib error ${inflator.err}`;
  return inflator.result;
}

export default { ...pako, Inflate, inflate };
