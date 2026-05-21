/**
 * autocomplete-registry.ts — extension-registered autocomplete providers
 *
 * Design spec §5.1: `pi.addAutocompleteProvider(provider)` lets extensions
 * stack autocomplete providers on the editor. Each provider declares a
 * `matches` predicate and a `getSuggestions` async factory. The Editor queries
 * all active providers on every keystroke (debounced 150ms) and merges results
 * into the slash-command dropdown.
 *
 * Provider removal is by name via `removeAutocompleteProvider`.
 */

export interface AutocompleteProvider {
  name: string;
  /** Return true if this provider should fire for the current input text. */
  matches: (text: string) => boolean;
  /** Called when the editor input matches the provider's trigger. */
  getSuggestions: (query: string) => Promise<AutocompleteSuggestion[]> | AutocompleteSuggestion[];
}

export interface AutocompleteSuggestion {
  label: string;
  insertText: string;
  description?: string;
}

const providers: AutocompleteProvider[] = [];

export function addAutocompleteProvider(provider: AutocompleteProvider): void {
  providers.push(provider);
}

export function removeAutocompleteProvider(name: string): void {
  const idx = providers.findIndex((p) => p.name === name);
  if (idx !== -1) providers.splice(idx, 1);
}

export async function getSuggestionsFromAllProviders(text: string): Promise<AutocompleteSuggestion[]> {
  const active = providers.filter((p) => p.matches(text));
  const results = await Promise.all(active.map((p) => p.getSuggestions(text)));
  return results.flat();
}

// @internal — test isolation helper only; not part of the public API.
export function _clearAllProviders(): void {
  providers.splice(0, providers.length);
}
