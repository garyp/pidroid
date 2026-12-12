// The runtime's `ImageProcessor` (plan 1d Tasks 11, 11b, 1d-R25): Pi Durable's one-method interface
// (`@earendil-works/pi-durable` 1.6.1 `dist/tools/image-processor.d.ts`), answered by the Rust host function
// `image_prepare` (core/pidroid-core/src/images.rs), which has the image decoded in the isolated converter process.
// Upstream's processor is Photon on WebAssembly, which QuickJS lacks; the decoding of untrusted images stays out of the
// QuickJS heap and CPU slice (plan 1d lessons of Tasks 7, 8) and out of the app process (Task 11b).
// One processor serves the attachments (`fitImage`), `read` (`createReadTool({ images })`) and every tool result
// (`createFitImagesExtension`), as pi-durable README "Tools" and `test/examples/47-fit-images.ts` do.
import type { ImageLimits, ImageProcessor, PreparedImage } from "@earendil-works/pi-durable/tools";
import { hostCall } from "./host.ts";

/** Most bytes one host call carries (Rust's `MAX_CALL_BYTES`): larger images cannot be prepared. */
export const MAX_IMAGE_BYTES = 32 << 20;

type Size = { width: number; height: number };
type Reply = {
  data?: unknown;
  mimeType?: unknown;
  resized?: { from?: Size; to?: Size };
  convertedFrom?: unknown;
  error?: unknown;
};

function size(v: unknown): Size | undefined {
  const s = v as Size | undefined;
  return s && Number.isInteger(s.width) && Number.isInteger(s.height) ? { width: s.width, height: s.height } : undefined;
}

/**
 * `prepare()` is `image_prepare`: `undefined` when the image cannot be decoded; a throw with a short reason (too large,
 * too complex, a type this device cannot convert) that `fitImage` puts in its omission note.
 */
export const hostImageProcessor: ImageProcessor = {
  async prepare(bytes: Uint8Array, mimeType: string, limits: ImageLimits): Promise<PreparedImage | undefined> {
    if (bytes.byteLength > MAX_IMAGE_BYTES) {
      throw new Error(`the image is ${bytes.byteLength} bytes; at most ${MAX_IMAGE_BYTES} are prepared`);
    }
    const reply = await hostCall<Reply>("image_prepare", {
      bytes,
      mimeType,
      limits: { maxWidth: limits.maxWidth, maxHeight: limits.maxHeight, maxBytes: limits.maxBytes },
    });
    if (typeof reply.error === "string") throw new Error(reply.error);
    if (typeof reply.data !== "string" || typeof reply.mimeType !== "string") return undefined;
    const from = size(reply.resized?.from);
    const to = size(reply.resized?.to);
    return {
      data: reply.data,
      mimeType: reply.mimeType,
      ...(from && to ? { resized: { from, to } } : {}),
      ...(typeof reply.convertedFrom === "string" ? { convertedFrom: reply.convertedFrom } : {}),
    };
  },
};
