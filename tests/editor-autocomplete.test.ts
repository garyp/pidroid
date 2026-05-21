import { describe, it, expect, beforeEach } from "vitest";
import {
  addAutocompleteProvider,
  getSuggestionsFromAllProviders,
  _clearAllProviders,
} from "../src/ui/autocomplete-registry";

describe("autocomplete-registry", () => {
  beforeEach(() => {
    _clearAllProviders();
  });

  it("returns suggestions from a registered provider", async () => {
    addAutocompleteProvider({
      name: "test",
      matches: (text) => text.startsWith("/t"),
      getSuggestions: () => [{ label: "/todo", insertText: "/todo " }],
    });
    const results = await getSuggestionsFromAllProviders("/to");
    expect(results.some((r) => r.label === "/todo")).toBe(true);
  });

  it("does not call provider when input doesn't match", async () => {
    addAutocompleteProvider({
      name: "test",
      matches: (text) => text.startsWith("/x"),
      getSuggestions: () => [{ label: "/xyz", insertText: "/xyz " }],
    });
    const results = await getSuggestionsFromAllProviders("/to");
    expect(results).toHaveLength(0);
  });

  it("merges results from multiple providers", async () => {
    addAutocompleteProvider({
      name: "test",
      matches: () => true,
      getSuggestions: () => [{ label: "/a", insertText: "/a " }],
    });
    addAutocompleteProvider({
      name: "test2",
      matches: () => true,
      getSuggestions: () => [{ label: "/b", insertText: "/b " }],
    });
    const results = await getSuggestionsFromAllProviders("/");
    expect(results.some((r) => r.label === "/a")).toBe(true);
    expect(results.some((r) => r.label === "/b")).toBe(true);
  });
});
