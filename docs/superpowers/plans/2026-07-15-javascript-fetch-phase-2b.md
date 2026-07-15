# JavaScript `fetch` (Phase 2B — non-streaming, network permissions) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the `javascript` tool a WHATWG-aligned, non-streaming `fetch()` where every request routes through a Rust `net_fetch` command gated by a per-origin permission prompt reusing the existing `ApprovalStore`.

**Architecture:** Guest-side `Headers`/`Request`/`Response`/`fetch` (hand-written, injected into QuickJS) call a `fetch` host method over the existing deferred-promise bridge. The agent-worker host method wraps `invoke("net_fetch")` in `withApproval`. Rust parses the URL, computes the WHATWG origin, calls `ApprovalStore.check("network_fetch", origin)`, performs the request via `reqwest` with manual per-origin redirect re-checks, and returns a fully-buffered base64 body.

**Tech Stack:** Rust (`reqwest` rustls, `url`, `base64` — all existing deps), TypeScript, QuickJS (`quickjs-emscripten-core`), vitest, Playwright, Android emulator (vitest specs).

**Spec:** [`../specs/2026-07-15-javascript-fetch-network-permissions-design.md`](../specs/2026-07-15-javascript-fetch-network-permissions-design.md). Read it first.

## Global Constraints

- TS strict; `verbatimModuleSyntax`; `noUnusedLocals`/`noUnusedParameters` on — no unused imports/params.
- No mid-function dynamic `import()` unless justified with a comment (project convention).
- Permission enforcement lives in **Rust**, never JS. The JS gate is UX only.
- Permission target is the **WHATWG origin** (`scheme://host[:port]`, default port omitted). Action string is exactly `network_fetch`.
- Response body cap: `NET_FETCH_BODY_CAP_BYTES = 10 * 1024 * 1024`. Redirect cap: `MAX_REDIRECTS = 20`.
- **Android verification is mandatory** (touches `src/agent/**`, `src-tauri/src/**`, `src/js-engine-worker/**`): run `npm run test:android:bash` plus the new fetch spec before reporting DONE. Unit-green + Android-red has happened here before.
- Reuse the existing approval flow (`ApprovalStore`, `withApproval`, `request_platform_approval`, the approval sheet). Do **not** add a parallel approval mechanism.

---

## File Structure

- Create `src-tauri/src/net_fetch.rs` — the command, origin/scheme logic, redirect loop, body cap, Rust tests.
- Modify `src-tauri/src/lib.rs` — `mod net_fetch;` + register `net_fetch::net_fetch` in `generate_handler!`.
- Modify `src/agent/js-engine/types.ts` — `fetch` on `JsHostApi`; `JsFetchRequest`/`JsFetchResponse`.
- Create `src/agent/js-engine/net-host-api.ts` — `createNetHostApi` (withApproval wrapper, injected).
- Create `src/agent/js-engine/fetch-guest.ts` — `FETCH_GUEST_SOURCE` (Headers/Request/Response/fetch + codecs).
- Modify `src/agent/js-engine/quickjs-engine.ts` — `invokeHostMethod` `fetch` case; inject `FETCH_GUEST_SOURCE`.
- Modify `src/js-engine-worker/entry.ts` — add `fetch` to the enumerated relay host API.
- Modify `src/agent/worker.ts` — compose fs + net host; thread lazy `requestUI`.
- Modify `src/agent/pi-rpc-server.ts` — `describeAction` `network_fetch` case.
- Modify `src/agent/js-tool.ts` — document `fetch` in the tool description.
- Create `tests/net-fetch-host-api.test.ts`, extend `tests/js-engine-quickjs.test.ts` (or a new `tests/js-engine-fetch.test.ts`).
- Create `tests/js-engine-fetch-wpt.test.ts` + vendor `tests/wpt/fetch/**`.
- Create `tests/e2e/javascript-fetch-journey.spec.ts`.
- Create `tests/android/javascript-fetch.spec.ts`.
- Modify docs: `docs/architecture/security.md`, `docs/superpowers/specs/2026-07-14-javascript-tool-design.md`, `docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md`.

---

### Task 1: Rust `net_fetch` command — origin gate, scheme check, redirect loop, body cap

**Files:**
- Create: `src-tauri/src/net_fetch.rs`
- Modify: `src-tauri/src/lib.rs` (`mod net_fetch;`, `generate_handler!`)
- Test: inline `#[cfg(test)]` in `net_fetch.rs`

**Interfaces:**
- Consumes: `crate::approval_policy::{ApprovalScope, ApprovalStore}` (managed Tauri state).
- Produces: `#[tauri::command] pub async fn net_fetch(store: State<'_, ApprovalStore>, req: NetFetchRequest) -> Result<NetFetchResponse, String>`.
  - `NetFetchRequest { url: String, method: Option<String>, headers: Vec<(String,String)>, body_text: Option<String>, body_base64: Option<String> }`
  - `NetFetchResponse { status: u16, status_text: String, url: String, headers: Vec<(String,String)>, body_base64: String, truncated: bool }`
  - Approval error format (via `ApprovalStore.check`): `NeedsApproval:<token>:network_fetch:<origin>`.

