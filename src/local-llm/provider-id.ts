/**
 * The pi-ai provider id the on-device LLM registers under. Lives here in the
 * shared `local-llm` domain layer — NOT in the worker-side extension module —
 * because it is a contract shared by two realms: the worker extension
 * (`local-model-provider.ts`) registers the provider under this id, and the
 * main-thread UI (`SettingsView.tsx`) matches against it to special-case
 * download-gated local models. The UI must not have to reach into a worker
 * extension's module for it.
 */
export const LOCAL_LLM_PROVIDER_ID = "pidroid-local";
