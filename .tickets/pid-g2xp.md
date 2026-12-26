---
id: pid-g2xp
status: closed
deps: []
links: [pid-bp3c]
created: 2026-12-26T23:35:14Z
type: bug
priority: 1
parent: pid-2jly
tags: [tooling, runtime-js]
---
# List every shipped npm package in the APK's third-party notices

The APK's third-party notices (scripts/gen-notices.mjs) missed 8 npm packages in the base archive: lit, lit-html, lit-element, @lit/context, @lit/reactive-element, @preact/signals-core, validate-color and zod-to-json-schema. Found by 2.3.0 release testing (pid-c65p).

Cause: npmPackages() walked a name@version only on its first occurrence in `npm ls --all --json`, and npm lists a package's dependencies under only one occurrence. @a2ui/web_core came first as a childless deduped node under @a2ui/agent. The same skip left out ms, @aws-sdk/token-providers, @aws-sdk/credential-provider-login, @lit-labs/ssr-dom-shim, undici-types and @types/trusted-types; none of those is in the base archive, but they are production dependencies and are listed now.

## Acceptance Criteria

Every npm package with a file in runtime-js/dist/base has a notice, guarded by runtime-js/test/notices.test.mjs.

