// The `a2ui` built-in. Plan 1d Task 3 adds only its catalog (catalog.ts); Task 5 adds its tools and installs it.
//
// TODO(Task 5): agent A2UI payloads are validated here, not in Rust (owner, 2026-11-27): `render_ui` checks the
// messages it parsed with `validatePayload([pidroidCatalog().transformedCatalog], messages)` from `@a2ui/agent`
// before returning them. Rust keeps only shape, size, depth and JSON Pointer limits; the Flutter renderer stays
// strict.
import { defineExtension } from "@earendil-works/pi-durable";

export const A2ui = defineExtension({ name: "a2ui", tools: [] });
