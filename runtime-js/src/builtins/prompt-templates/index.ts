// The `prompt-templates` built-in (plan 2f; spec decision 10): `/name args` prompt templates, a port of
// pi-coding-agent 1.8.0's `dist/core/prompt-templates.js`. This file holds the extension; the format and expansion are
// `format.ts` (Task 1), and Task 2 adds discovery and the wiring. `tools: []` is there because the build's built-in
// check (`src/extension-shape.js`) only recognises an extension that has a tools, hooks or sections array.
import { defineExtension } from "@earendil-works/pi-durable";

export const PromptTemplates = defineExtension({ name: "prompt-templates", tools: [] });
