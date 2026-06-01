import { Catalog } from "@a2ui/web_core/v0_9";
import { basicCatalog } from "@a2ui/react/v0_9";
import { PIDROID_CATALOG_ID } from "./protocol";

export const PIDROID_CATALOG_TYPES = ["Text", "Row", "Column", "Button"] as const;

const components = PIDROID_CATALOG_TYPES.map((type) => {
  const c = basicCatalog.components.get(type);
  if (!c) {
    throw new Error(
      `[pidroid] basicCatalog is missing '${type}' — @a2ui/react version drift. ` +
        `Verify the catalog component names against the installed @a2ui/react.`,
    );
  }
  return c;
});

export const pidroidCatalog = new Catalog(PIDROID_CATALOG_ID, components);
