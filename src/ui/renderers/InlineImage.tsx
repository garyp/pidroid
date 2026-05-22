/**
 * InlineImage.tsx — simple inline image renderer for `kind: "image"` entries
 *
 * Design spec §5.1: renders an `<img>` constrained to the message column width.
 *
 * Security: `src` is validated against an allowlist of safe schemes before
 * being rendered. Rejects `javascript:`, `file:`, `about:`, and any other
 * scheme not in the allowlist, to prevent malicious extensions from injecting
 * unexpected URLs into the DOM.
 */

const ALLOWED_SCHEMES = new Set(["data:", "blob:", "http:", "https:"]);

function isSrcAllowed(src: string): boolean {
  try {
    const { protocol } = new URL(src);
    return ALLOWED_SCHEMES.has(protocol);
  } catch {
    return false;
  }
}

interface InlineImageProps {
  src: string;
  alt?: string;
}

export function InlineImage({ src, alt }: InlineImageProps) {
  if (!isSrcAllowed(src)) {
    console.warn("[InlineImage] rejected src with disallowed scheme:", src);
    return (
      <div
        className="msg-image-rejected"
        style={{ color: "var(--fg-muted)", fontStyle: "italic", margin: "4px 0" }}
      >
        [image: invalid src scheme]
      </div>
    );
  }

  return (
    <img
      src={src}
      alt={alt ?? ""}
      style={{ maxWidth: "100%", display: "block", margin: "4px 0" }}
    />
  );
}
