import { Catalog, DynamicNumberSchema, DynamicStringSchema } from "@a2ui/web_core/v0_9";
import { basicCatalog, createComponentImplementation } from "@a2ui/react/v0_9";
import { z } from "zod";
import { PIDROID_CATALOG_ID } from "./protocol";
import { ProgressBar } from "./components/ProgressBar";

/** All component types in urn:pidroid:catalog:v1. Phase 1: Text/Row/Column/Button. Phase 2: the rest. Phase 3: input components. */
export const PIDROID_CATALOG_TYPES = [
  "Text",
  "Row",
  "Column",
  "Button", // Phase 1
  "Card",
  "Image",
  "Icon",
  "Divider", // Phase 2 — adopted from basicCatalog
  "ProgressBar", // Phase 2 — PiDroid addition (not in basicCatalog)
  "CheckBox",
  "TextField",
  "ChoicePicker",
  "DateTimeInput",
  "Slider", // Phase 3 — adopted from basicCatalog
] as const;

export type PidroidCatalogType = (typeof PIDROID_CATALOG_TYPES)[number];

const BASIC_CATALOG_TYPES = PIDROID_CATALOG_TYPES.filter(
  (t): t is Exclude<PidroidCatalogType, "ProgressBar"> => t !== "ProgressBar",
);

const basicComponents = BASIC_CATALOG_TYPES.map((type) => {
  const c = basicCatalog.components.get(type);
  if (!c) {
    throw new Error(
      `[pidroid] basicCatalog is missing '${type}' — @a2ui/react version drift. ` +
        `Verify type names against the installed @a2ui/react.`,
    );
  }
  return c;
});

/**
 * A2UI ComponentApi for the PiDroid-custom ProgressBar.
 * The generic binder resolves { path } data bindings on `value` to a number
 * before calling ProgressBar({ value: <resolved number>, label?: string }).
 */
const ProgressBarApi = {
  name: "ProgressBar",
  schema: z.object({
    value: DynamicNumberSchema,
    label: DynamicStringSchema.optional(),
  }),
} as const;

const progressBarImpl = createComponentImplementation(ProgressBarApi, ({ props }) => (
  <ProgressBar value={props.value} label={props.label} />
));

export const pidroidCatalog = new Catalog(PIDROID_CATALOG_ID, [
  ...basicComponents,
  progressBarImpl,
], [...basicCatalog.functions.values()]);
