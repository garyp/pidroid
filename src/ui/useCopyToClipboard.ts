import { useCallback, useEffect, useRef, useState } from "react";

export type CopyStatus = "idle" | "copied" | "error";

/**
 * Write `text` to the system clipboard, preferring the async Clipboard API and
 * falling back to the legacy execCommand path for WebView contexts where the
 * async API is unavailable or permission-gated. Returns true on success.
 *
 * Contingency (see plan / spec): if a real device shows BOTH paths fail under
 * PiDroid's Android WebView, add a Tauri `copy_to_clipboard` command and route
 * a third fallback through it here. Not implemented in v1 (YAGNI) — validated
 * by the Android task first.
 */
async function writeClipboard(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
  } catch {
    // Async API present but rejected (permission/secure-context) — fall through.
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.top = "-9999px";
    ta.style.opacity = "0";
    try {
      document.body.appendChild(ta);
      ta.focus();
      ta.select();
      const ok = document.execCommand("copy");
      return ok;
    } finally {
      if (ta.parentNode) ta.parentNode.removeChild(ta);
    }
  } catch {
    return false;
  }
}

/**
 * Clipboard-copy hook exposing a transient status ("copied"/"error" auto-reset
 * to "idle" after `resetMs`). The UI renders the status as a confirmation.
 */
export function useCopyToClipboard(resetMs = 1500): {
  status: CopyStatus;
  copy: (text: string) => Promise<void>;
} {
  const [status, setStatus] = useState<CopyStatus>("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );

  const copy = useCallback(
    async (text: string) => {
      const ok = await writeClipboard(text);
      setStatus(ok ? "copied" : "error");
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => setStatus("idle"), resetMs);
    },
    [resetMs],
  );

  return { status, copy };
}