- [ ] **Step 1: Write the failing test** (`net_fetch.rs`, `#[cfg(test)] mod tests`)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval_policy::{ApprovalLifetime, ApprovalStore};

    #[test]
    fn origin_of_omits_default_port_and_keeps_custom() {
        let u = url::Url::parse("https://api.github.com/repos/x").unwrap();
        assert_eq!(origin_of(&u).unwrap(), "https://api.github.com");
        let u = url::Url::parse("https://example.com:8443/y").unwrap();
        assert_eq!(origin_of(&u).unwrap(), "https://example.com:8443");
    }

    #[test]
    fn origin_of_rejects_non_http_schemes() {
        let u = url::Url::parse("file:///etc/passwd").unwrap();
        assert!(origin_of(&u).unwrap_err().contains("unsupported scheme"));
        let u = url::Url::parse("ftp://host/x").unwrap();
        assert!(origin_of(&u).is_err());
    }

    #[test]
    fn approval_gate_needs_then_grants_for_origin() {
        let store = ApprovalStore::new();
        let scope = ApprovalScope { action: "network_fetch".into(), target: "https://api.github.com".into() };
        let err = store.check(&scope).unwrap_err();
        assert!(err.starts_with("NeedsApproval:"));
        assert!(err.ends_with(":network_fetch:https://api.github.com"));
        let token = err.split(':').nth(1).unwrap().to_string();
        store.grant(&token, ApprovalLifetime::Session).unwrap();
        assert!(store.check(&scope).is_ok());
    }

    #[test]
    fn request_body_fields_are_mutually_exclusive() {
        let req = NetFetchRequest {
            url: "https://x.test/".into(),
            method: None,
            headers: vec![],
            body_text: Some("a".into()),
            body_base64: Some("YQ==".into()),
        };
        assert!(resolve_body(&req).unwrap_err().contains("mutually exclusive"));
    }
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd src-tauri && cargo test net_fetch`
Expected: FAIL — `origin_of`, `resolve_body`, `NetFetchRequest`, `NetFetchResponse` not defined.

- [ ] **Step 3: Write the implementation** (`net_fetch.rs`, above the tests)

```rust
use base64::Engine as _;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::approval_policy::{ApprovalScope, ApprovalStore};

/// Max response body buffered before truncation (sandbox limit, not spec).
const NET_FETCH_BODY_CAP_BYTES: usize = 10 * 1024 * 1024;
/// WHATWG fetch redirect limit.
const MAX_REDIRECTS: usize = 20;

#[derive(Deserialize, Debug)]
pub struct NetFetchRequest {
    pub url: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body_text: Option<String>,
    #[serde(default)]
    pub body_base64: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct NetFetchResponse {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body_base64: String,
    pub truncated: bool,
}

/// WHATWG origin serialization; rejects non-http(s) schemes (→ guest TypeError).
fn origin_of(url: &url::Url) -> Result<String, String> {
    match url.scheme() {
        "http" | "https" => Ok(url.origin().ascii_serialization()),
        other => Err(format!(
            "unsupported scheme '{other}': only http and https are allowed"
        )),
    }
}

/// Decode the request body from whichever of the mutually-exclusive fields is set.
fn resolve_body(req: &NetFetchRequest) -> Result<Option<Vec<u8>>, String> {
    match (&req.body_text, &req.body_base64) {
        (Some(t), None) => Ok(Some(t.clone().into_bytes())),
        (None, Some(b)) => Ok(Some(
            base64::engine::general_purpose::STANDARD
                .decode(b)
                .map_err(|e| format!("invalid base64 body: {e}"))?,
        )),
        (None, None) => Ok(None),
        (Some(_), Some(_)) => Err("body_text and body_base64 are mutually exclusive".into()),
    }
}

#[tauri::command]
pub async fn net_fetch(
    store: State<'_, ApprovalStore>,
    req: NetFetchRequest,
) -> Result<NetFetchResponse, String> {
    let mut current = url::Url::parse(&req.url).map_err(|e| format!("invalid URL: {e}"))?;
    let method = reqwest::Method::from_bytes(req.method.as_deref().unwrap_or("GET").as_bytes())
        .map_err(|e| format!("invalid method: {e}"))?;
    let body = resolve_body(&req)?;

    // Manual redirect handling so each new origin is approval-checked.
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;

    let mut redirects = 0usize;
    loop {
        // Approval gate — per origin, every hop. Propagates NeedsApproval verbatim.
        let origin = origin_of(&current)?;
        store.check(&ApprovalScope { action: "network_fetch".into(), target: origin })?;

        let mut builder = client.request(method.clone(), current.clone());
        for (k, v) in &req.headers {
            builder = builder.header(k, v);
        }
        if let Some(b) = &body {
            builder = builder.body(b.clone());
        }
        let resp = builder.send().await.map_err(|e| e.to_string())?;
        let status = resp.status();

        if status.is_redirection() {
            if let Some(loc) = resp.headers().get(reqwest::header::LOCATION) {
                redirects += 1;
                if redirects > MAX_REDIRECTS {
                    return Err("too many redirects".into());
                }
                let loc = loc.to_str().map_err(|_| "invalid Location header".to_string())?;
                current = current
                    .join(loc)
                    .map_err(|e| format!("invalid redirect target: {e}"))?;
                // NOTE (2B limitation): method/body are re-sent unchanged; 301/302/303
                // POST->GET rewriting is deferred to 2C's redirect-mode handling.
                continue;
            }
        }

        let status_text = status.canonical_reason().unwrap_or("").to_string();
        let headers: Vec<(String, String)> = resp
            .headers()
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.as_str().to_string(), s.to_string())))
            .collect();
        let final_url = resp.url().to_string();

        let mut buf: Vec<u8> = Vec::new();
        let mut truncated = false;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| e.to_string())?;
            let remaining = NET_FETCH_BODY_CAP_BYTES - buf.len();
            if chunk.len() > remaining {
                buf.extend_from_slice(&chunk[..remaining]);
                truncated = true;
                break;
            }
            buf.extend_from_slice(&chunk);
        }

        return Ok(NetFetchResponse {
            status: status.as_u16(),
            status_text,
            url: final_url,
            headers,
            body_base64: base64::engine::general_purpose::STANDARD.encode(&buf),
            truncated,
        });
    }
}
```

- [ ] **Step 4: Register the command** (`src-tauri/src/lib.rs`)

Add near the other `mod` declarations (top of file, alphabetical with the rest):
```rust
mod net_fetch;
```
Add inside `tauri::generate_handler![ ... ]`, after the `// llm_request` block:
```rust
            // net_fetch — javascript tool network access (per-origin approval)
            net_fetch::net_fetch,
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd src-tauri && cargo test net_fetch && cargo check`
Expected: PASS (3 tests) and a clean `cargo check`.

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/net_fetch.rs src-tauri/src/lib.rs
git commit -m "feat(net): add net_fetch Tauri command with per-origin approval gate"
```

---

### Task 2: Wire `fetch` into host-API types, engine relay, and the engine dispatcher

**Files:**
- Modify: `src/agent/js-engine/types.ts`
- Modify: `src/js-engine-worker/entry.ts:100-117` (`createRelayHostApi`)
- Modify: `src/agent/js-engine/quickjs-engine.ts` (`invokeHostMethod`)
- Test: `tests/js-engine-protocol.test.ts` (or the existing host-api test)

**Interfaces:**
- Consumes: nothing new.
- Produces: `JsHostApi.fetch(req: JsFetchRequest): Promise<JsFetchResponse>`; the wire types below. `JsHostMethod` gains `"fetch"` automatically (`keyof JsHostApi`).

- [ ] **Step 1: Write the failing test** (`tests/js-engine-protocol.test.ts`)

```ts
import { describe, it, expect } from "vitest";
import type { JsHostApi, JsFetchResponse } from "../src/agent/js-engine/types";

