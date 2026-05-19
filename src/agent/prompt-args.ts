/**
 * Re-exports prompt argument substitution helpers from pi-coding-agent.
 *
 * `substituteArgs` and `parseCommandArgs` are not exported from the main
 * package entry — they live in the internal `dist/core/prompt-templates`
 * subpath. This thin module re-exports them so Phase 5 T4 (command router)
 * and tests can import from a stable project-local path.
 *
 * Substitution placeholders supported by `substituteArgs`:
 *   $1, $2, ...  — positional args
 *   $@, $ARGUMENTS — all args joined by space
 *   ${@:N}       — args from index N onwards
 *   ${@:N:L}     — L args starting at index N
 *
 * NOTE: Substitution happens at invocation time (Phase 5 T4), NOT at load
 * time. The `PromptTemplate.content` stored by OPFSResourceLoader is the raw
 * template with placeholders intact.
 */

// eslint-disable-next-line @typescript-eslint/ban-ts-comment
// @ts-ignore — deep subpath not in exports map; Vite resolves at bundle time
export { substituteArgs, parseCommandArgs } from "@earendil-works/pi-coding-agent/dist/core/prompt-templates.js";
