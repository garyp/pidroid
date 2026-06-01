import { Surface } from "../surface";
import { Column, Row, Text, Button, List, bind } from "../tree";
import type { Widget } from "../widget";
import type { A2uiActionMessage } from "../../../ui/a2ui/protocol";
import type { ChecklistItem } from "./reconstruct";

interface MarkedItem extends ChecklistItem {
  mark: string;
}

const markStr = (done: boolean): string => (done ? "[x]" : "[ ]");

export interface ChecklistInit {
  listId: string;
  items: ChecklistItem[];
}

export class ChecklistWidget implements Widget {
  private items: MarkedItem[];
  private surface: Surface | undefined;

  constructor(
    init: ChecklistInit,
    private readonly persist: (items: ChecklistItem[]) => void,
  ) {
    this.items = init.items.map((i) => ({ ...i, mark: markStr(i.done) }));
  }

  render(surface: Surface): void {
    this.surface = surface;
    const tree = Column({
      children: [
        List({
          path: "/items",
          itemTemplate: Button({
            child: Row({ children: [Text(bind("mark")), Text(bind("label"))] }),
            action: { event: { name: "toggle", context: { itemId: bind("id") } } },
          }),
        }),
      ],
    });
    surface.create(tree, { "/items": this.items });
  }

  onAction(action: A2uiActionMessage): void {
    if (action.name !== "toggle" || !this.surface) return;
    const itemId = action.context?.itemId;
    const idx = this.items.findIndex((i) => i.id === itemId);
    if (idx < 0) {
      console.warn(`[a2ui] checklist toggle for unknown itemId '${String(itemId)}'.`);
      return;
    }
    const next: MarkedItem = { ...this.items[idx], done: !this.items[idx].done };
    next.mark = markStr(next.done);
    this.items[idx] = next;
    this.surface.setData(`/items/${idx}`, next);
    this.persist(this.items.map((item) => ({ id: item.id, label: item.label, done: item.done })));
  }
}
