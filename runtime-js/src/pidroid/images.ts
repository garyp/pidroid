// `pidroid:images`: the processor PiDroid's own `read` and attachments prepare images with (src/image-processor.ts),
// for an extension whose tools read or return images.
import type { ImageProcessor } from "@earendil-works/pi-durable/tools";
import { hostImageProcessor, MAX_IMAGE_BYTES } from "../image-processor.ts";
import { ReadSlots } from "../iso-fs.ts";

// The converter takes one image at a time for all of PiDroid (core/pidroid-core/src/images.rs). Each extension sends it
// one call at once, so the attachments, `read` and media wait behind at most one image of each extension.
const turnsOf = new Map<string, ReadSlots>();

function boundProcessor(ext: string): ImageProcessor {
  let turns = turnsOf.get(ext);
  if (!turns) turnsOf.set(ext, (turns = new ReadSlots(1)));
  const own = turns;
  // A new object, so that nothing an extension does to it reaches the processor others use.
  return Object.freeze({
    prepare: (...args: Parameters<ImageProcessor["prepare"]>) =>
      own.run(undefined, "", () => hostImageProcessor.prepare(...args)),
  });
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /** The most bytes of an image `imageProcessor` prepares. */
  readonly MAX_IMAGE_BYTES: number;
  /**
   * Upstream's `ImageProcessor`, as `createReadTool({ images })` takes it. `prepare` decodes, orients, shrinks and
   * converts an image to fit the limits, outside the runtime. It resolves `undefined` when the image cannot be decoded,
   * and rejects with a short reason when it cannot be prepared (too large, too complex, a type this device cannot
   * convert). It also rejects limits that are not integers from 1 (up to 16384 for the sides, 64 MiB for `maxBytes`).
   * Each extension's calls run one at a time; the rest wait their turn.
   */
  readonly imageProcessor: ImageProcessor;
} {
  return { ext, MAX_IMAGE_BYTES, imageProcessor: boundProcessor(ext) };
}