describe("JsHostApi fetch shape", () => {
  it("dispatches a fetch host call with a single request arg", async () => {
    const calls: Array<{ method: string; args: unknown[] }> = [];
    const host: Pick<JsHostApi, "fetch"> = {
      fetch: async (req) => {
        calls.push({ method: "fetch", args: [req] });
        return {
          status: 200, statusText: "OK", url: req.url,
          headers: [["content-type", "text/plain"]], bodyBase64: "aGk=", truncated: false,
        } satisfies JsFetchResponse;
      },
    };
    const res = await host.fetch({ url: "https://x.test/", headers: [] });
    expect(res.status).toBe(200);
    expect(calls[0]!.args[0]).toMatchObject({ url: "https://x.test/" });
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/js-engine-protocol.test.ts`
Expected: FAIL — `JsFetchResponse` not exported.

- [ ] **Step 3: Add the wire types** (`src/agent/js-engine/types.ts`, in the `JsHostApi` block)

```ts
/** Request payload for the `net_fetch` host method (matches Rust NetFetchRequest). */
export interface JsFetchRequest {
  url: string;
  method?: string;
  headers: Array<[string, string]>;
  bodyText?: string;
  bodyBase64?: string;
}

/** Response payload from `net_fetch` (matches Rust NetFetchResponse). */
export interface JsFetchResponse {
  status: number;
  statusText: string;
  url: string;
  headers: Array<[string, string]>;
  bodyBase64: string;
  truncated: boolean;
}
```
Add to the `JsHostApi` interface:
```ts
  fetch(req: JsFetchRequest): Promise<JsFetchResponse>;
```

- [ ] **Step 4: Extend the engine-worker relay** (`src/js-engine-worker/entry.ts`, inside `createRelayHostApi`'s returned object)

```ts
      fetch: (req) => call("fetch", [req]),
```

- [ ] **Step 5: Extend the engine dispatcher** (`src/agent/js-engine/quickjs-engine.ts`, `invokeHostMethod` switch)

```ts
    case "fetch":
      return host.fetch(args[0] as import("./types").JsFetchRequest);
```
(Prefer a top-of-file `import type { JsFetchRequest }` and use it bare; the inline `import(...)` form above is only shown to make the case self-contained — hoist it per project convention.)

- [ ] **Step 6: Run to verify it passes**

Run: `npx vitest run tests/js-engine-protocol.test.ts && npm run build`
Expected: PASS + clean type-check.

- [ ] **Step 7: Commit**

```bash
git add src/agent/js-engine/types.ts src/js-engine-worker/entry.ts src/agent/js-engine/quickjs-engine.ts
git commit -m "feat(js-engine): add fetch to JsHostApi wire types and relay"
```

---

### Task 3: `createNetHostApi` — the withApproval-wrapped host method

**Files:**
- Create: `src/agent/js-engine/net-host-api.ts`
- Test: `tests/net-fetch-host-api.test.ts`

**Interfaces:**
- Consumes: `withApproval` (injected), `RequestPlatformApprovalParams` (`src/pi-rpc/types.ts`), `JsFetchRequest`/`JsFetchResponse`.
- Produces: `createNetHostApi(opts): Pick<JsHostApi, "fetch">`.

- [ ] **Step 1: Write the failing test** (`tests/net-fetch-host-api.test.ts`)

```ts
import { describe, it, expect, vi } from "vitest";
import { createNetHostApi } from "../src/agent/js-engine/net-host-api";
import type { JsFetchResponse } from "../src/agent/js-engine/types";

const OK: JsFetchResponse = {
  status: 200, statusText: "OK", url: "https://x.test/",
  headers: [], bodyBase64: "", truncated: false,
};

describe("createNetHostApi", () => {
  it("passes { req } to net_fetch and returns the response", async () => {
    const invoke = vi.fn().mockResolvedValue(OK);
    const requestUI = vi.fn();
    // Pass-through withApproval (no NeedsApproval thrown).
    const withApproval = async <T>(fn: () => Promise<T>) => fn();
    const host = createNetHostApi({ invoke: invoke as never, requestUI: requestUI as never, withApproval });
    const res = await host.fetch({ url: "https://x.test/", headers: [] });
    expect(res).toEqual(OK);
    expect(invoke).toHaveBeenCalledWith("net_fetch", { req: { url: "https://x.test/", headers: [] } });
  });

  it("retries via withApproval on NeedsApproval", async () => {
    const invoke = vi
      .fn()
      .mockRejectedValueOnce(new Error("NeedsApproval:tok:network_fetch:https://x.test"))
      .mockResolvedValueOnce(OK);
    const requestUI = vi.fn().mockResolvedValue({ token: "tok", lifetime: "session" });
    // Use the real withApproval to prove the wiring.
    const { withApproval } = await import("../src/agent/pi-rpc-server");
    const host = createNetHostApi({ invoke: invoke as never, requestUI: requestUI as never, withApproval });
    const res = await host.fetch({ url: "https://x.test/", headers: [] });
    expect(res).toEqual(OK);
    expect(requestUI).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledTimes(2);
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/net-fetch-host-api.test.ts`
Expected: FAIL — module not found.

- [ ] **Step 3: Write the implementation** (`src/agent/js-engine/net-host-api.ts`)

```ts
// Network host API — createNetHostApi wires the `fetch` JsHostApi method to the
// Rust `net_fetch` command, wrapping the invoke in `withApproval` so a
// per-origin NeedsApproval surfaces the platform-approval sheet and the call
// replays after the user grants. `withApproval` is injected (not imported)
// to keep js-engine free of a pi-rpc-server import edge.
import type { invoke as tauriInvoke } from "@tauri-apps/api/core";
import type { RequestPlatformApprovalParams } from "../../pi-rpc/types";
import type { JsFetchResponse, JsHostApi } from "./types";

type InvokeFn = typeof tauriInvoke;

type RequestApprovalUI = (
  method: "request_platform_approval",
  params: RequestPlatformApprovalParams,
) => Promise<{ token: string; lifetime: "once" | "session" | "project" }>;

export interface CreateNetHostApiOptions {
  invoke: InvokeFn;
  requestUI: RequestApprovalUI;
  withApproval: <T>(fn: () => Promise<T>, requestUI: RequestApprovalUI) => Promise<T>;
}

export function createNetHostApi(opts: CreateNetHostApiOptions): Pick<JsHostApi, "fetch"> {
  return {
    fetch: (req) =>
      opts.withApproval(() => opts.invoke<JsFetchResponse>("net_fetch", { req }), opts.requestUI),
  };
}
```

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/net-fetch-host-api.test.ts`
Expected: PASS (2 tests).

- [ ] **Step 5: Commit**

```bash
git add src/agent/js-engine/net-host-api.ts tests/net-fetch-host-api.test.ts
git commit -m "feat(js-engine): createNetHostApi wrapping net_fetch in withApproval"
```

---

### Task 4: Guest surface — `Headers`/`Request`/`Response`/`fetch` + codecs

**Files:**
- Create: `src/agent/js-engine/fetch-guest.ts` (exports `FETCH_GUEST_SOURCE`)
- Modify: `src/agent/js-engine/quickjs-engine.ts` (`installGlobals` — evaluate `FETCH_GUEST_SOURCE` after the `console`/`fs` setup)
- Test: `tests/js-engine-fetch.test.ts` (drives real `QuickJsEngine` with a mock host)

**Interfaces:**
- Consumes: `__pidroid_host_call("fetch", JSON.stringify([JsFetchRequest]))` (already wired in Task 2).
- Produces: guest globals `fetch`, `Headers`, `Request`, `Response`.

- [ ] **Step 1: Write the failing test** (`tests/js-engine-fetch.test.ts`)

```ts
import { describe, it, expect } from "vitest";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
import type { JsHostApi, JsFetchRequest, JsFetchResponse } from "../src/agent/js-engine/types";

function mockHost(handler: (req: JsFetchRequest) => JsFetchResponse): JsHostApi {
  const notImpl = () => { throw new Error("not used"); };
  return {
    readFile: notImpl as never, writeFile: notImpl as never, readDir: notImpl as never,
    stat: notImpl as never, exists: notImpl as never, mkdir: notImpl as never, glob: notImpl as never,
    fetch: async (req) => handler(req),
  };
}

const b64 = (s: string) => Buffer.from(s, "utf-8").toString("base64");
const signal = () => new AbortController().signal;

describe("guest fetch", () => {
  it("resolves a Response with ok/status/headers/text/json", async () => {
    const host = mockHost(() => ({
      status: 200, statusText: "OK", url: "https://x.test/",
      headers: [["Content-Type", "application/json"]], bodyBase64: b64('{"a":1}'), truncated: false,
    }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const res = await fetch("https://x.test/");
      const body = await res.json();
      return { ok: res.ok, status: res.status, ct: res.headers.get("content-type"), a: body.a };
    `, { host, timeout: 5000, signal: signal() });
    expect(r.error).toBeUndefined();
    expect(JSON.parse(r.output)).toEqual({ ok: true, status: 200, ct: "application/json", a: 1 });
  });

  it("4xx resolves with ok:false (does not throw)", async () => {
    const host = mockHost(() => ({
      status: 404, statusText: "Not Found", url: "https://x.test/",
      headers: [], bodyBase64: b64("nope"), truncated: false,
    }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const res = await fetch("https://x.test/missing");
      return { ok: res.ok, status: res.status, body: await res.text() };
    `, { host, timeout: 5000, signal: signal() });
    expect(JSON.parse(r.output)).toEqual({ ok: false, status: 404, body: "nope" });
  });

  it("Headers are case-insensitive and second body read throws", async () => {
    const host = mockHost(() => ({
      status: 200, statusText: "OK", url: "https://x.test/", headers: [], bodyBase64: b64("hi"), truncated: false,
    }));
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      const h = new Headers(); h.append("X-A", "1"); h.append("x-a", "2");
      const res = await fetch("https://x.test/");
      await res.text();
      let threw = false;
      try { await res.text(); } catch { threw = true; }
      return { combined: h.get("x-a"), threw };
    `, { host, timeout: 5000, signal: signal() });
    expect(JSON.parse(r.output)).toEqual({ combined: "1, 2", threw: true });
  });

  it("rejects a non-http scheme with a TypeError", async () => {
    const host = mockHost(() => { throw new Error("should not reach host"); });
    const engine = new QuickJsEngine();
    const r = await engine.exec(`
      try { await fetch("file:///etc/passwd"); return "no throw"; }
      catch (e) { return e.name + ":" + (e.message.includes("scheme") || e.message.includes("URL")); }
    `, { host, timeout: 5000, signal: signal() });
    expect(r.output).toContain("TypeError");
  });
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/js-engine-fetch.test.ts`
Expected: FAIL — `fetch`/`Headers` undefined in guest.

- [ ] **Step 3: Write the guest source** (`src/agent/js-engine/fetch-guest.ts`)

The source is a single template-literal evaluated inside the QuickJS context. QuickJS has `Uint8Array`/`ArrayBuffer`/`Symbol.iterator` but **no** `TextEncoder`/`TextDecoder`/`atob`/`btoa`/`URL`, so codecs are hand-rolled and scheme validation is a regex (Rust does authoritative parsing/origin).

```ts
// Guest-side WHATWG-aligned fetch surface for the javascript tool (Phase 2B,
// non-streaming). Injected verbatim into the QuickJS context by
// quickjs-engine.ts. Transport is a single host call returning a fully-
// buffered base64 body. See docs/superpowers/specs/2026-07-15-javascript-
// fetch-network-permissions-design.md § 6. Streaming/AbortSignal/Blob/FormData
// are Phase 2C — deliberately absent here.
export const FETCH_GUEST_SOURCE = String.raw`
(() => {
  const HOST = globalThis.__pidroid_host_call;

  // --- base64 <-> bytes ---
  const A = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  const R = (() => { const m = {}; for (let i = 0; i < A.length; i++) m[A[i]] = i; return m; })();
  function bytesToBase64(bytes) {
    let out = "";
    for (let i = 0; i < bytes.length; i += 3) {
      const b0 = bytes[i], b1 = bytes[i + 1], b2 = bytes[i + 2];
      out += A[b0 >> 2];
      out += A[((b0 & 3) << 4) | (b1 === undefined ? 0 : b1 >> 4)];
      out += b1 === undefined ? "=" : A[((b1 & 15) << 2) | (b2 === undefined ? 0 : b2 >> 6)];
      out += b2 === undefined ? "=" : A[b2 & 63];
    }
    return out;
  }
  function base64ToBytes(str) {
    const s = str.replace(/[^A-Za-z0-9+/]/g, "");
    const out = new Uint8Array((s.length * 3) >> 2);
    let p = 0;
    for (let i = 0; i < s.length; i += 4) {
      const c0 = R[s[i]], c1 = R[s[i + 1]], c2 = R[s[i + 2]], c3 = R[s[i + 3]];
      out[p++] = (c0 << 2) | (c1 >> 4);
      if (s[i + 2] !== undefined) out[p++] = ((c1 & 15) << 4) | (c2 >> 2);
      if (s[i + 3] !== undefined) out[p++] = ((c2 & 3) << 6) | c3;
    }
    return out.subarray(0, p);
  }

  // --- utf-8 ---
  function utf8Encode(str) {
    const bytes = [];
    for (let i = 0; i < str.length; i++) {
      let c = str.charCodeAt(i);
      if (c >= 0xd800 && c <= 0xdbff && i + 1 < str.length) {
        const c2 = str.charCodeAt(i + 1);
        if (c2 >= 0xdc00 && c2 <= 0xdfff) { c = 0x10000 + ((c - 0xd800) << 10) + (c2 - 0xdc00); i++; }
      }
      if (c < 0x80) bytes.push(c);
      else if (c < 0x800) bytes.push(0xc0 | (c >> 6), 0x80 | (c & 0x3f));
      else if (c < 0x10000) bytes.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 0x3f), 0x80 | (c & 0x3f));
      else bytes.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 0x3f), 0x80 | ((c >> 6) & 0x3f), 0x80 | (c & 0x3f));
    }
    return new Uint8Array(bytes);
  }
  function utf8Decode(bytes) {
    let out = "", i = 0;
    while (i < bytes.length) {
      const b = bytes[i++];
      let cp;
      if (b < 0x80) cp = b;
      else if (b < 0xe0) cp = ((b & 0x1f) << 6) | (bytes[i++] & 0x3f);
      else if (b < 0xf0) cp = ((b & 0x0f) << 12) | ((bytes[i++] & 0x3f) << 6) | (bytes[i++] & 0x3f);
      else { cp = ((b & 0x07) << 18) | ((bytes[i++] & 0x3f) << 12) | ((bytes[i++] & 0x3f) << 6) | (bytes[i++] & 0x3f); }
      if (cp > 0xffff) { cp -= 0x10000; out += String.fromCharCode(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff)); }
      else out += String.fromCharCode(cp);
    }
    return out;
  }

  // --- Headers (case-insensitive, combine on append) ---
  class Headers {
    constructor(init) {
      this._m = new Map(); // lowercased name -> combined value
      if (init instanceof Headers) for (const [k, v] of init) this.append(k, v);
      else if (Array.isArray(init)) for (const [k, v] of init) this.append(k, v);
      else if (init && typeof init === "object") for (const k of Object.keys(init)) this.append(k, init[k]);
    }
    append(name, value) {
      const k = String(name).toLowerCase(), v = String(value);
      this._m.set(k, this._m.has(k) ? this._m.get(k) + ", " + v : v);
    }
    set(name, value) { this._m.set(String(name).toLowerCase(), String(value)); }
    get(name) { const v = this._m.get(String(name).toLowerCase()); return v === undefined ? null : v; }
    has(name) { return this._m.has(String(name).toLowerCase()); }
    delete(name) { this._m.delete(String(name).toLowerCase()); }
    forEach(cb, thisArg) { for (const [k, v] of this._m) cb.call(thisArg, v, k, this); }
    *entries() { for (const e of this._m) yield e; }
    *keys() { for (const k of this._m.keys()) yield k; }
    *values() { for (const v of this._m.values()) yield v; }
    [Symbol.iterator]() { return this._m[Symbol.iterator](); }
  }

  const KNOWN = new Set(["GET","HEAD","POST","PUT","DELETE","PATCH","OPTIONS","CONNECT","TRACE"]);
  function normMethod(m) { const u = String(m || "GET").toUpperCase(); return KNOWN.has(u) ? u : String(m); }

  // --- Body mixin: single-use over a byte buffer ---
  function installBody(obj, bytes) {
    obj._bytes = bytes; obj._used = false;
    const consume = () => {
      if (obj._used) throw new TypeError("body already used");
      obj._used = true;
      return obj._bytes;
    };
    Object.defineProperty(obj, "bodyUsed", { get() { return obj._used; } });
    obj.arrayBuffer = async () => { const b = consume(); return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength); };
    obj.text = async () => utf8Decode(consume());
    obj.json = async () => JSON.parse(utf8Decode(consume()));
  }

  class Request {
    constructor(input, init) {
      init = init || {};
      const url = input instanceof Request ? input.url : String(input);
      this.url = url;
      this.method = normMethod(init.method || (input instanceof Request ? input.method : "GET"));
      this.headers = new Headers(init.headers || (input instanceof Request ? input.headers : undefined));
      this._bodyInit = init.body !== undefined ? init.body : (input instanceof Request ? input._bodyInit : undefined);
    }
    clone() { return new Request(this.url, { method: this.method, headers: this.headers, body: this._bodyInit }); }
  }

  class Response {
    constructor(body, init) {
      init = init || {};
      this.status = init.status === undefined ? 200 : init.status;
      this.statusText = init.statusText === undefined ? "" : init.statusText;
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = new Headers(init.headers);
      this.url = init.url || "";
      this.redirected = !!init.redirected;
      this.type = init.type || "default";
      let bytes;
      if (body == null) bytes = new Uint8Array(0);
      else if (body instanceof Uint8Array) bytes = body;
      else if (body instanceof ArrayBuffer) bytes = new Uint8Array(body);
      else bytes = utf8Encode(String(body));
      installBody(this, bytes);
    }
    static json(data, init) {
      const r = new Response(JSON.stringify(data), init);
      if (!r.headers.has("content-type")) r.headers.set("content-type", "application/json");
      return r;
    }
    static error() { const r = new Response(null, { status: 0 }); r.type = "error"; return r; }
  }

  // --- fetch ---
  function encodeBody(bodyInit) {
    // Returns { bodyText } or { bodyBase64 } or {} for the host request.
    if (bodyInit == null) return {};
    if (typeof bodyInit === "string") return { bodyText: bodyInit };
    if (bodyInit instanceof ArrayBuffer) return { bodyBase64: bytesToBase64(new Uint8Array(bodyInit)) };
    if (ArrayBuffer.isView(bodyInit)) return { bodyBase64: bytesToBase64(new Uint8Array(bodyInit.buffer, bodyInit.byteOffset, bodyInit.byteLength)) };
    if (bodyInit && typeof bodyInit.toString === "function") return { bodyText: bodyInit.toString() }; // URLSearchParams-like
    return { bodyText: String(bodyInit) };
  }

  async function fetch(input, init) {
    const req = new Request(input, init);
    if (!/^https?:\/\//i.test(req.url)) {
      throw new TypeError("Failed to fetch: only http and https URLs are supported (got: " + req.url + ")");
    }
    const headers = [];
    for (const [k, v] of req.headers) headers.push([k, v]);
    const hostReq = Object.assign({ url: req.url, method: req.method, headers }, encodeBody(req._bodyInit));
    let raw;
    try {
      raw = JSON.parse(await HOST("fetch", JSON.stringify([hostReq])));
    } catch (e) {
      // Transport/approval failures surface as a fetch TypeError per spec.
      throw new TypeError("Failed to fetch: " + (e && e.message ? e.message : String(e)));
    }
    const res = new Response(base64ToBytes(raw.bodyBase64), {
      status: raw.status, statusText: raw.statusText, headers: raw.headers,
      url: raw.url, redirected: raw.url !== req.url, type: "basic",
    });
    res.truncated = raw.truncated;
    return res;
  }

  globalThis.Headers = Headers;
  globalThis.Request = Request;
  globalThis.Response = Response;
  globalThis.fetch = fetch;
})();
`;
```

- [ ] **Step 4: Inject the source** (`src/agent/js-engine/quickjs-engine.ts`)

Add a top-of-file import:
```ts
import { FETCH_GUEST_SOURCE } from "./fetch-guest";
```
In `installGlobals`, after the existing `console`/`fs` setup `evalCode` succeeds (after `setup.value.dispose();`), evaluate the fetch source:
```ts
    const fetchSetup = ctx.evalCode(FETCH_GUEST_SOURCE, "fetch-setup.js");
    if (fetchSetup.error) {
      const dumped = ctx.dump(fetchSetup.error);
      fetchSetup.error.dispose();
      throw new Error(`js-engine fetch setup failed: ${formatGuestError(dumped)}`);
    }
    fetchSetup.value.dispose();
```

- [ ] **Step 5: Run to verify it passes**

Run: `npx vitest run tests/js-engine-fetch.test.ts`
Expected: PASS (4 tests).

- [ ] **Step 6: Commit**

```bash
git add src/agent/js-engine/fetch-guest.ts src/agent/js-engine/quickjs-engine.ts tests/js-engine-fetch.test.ts
git commit -m "feat(js-engine): guest Headers/Request/Response/fetch surface (2B)"
```

---

### Task 5: WPT conformance harness

**Files:**
- Create: `tests/wpt/fetch/` (vendored subset — see step 1)
- Create: `tests/js-engine-fetch-wpt.test.ts`

**Interfaces:** none new — runs guest code through `QuickJsEngine` and asserts WPT `assert_*` helpers pass.

- [ ] **Step 1: Vendor the network-independent WPT subset**

Copy from `web-platform-tests/wpt` (pin the commit in a `tests/wpt/PINNED_COMMIT` file) only the files that exercise the classes without a live server or streams:
- `fetch/api/headers/headers-basic.any.js`
- `fetch/api/headers/headers-combine.any.js`
- `fetch/api/headers/headers-casing.any.js`
- `fetch/api/response/response-init-001.any.js`
- `fetch/api/response/response-consume-empty.any.js`
- `fetch/api/request/request-structure.any.js` (trim the members we don't implement)

Add `tests/wpt/PINNED_COMMIT` recording the source revision. Note in a `tests/wpt/README.md` which members are intentionally skipped (streaming, Blob, FormData) — these are 2C.

- [ ] **Step 2: Write the runner** (`tests/js-engine-fetch-wpt.test.ts`)

Provide a minimal `testharness` shim (`test(fn, name)`, `promise_test`, `assert_equals`, `assert_true`, `assert_throws_js`) as a guest prelude string, concatenate each vendored `.any.js`, run through `QuickJsEngine` with a mock host, and assert zero failures were collected. Fail the vitest case with the WPT failure names if any collected.

```ts
import { describe, it, expect } from "vitest";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { QuickJsEngine } from "../src/agent/js-engine/quickjs-engine";
// mockHost + HARNESS_SHIM (test(), assert_*, collecting failures into __wpt_failures)
// defined in the test file; see step 1 for the shim contract.

const DIR = join(__dirname, "wpt/fetch/api");

describe("WPT fetch conformance (2B subset)", () => {
  for (const file of walk(DIR)) {
    it(`WPT: ${file}`, async () => {
      const src = HARNESS_SHIM + "\n" + readFileSync(file, "utf-8") + "\nreturn JSON.stringify(globalThis.__wpt_failures);";
      const engine = new QuickJsEngine();
      const r = await engine.exec(src, { host: mockHost(), timeout: 15000, signal: new AbortController().signal });
      expect(r.error, r.error).toBeUndefined();
      expect(JSON.parse(r.output)).toEqual([]);
    });
  }
});
```

- [ ] **Step 3: Run and iterate to green**

Run: `npx vitest run tests/js-engine-fetch-wpt.test.ts`
Expected: PASS. Where a genuine spec gap is found, fix `fetch-guest.ts`. Where a member is intentionally 2C, trim it from the vendored file and record it in `tests/wpt/README.md`.

- [ ] **Step 4: Commit**

```bash
git add tests/wpt tests/js-engine-fetch-wpt.test.ts
git commit -m "test(js-engine): WPT conformance harness for the 2B fetch subset"
```

---

### Task 6: Worker wiring + approval label

**Files:**
- Modify: `src/agent/worker.ts:309-325` (compose fs + net host into `JsEngineManager`)
- Modify: `src/agent/pi-rpc-server.ts` (`describeAction`)

**Interfaces:**
- Consumes: `createNetHostApi` (Task 3), `withApproval` (`pi-rpc-server.ts`), the hoisted `server` var.
- Produces: a `JsEngineManager` whose host implements the full `JsHostApi` incl. `fetch`.

- [ ] **Step 1: Add the approval label** (`src/agent/pi-rpc-server.ts`, `describeAction` switch)

```ts
    case "network_fetch": return `Allow agent to make network requests to: ${target}`;
```

- [ ] **Step 2: Compose the host** (`src/agent/worker.ts`)

Add imports:
```ts
import { createNetHostApi } from "./js-engine/net-host-api";
import { withApproval } from "./pi-rpc-server";
```
Replace `host: createFsHostApi(invoke),` with a composed host that threads a lazy `requestUI` (the `server` var is assigned later — mirror `ui.confirm`'s lazy read):
```ts
    host: {
      ...createFsHostApi(invoke),
      ...createNetHostApi({
        invoke,
        requestUI: (method, params) =>
          server!.requestUI<{ token: string; lifetime: "once" | "session" | "project" }>(method, params),
        withApproval,
      }),
    },
```

- [ ] **Step 3: Type-check + run the manager tests**

Run: `npm run build && npx vitest run tests/js-engine-manager.test.ts`
Expected: clean type-check; manager tests still pass.

- [ ] **Step 4: Commit**

```bash
git add src/agent/worker.ts src/agent/pi-rpc-server.ts
git commit -m "feat(worker): wire net fetch host into JsEngineManager with approval label"
```

---

### Task 7: Tool description

**Files:**
- Modify: `src/agent/js-tool.ts` (`description`)
- Test: `tests/js-tool-def.test.ts`

- [ ] **Step 1: Update the assertion** (`tests/js-tool-def.test.ts`)

```ts
it("advertises fetch and no longer says fetch is unavailable", () => {
  const def = createJavascriptToolDefinition("/", { manager: {} as never });
  expect(def.description).toMatch(/fetch\(/);
  expect(def.description).not.toMatch(/Not available:[^.]*fetch/);
});
```

- [ ] **Step 2: Run to verify it fails**

Run: `npx vitest run tests/js-tool-def.test.ts`
Expected: FAIL.

- [ ] **Step 3: Edit the description** (`src/agent/js-tool.ts`)

Change the "Available:" clause to include fetch, and replace the "Not available: fetch, …" clause:
```ts
      "Execute a JavaScript program in a sandboxed environment with filesystem access via the `fs` " +
      "API and network access via a WHATWG-style `fetch`. Use for computation, text/JSON " +
      "transformation, batch file operations, and HTTP requests. Top-level `await` is supported. End " +
      "your program with `return <value>;` to produce a completion value. Available: ECMAScript " +
      "built-ins, `console.{log,warn,error}`, `fs.{readFile,writeFile,readDir,stat,exists,mkdir,glob}`, " +
      "and `fetch(url, {method, headers, body})` returning a Response (`.ok/.status/.headers/.text()/" +
      "`.json()/.arrayBuffer()`); `Headers`/`Request`/`Response` are available. Every request prompts " +
      "the user for per-origin permission. Response bodies are buffered (10MB cap) — no streaming, no " +
      "WebSocket. Not available: WebAssembly, Node built-ins, timers, or bash — that absence is the " +
      "sandbox. Runaway or over-budget code is terminated; the `error` field explains why.",
```

- [ ] **Step 4: Run to verify it passes**

Run: `npx vitest run tests/js-tool-def.test.ts`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/agent/js-tool.ts tests/js-tool-def.test.ts
git commit -m "docs(js-tool): document fetch in the tool description"
```

---

### Task 8: Playwright E2E — approval dialog + response

**Files:**
- Create: `tests/e2e/javascript-fetch-journey.spec.ts`

**Interfaces:** drives the real stack with the Tauri IPC mock (`tests/e2e/fixtures/tauri-mock.ts`). Mock `net_fetch` to (a) return a `NeedsApproval:` rejection until a grant is recorded, then (b) resolve a canned `NetFetchResponse`. Mock the approval sheet acceptance.

- [ ] **Step 1: Write the spec**

Cover three journeys:
1. Guest `fetch("https://api.example.test/x")` → approval sheet appears with the origin `https://api.example.test` → user grants Session → response `ok:true`, body visible in the tool result.
2. User **denies** → guest sees a `TypeError` (assert the tool result surfaces the fetch failure).
3. A **second** request to the same origin does **not** re-open the sheet (grant remembered).

Extend `tests/e2e/fixtures/tauri-mock.ts` with a `net_fetch` handler backed by an in-memory grant set keyed by origin, minting `NeedsApproval:` exactly as Rust does so `withApproval` drives the same path.

- [ ] **Step 2: Run**

Run: `PIDROID_PW_CHROMIUM_PATH=/opt/pw-browsers/chromium-*/chrome-linux/chrome npm run test:e2e -- javascript-fetch-journey` (in CI, plain `npm run test:e2e`).
Expected: PASS (3 journeys).

- [ ] **Step 3: Commit**

```bash
git add tests/e2e/javascript-fetch-journey.spec.ts tests/e2e/fixtures/tauri-mock.ts
git commit -m "test(e2e): javascript fetch approval + response journeys"
```

---

### Task 9: Android emulator spec (MANDATORY)

**Files:**
- Create: `tests/android/javascript-fetch.spec.ts`

**Interfaces:** real device, real Tauri IPC, real `reqwest`. Use the worker test-seam to run a guest program and drive the approval grant, then assert the response. Point `fetch` at a **loopback** target the test controls (e.g. `adb reverse` the host dev server that global-setup already exposes on `tcp:1420`) so the test is hermetic and needs no external network.

- [ ] **Step 1: Write the spec** — mirror `tests/android/bash.spec.ts` structure (force-stop + clear data lifecycle). Steps: boot; via the test seam, exec a guest program that fetches `http://127.0.0.1:1420/<known static asset>`; observe the `request_platform_approval` surfaced for origin `http://127.0.0.1:1420`; grant it; assert the guest received `status:200` and the expected body bytes.

- [ ] **Step 2: Run**

Run: `npm run test:android:bash` (fast subset build+install) then `npx vitest run --config vitest.android.config.ts tests/android/javascript-fetch.spec.ts`.
Expected: PASS. If the emulator is missing, start one (`emulator -avd <name> -no-snapshot-load &` + `adb wait-for-device`); if genuinely unavailable, REPORT BLOCKED — do not skip.

- [ ] **Step 3: Commit**

```bash
git add tests/android/javascript-fetch.spec.ts
git commit -m "test(android): javascript fetch end-to-end with per-origin approval"
```

---

### Task 10: Docs

**Files:**
- Modify: `docs/architecture/security.md` (new "Network access: `net_fetch`" section, mirroring the LLM allowlist section — per-origin `ApprovalStore` gate, manual redirect re-check, no direct fetch via CSP).
- Modify: `docs/superpowers/specs/2026-07-14-javascript-tool-design.md` (§ Phasing: mark "Phase 3 — network" as partially delivered by 2B; link this plan and the 2C plan).
- Modify: `docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md` (note fetch delivered for the javascript tool).

- [ ] **Step 1: Write the security.md section** — document `net_fetch`: enforcement in Rust, action `network_fetch`, target = WHATWG origin, `Once/Session/Project` lifetimes, per-hop redirect re-check, 10MB cap, and that CSP still blocks any direct guest network so `net_fetch` is the only path.

- [ ] **Step 2: Update the two plan/spec docs** as above.

- [ ] **Step 3: Commit**

```bash
git add docs/architecture/security.md docs/superpowers/specs/2026-07-14-javascript-tool-design.md docs/superpowers/plans/2026-05-17-pidroid-phases-overview.md
git commit -m "docs: document net_fetch security model and 2B fetch delivery"
```

---

## Self-Review

**Spec coverage** (against the design spec § 5–9):
- § 5 component table → Tasks 1 (net_fetch), 3 (net-host-api), 4 (guest classes), 2 (types/relay/engine), 6 (worker wiring + describeAction), 7 (tool description). ✅
- § 6 guest surface (Headers/Request/Response, error-status-resolves, header list, base64 body) → Task 4 + tests. ✅
- § 7 redirects (manual, per-origin re-check, hop cap) → Task 1 loop. ✅
- § 9 testing layers → Tasks 4/5 (vitest+WPT), 8 (Playwright), 9 (Android). ✅
- Decision 3 (origin target) → Task 1 `origin_of` + test. ✅ Decision 1 (Once/Session/Project) → reused `ApprovalStore`, exercised in Task 8 journey 3. ✅

**Type consistency:** `NetFetchRequest`/`NetFetchResponse` (Rust, snake_case) ↔ `JsFetchRequest`/`JsFetchResponse` (TS, camelCase) — the field name mapping is deliberate and localized to the serde boundary. **Action:** confirm Tauri's serde config serializes the TS `{ req: {...} }` payload to `NetFetchRequest` field names — the TS wire type uses `bodyText`/`bodyBase64` while Rust expects `body_text`/`body_base64`. Resolve by adding `#[serde(rename_all = "camelCase")]` to `NetFetchRequest`/`NetFetchResponse` (Tauri commands use camelCase args by convention) **or** by matching field names exactly. Pick `#[serde(rename_all = "camelCase")]` and update Task 1's structs + the `headers`/`body_text`/`body_base64` field names accordingly. (Flagged here rather than silently — verify against how `LlmRequest` fields cross the boundary in `llm_request.rs`, which uses plain snake_case field names that happen to be single words.)

**Placeholder scan:** no "TBD"/"add error handling"/"similar to Task N". WPT vendoring (Task 5 step 1) names exact files; guest source is complete; Rust command is complete.

**Known 2B limitations recorded (→ 2C):** redirect method rewriting, streaming, AbortSignal network cancel, Blob/FormData, full redirect/mode/credentials — all in the 2C plan.

## Execution Handoff

Plan complete. Two execution options:
1. **Subagent-Driven (recommended)** — fresh subagent per task, two-stage review between tasks.
2. **Inline Execution** — execute in-session with checkpoints.

**Ordering note:** Tasks 1–7 are the implementation spine; 8–9 are the required E2E/Android gates; 10 is docs. Do not report DONE until Task 9 (Android) is green — per AGENTS.md this change set is worker-side and unit-green-Android-red has bitten this project before.
