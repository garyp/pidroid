export interface ChecklistItem {
  id: string;
  label: string;
  done: boolean;
}

interface CustomLike {
  role?: string;
  customType?: string;
  display?: boolean;
  details?: { listId?: string; items?: ChecklistItem[] } | unknown;
}

/**
 * Rebuild checklist items for a given listId from session history.
 * Prefers the most recent display:false snapshot; falls back to the initial
 * display:true entry's items; returns [] if neither exists.
 */
export function reconstructItems(history: unknown[], listId: string): ChecklistItem[] {
  let initial: ChecklistItem[] | undefined;
  let latestSnapshot: ChecklistItem[] | undefined;
  for (const raw of history) {
    const e = raw as CustomLike;
    const hasRole = e.role === "custom" && e.customType === "checklist";
    const hasType = (e as { type?: string }).type === "custom_message" && e.customType === "checklist";
    if (!hasRole && !hasType) continue;
    const d = e.details as { listId?: string; items?: ChecklistItem[] } | undefined;
    if (!d || d.listId !== listId || !Array.isArray(d.items)) continue;
    if (e.display === false) latestSnapshot = d.items;
    else if (initial === undefined) initial = d.items;
  }
  return latestSnapshot ?? initial ?? [];
}
