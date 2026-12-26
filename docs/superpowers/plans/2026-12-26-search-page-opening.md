# web_search may open pages, as an option (pid-0pui, pid-7tsu)

**Goal:** The agent can ask for an answer-mode search in which Tinfoil's service opens web pages. Its card says so,
a lasting Allow for plain searches never covers it, and the result lists the pages opened. No Tinfoil tool text says
the user is always asked.

**Spec:** tickets `pid-0pui`, `pid-7tsu`; the fetch split in `2026-12-25-tinfoil-fetch-approval.md`.

## Upstream

- docs.tinfoil.sh/guides/web-search.md: `web_search_options.external_web_access` (default `true`; `false` keeps the
  model from opening pages). On `/v1/chat/completions`, the request header `X-Tinfoil-Events: web_search` puts
  `<tinfoil-event>{…}</tinfoil-event>` markers in the content, also without streaming, with
  `action: {type: "open_page", url}` and a `status` ("Optional: streaming progress markers").
- github.com/tinfoilsh/confidential-model-router `toolruntime`: `attachChatOutput` puts the markers **before** the
  model's content; `external_web_access: false` takes the fetch tool away (`disabledRouterTools`). Go's JSON encoder
  escapes `<` and `>`, so a payload cannot contain the closing tag.

## What Rust can and cannot enforce

The request body to `inference.tinfoil.sh` is sealed in JavaScript (EHBP, `enclave.ts`) before egress sees it, so
Rust cannot read `external_web_access`. Rust enforces what it can see: the gate's declared request. The page-opening
search declares a marked request that only its own card or a lasting grant of its own kind allows, as a page fetch
and a force push do. Making egress check the body needs Rust to do the sealing for every Tinfoil request; that is a
separate design (ticket).

## Design

- `net` request argument `opens_pages: true`: only with `always_ask` on a `call`, not with `pages`.
- `GrantKind::Opens`, stored `match_kind` `opens`. New value in an existing text column: no migration, and grants
  saved by 2.2.0 are `Plain`, which never allow a marked request.
- Card line, lasting note and Settings sentence are Rust's, naming the host.
- `web_search` argument `open_pages` (answer mode only; default off, request as 2.2.0 sends it).
- With it on: `external_web_access: true`, header `X-Tinfoil-Events: web_search`, markers stripped from the answer
  and the opened addresses listed first in the result, so the output cap never cuts them.
- `web_search` becomes replay `"unsafe"`: a rerun skips the gate, so a restart would send the page-opening request
  under a plain-search grant with no card. A plain search cut off by a restart is reported, not rerun.
- Extension manifests refuse `opens_pages`, as they refuse `pages`.

## Tasks (test first in each)

1. Rust request, grant kind, manifest: `core/pidroid-core/src/broker/{request,grants}.rs`, `ext/manifest.rs`;
   tests in `broker/approvals.rs` (grant coverage both ways, 2.2.0 plain grant, restore of the lease path) and
   `tests/broker.rs` (argument checks).
2. Rust copy: `broker/card.rs`, `ui/inbox.rs` (card line, notification, lasting notes, Settings sentence).
3. Tool: `runtime-js/src/approvals.ts`, `builtins/tinfoil/{websearch,create,status}.ts`; tests in
   `test/tinfoil.test.mjs`; `tests/tinfoil_web_tools.rs` for the card through the real runtime.
4. Known limits, ticket notes, close tickets.
