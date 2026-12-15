---
id: pid-jhz3
status: closed
deps: []
links: []
created: 2026-12-15T02:52:01Z
type: task
priority: 3
tags: [ext-providers, runtime-js]
---
# Tinfoil: a new Tinfoil model needs a new PiDroid version

The Tinfoil built-in ships a static model list (PiDroid never calls refreshModels), so models Tinfoil adds appear only with a new PiDroid release. Consider refreshing from the keyless /v1/models at boot or on demand. Found in the Tinfoil built-in review.


## Notes

**2026-12-15T03:00:42Z**

Done: the Tinfoil provider fetches its chat models from the keyless GET /v1/models with createProvider fetchModels; ProviderSet calls Models.refresh for an extension provider when it registers and when its key changes.
