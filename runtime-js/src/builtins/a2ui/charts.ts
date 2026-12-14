// PiDroid's charts catalog, the second A2UI catalog (charts design 2026-12-11, item 1; upstream's pattern: "put your
// components in a catalog of their own and register it next to the basic catalog", a2ui_flutter 0.6.0 README,
// "Defining Custom Components"). One component, `Chart`, and two pure renderer functions, `evaluate` and `sample`, which
// the Flutter renderer implements (`ui/lib/charts/`).
//
// The catalog is ONE checked-in JSON document, `charts/catalog.json`, the way upstream ships its basic catalog
// (`@a2ui/web_core`'s `catalogs/basic/catalog.json`). This module loads it for the runtime (`InMemoryCatalogProvider`,
// compile.ts); build.mjs writes it to `dist/a2ui-charts-catalog.json` (Rust embeds that file's digest, `describeDerived().catalogs.charts`); and the Flutter app bundles the same file
// (`ui/assets/a2ui/charts-catalog.json`, a symlink) and reads it at startup with `Catalog.fromJson`
// (`ui/lib/charts/charts_catalog.dart`). Edit the JSON; nothing to regenerate.
import { CatalogConfig, InMemoryCatalogProvider } from "@a2ui/agent";
import document from "./charts/catalog.json" with { type: "json" };

export const CHARTS_CATALOG_ID: string = document.catalogId;

/** The charts catalog's JSON document, as build.mjs writes it to `dist/a2ui-charts-catalog.json` (Rust embeds that file's digest, `describeDerived().catalogs.charts`). */
export function chartsDocument(): Record<string, unknown> {
  return structuredClone(document);
}

/** The charts catalog, loaded from its document. */
export function chartsCatalog(): CatalogConfig {
  return new CatalogConfig(new InMemoryCatalogProvider(chartsDocument()).load());
}
