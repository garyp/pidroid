import { reconstructFromHistory } from "../reconstruct";

export interface ChecklistItem {
  id: string;
  label: string;
  done: boolean;
}

interface ChecklistDetails {
  listId: string;
  items: ChecklistItem[];
}

export function reconstructItems(history: unknown[], listId: string): ChecklistItem[] {
  const map = reconstructFromHistory<ChecklistDetails>(
    history,
    "checklist",
    (d) => d.listId,
  );
  return map.get(listId)?.items ?? [];
}
