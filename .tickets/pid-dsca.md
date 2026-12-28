---
id: pid-dsca
status: open
deps: []
links: [pid-dkf3, pid-2e32]
created: 2026-12-28T12:03:15Z
type: feature
priority: 2
tags: [ui, ux, ext-providers]
---
# Show that a provider's model list is loading or failed, and update the picker when it arrives

Split from pid-dkf3. A provider with a fetched model list (Tinfoil) lists no models until its first fetch succeeds, and the model picker and Settings > Providers then look as if it had none: nothing says the list is loading or why it failed (ProviderSet.#refreshUntilFetched in runtime-js/src/providers.ts only logs it), and an open picker does not change when the list arrives. pid-dkf3 stores the last list and tries a failed fetch again, so this now shows on the first fetch after adding a key and on an install that never fetched one. The related notice about image input after a list change is pid-2e32.

## Acceptance Criteria

While a provider's list is being fetched for the first time the picker and the provider card say so; after a failure they say that and offer to try again; an open picker shows the models when they arrive.

