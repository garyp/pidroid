import { Surface } from "./surface";
import {
  Card, Column, Row, Text, Icon, Divider, ProgressBar, bind,
} from "./tree";
import type { Widget } from "./widget";
import type { A2uiActionMessage } from "../../ui/a2ui/protocol";

export interface ProgressWidgetInit {
  /** Text displayed as the surface title (e.g. "Processing files"). */
  title: string;
  /**
   * Material Symbols Outlined icon name for the status icon.
   * Valid names: e.g. "schedule", "check_circle", "hourglass_empty", "check".
   */
  iconName: string;
  /** Optional description line below the divider. */
  description?: string;
}

/**
 * Display-only progress surface: Card › Column › [Row(Icon, Text), Divider, ProgressBar].
 * Call `advance(0–1)` to push incremental updateDataModel ops without re-rendering
 * the component tree.
 */
export class ProgressWidget implements Widget {
  private surface: Surface | undefined;

  constructor(private readonly init: ProgressWidgetInit) {}

  render(surface: Surface): void {
    this.surface = surface;

    const headerRow = Row({
      children: [
        Icon({ name: this.init.iconName }),
        Text(this.init.title),
      ],
    });

    const bodyChildren = [
      headerRow,
      Divider(),
      ...(this.init.description ? [Text(this.init.description)] : []),
      ProgressBar({ value: bind("/progress") }),
    ];

    const tree = Card({
      child: Column({ children: bodyChildren }),
    });

    surface.create(tree, { "/progress": 0 });
  }

  /** Update the progress bar to `value` (0–1). Sends one `updateDataModel` op. */
  advance(value: number): void {
    if (!this.surface) return;
    const clamped = Math.max(0, Math.min(1, value));
    this.surface.setData("/progress", clamped);
  }

  onAction(_action: A2uiActionMessage): void {
    // ProgressWidget is display-only; no interactions are expected.
  }
}
