import { Surface } from "./surface";
import { Card, Column, Text, Button } from "./tree";
import type { Widget } from "./widget";
import type { A2uiActionMessage } from "../../ui/a2ui/protocol";

export interface CardWidgetAction {
  label: string;
  event: string;
}

export interface CardWidgetInit {
  title?: string;
  body: string;
  actions?: CardWidgetAction[];
  onAction?: (event: string) => void;
}

export class CardWidget implements Widget {
  constructor(private readonly init: CardWidgetInit) {}

  render(surface: Surface): void {
    const children = [
      ...(this.init.title ? [Text(this.init.title, { variant: "h3" })] : []),
      Text(this.init.body),
      ...(this.init.actions?.map((a) =>
        Button({ child: Text(a.label), action: { event: { name: a.event } } })
      ) ?? []),
    ];
    surface.create(Card({ child: Column({ children }) }), {});
  }

  onAction(action: A2uiActionMessage): void {
    this.init.onAction?.(action.name);
  }
}
