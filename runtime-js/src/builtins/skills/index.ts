// The `skills` built-in. Task 1 of plan 2d adds only the format and discovery modules beside this file (`format.ts`,
// `discover.ts`); this empty extension exists because the build requires every directory under `src/builtins` to be a
// built-in whose `index.ts` exports one extension of that name (`checkBuiltins`, build-plugin.mjs). Task 3 gives it the
// `skills` section and moves the section text here from `docs`. Until then it is installed empty (harness-adapter.ts),
// because `dist/builtins.json` and the installed built-ins must agree (tool_views.rs `registry_names_are_reserved`).
import { defineExtension } from "@earendil-works/pi-durable";

export const Skills = defineExtension({ name: "skills", sections: [] });
