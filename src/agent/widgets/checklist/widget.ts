import { Surface } from "../surface";
import { Column, CheckBox, List, bind } from "../tree";
import type { Widget } from "../widget";
import type { A2uiActionMessage } from "../../../ui/a2ui/protocol";
import type { ChecklistItem } from "./reconstruct";

export interface ChecklistInit {
  listId: string;
  items: ChecklistItem[];
}

export class ChecklistWidget implements Widget {
  private items: ChecklistItem[];
  private surface: Surface | undefined;

  constructor(
    init: ChecklistInit,
    private readonly persist: (items: ChecklistItem[]) => void,
  ) {
    this.items = [...init.items];
  }

  render(surface: Surface): void {
    this.surface = surface;

    const tree = Column({
      children: [
        List({
          path: "/items",
          itemTemplate: CheckBox({
            label: bind("label"),
            value: bind("done"),
          }),
        }),
      ],
    });

    surface.create(
      tree,
      {
        "/items": this.items.map(({ id, label, done }) => ({ id, label, done })),
      },
      { autoCommit: true },
    );
  }

  onAction(action: A2uiActionMessage): void {
    if (action.name !== "$autoCommit" || !this.surface) return;

    const { path, value } = action.context as { path: string; value: unknown };

    if (path === "/items" && Array.isArray(value)) {
      // Full-array update: A2UI notifies ancestor signals when a list element
      // changes, so the subscriber on /items receives the whole array. We map
      // it back to ChecklistItem[], preserving id/label from the current items
      // in case the A2UI value omits fields we don't bind.
      const updated: ChecklistItem[] = (
        value as Array<{ id?: unknown; label?: unknown; done?: unknown }>
      ).map((item, idx) => ({
        id: typeof item.id === "string" ? item.id : (this.items[idx]?.id ?? ""),
        label: typeof item.label === "string" ? item.label : (this.items[idx]?.label ?? ""),
        done: Boolean(item.done),
      }));
      this.items = updated;
      this.persist(this.items);
      return;
    }

    const match = /^\/items\/(\d+)\/done$/.exec(path);
    if (!match) return;

    const idx = parseInt(match[1]!, 10);
    if (idx < 0 || idx >= this.items.length) {
      console.warn(`[a2ui] checklist $autoCommit: index ${idx} out of range (len ${this.items.length})`);
      return;
    }

    this.items[idx] = { ...this.items[idx]!, done: Boolean(value) };
    this.persist(this.items.map(({ id, label, done }) => ({ id, label, done })));
  }
}
