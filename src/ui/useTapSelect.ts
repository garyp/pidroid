import { useRef } from "react";
import type { PointerEvent as ReactPointerEvent } from "react";

const TAP_MOVE_THRESHOLD_PX = 10;

/**
 * Pointer handlers for a scrollable <ul> of tappable <li data-value="...">
 * items, letting the same list support both tap-to-select and
 * drag-to-scroll on touch devices.
 *
 * Selecting on pointerdown (the naive approach) fires before the browser
 * can tell a tap from the start of a scroll drag, so touch users can never
 * scroll the list — every touch immediately selects whatever is under the
 * finger. This instead tracks movement between pointerdown and pointerup
 * and only selects if the finger stayed within TAP_MOVE_THRESHOLD_PX,
 * leaving anything past that threshold to the browser's native scroll
 * (enabled via `touch-action: pan-y` on the list — see styles.css).
 */
export function useTapSelect(onSelect: (value: string) => void) {
  const start = useRef<{ x: number; y: number; value: string; pointerId: number } | null>(null);

  const reset = () => {
    start.current = null;
  };

  return {
    onPointerDown: (e: ReactPointerEvent<HTMLUListElement>) => {
      if (e.button !== 0) return; // primary button / touch only
      const li = (e.target as HTMLElement).closest<HTMLElement>("li[data-value]");
      start.current = li
        ? { x: e.clientX, y: e.clientY, value: li.dataset.value!, pointerId: e.pointerId }
        : null;
    },
    onPointerMove: (e: ReactPointerEvent<HTMLUListElement>) => {
      if (!start.current || e.pointerId !== start.current.pointerId) return;
      const dx = e.clientX - start.current.x;
      const dy = e.clientY - start.current.y;
      if (Math.hypot(dx, dy) > TAP_MOVE_THRESHOLD_PX) reset();
    },
    onPointerUp: (e: ReactPointerEvent<HTMLUListElement>) => {
      if (!start.current || e.pointerId !== start.current.pointerId) return;
      e.preventDefault();
      onSelect(start.current.value);
      reset();
    },
    onPointerCancel: reset,
    onPointerLeave: reset,
  };
}
