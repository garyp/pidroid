import type { Surface } from "./surface";
import type { A2uiActionMessage } from "../../ui/a2ui/protocol";
import type { Theme } from "./slot-runtime";

export interface CustomMessageLite {
  entryId: string;
  customType: string;
  display: boolean;
  content: string | unknown[];
  details: unknown;
}

export interface Widget {
  render(surface: Surface): void;
  onAction(action: A2uiActionMessage): void;
}

export type MessageRendererFactory = (
  message: CustomMessageLite,
  surface: Surface,
  theme: Theme,
) => Widget;
