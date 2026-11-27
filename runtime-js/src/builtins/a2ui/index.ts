// The `a2ui` built-in. Plan 1d Task 3 adds only its catalog (catalog.ts); Task 5 adds its tools and installs it.
import { defineExtension } from "@earendil-works/pi-durable";

export const A2ui = defineExtension({ name: "a2ui", tools: [] });
