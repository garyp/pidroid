// Worker-side widget library.
// Import via the "@pidroid/widgets" path alias (configured in tsconfig.json
// and vite.config.ts). Only accessible from extensions running within PiDroid.

// ─── Widget classes ──────────────────────────────────────────────────────────
export { ChecklistWidget } from "./checklist/widget";
export type { ChecklistInit } from "./checklist/widget";
export { FormWidget } from "./form-widget";
export type { FormWidgetInit } from "./form-widget";
export { ProgressWidget } from "./progress-widget";
export type { ProgressWidgetInit } from "./progress-widget";

// ─── History reconstruction helpers ─────────────────────────────────────────
export { reconstructFromHistory } from "./reconstruct";
export { reconstructItems } from "./checklist/reconstruct";
export type { ChecklistItem } from "./checklist/reconstruct";
export { reconstructForm } from "./form/reconstruct";

// ─── Core types ──────────────────────────────────────────────────────────────
export type { Widget, CustomMessageLite, MessageRendererFactory } from "./widget";
export { Surface } from "./surface";
export type { SlotWidget, WidgetFactory, OverlayFactory, OverlayOptions } from "./slot-runtime";

// ─── Tree / component builders ───────────────────────────────────────────────
export {
  bind,
  call,
  formatDate,
  formatString,
  formatNumber,
  formatCurrency,
  pluralize,
  and,
  or,
  not,
  add,
  subtract,
  multiply,
  divide,
  equals,
  notEquals,
  greaterThan,
  lessThan,
  contains,
  startsWith,
  endsWith,
  Text,
  Row,
  Column,
  Button,
  openUrl,
  List,
  Card,
  Image,
  Icon,
  Divider,
  ProgressBar,
  required,
  CheckBox,
  TextField,
  ChoicePicker,
  DateTimeInput,
  Slider,
  flatten,
} from "./tree";
export type {
  DataBinding,
  FunctionCallExpr,
  TreeNode,
  ButtonAction,
  FunctionCallCondition,
  CheckCondition,
  CheckRule,
  ChoiceOption,
} from "./tree";
