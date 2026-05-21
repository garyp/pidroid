/**
 * InlineImage.tsx — simple inline image renderer for `kind: "image"` entries
 *
 * Design spec §5.1: renders an `<img>` constrained to the message column width.
 *
 * Security note (TODO): `src` is currently accepted as-is and may be a
 * `data:`, `blob:`, `http(s)://`, or arbitrary URL provided by an extension
 * or by the agent. Combined with extension-registered CustomMessage renderers
 * this means untrusted content can reach the DOM. A content-security boundary
 * (allowlist of allowed src schemes, or a Rust-side URL validation Tauri
 * command) should be added before this is used in production with untrusted
 * agents. Track as a follow-up for Phase 9 or a dedicated security hardening
 * phase.
 */

interface InlineImageProps {
  src: string;
  alt?: string;
}

export function InlineImage({ src, alt }: InlineImageProps) {
  return (
    <img
      src={src}
      alt={alt ?? ""}
      style={{ maxWidth: "100%", display: "block", margin: "4px 0" }}
    />
  );
}
