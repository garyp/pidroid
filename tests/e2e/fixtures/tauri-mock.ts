// Browser-side mock for the Tauri IPC layer. Returned as a string so it can
// be injected via Playwright's `page.addInitScript`, which runs before any
// page script (including the worker's tauri-proxy host that the main thread
// installs). The mock services every invoke() the agent worker proxies to
// the main thread, so the real worker → main proxy round-trip is exercised
// end-to-end; only the destination Rust calls are stubbed.
//
// What's mocked:
//   plugin:stronghold|*    — in-memory store, keyed by client name + key
//   fs_*                   — minimal in-memory file map; sessions go through
//                            OPFS (browser-native), so fs_* is only used by
//                            legacy auth migration and stays mostly empty
//   read_resource          — returns the bundled models.json text
//   llm_set_active_provider — no-op
//   net_fetch               — per-origin approval gate + canned response,
//                             mirrors src-tauri/src/net_fetch.rs exactly
//   approval_grant           — records the grant so a retried net_fetch for
//                             that origin succeeds; approval_request/
//                             approval_revoke are no-ops (unused by src/)
//   platform_info          — { platform: "test" }
//
// Channel-based streaming (llm_request) is NOT routed here — the worker
// reaches its LLM through llm-fetch-mock.ts (Vite alias) instead, so the
// SSE-streaming path stays isolated from the Tauri proxy.

export const tauriMockInitScript = `
(() => {
  if (window.__TAURI_INTERNALS__ && !window.__PIDROID_E2E_TAURI_MOCK__) return;
  window.__PIDROID_E2E_TAURI_MOCK__ = true;

  const callbacks = new Map(); // leak is bounded by page lifetime; tests reset between specs
  let nextCallbackId = 1;

  // Spy log — tests can read window.__pidroidTauriCalls to assert which
  // Tauri commands were invoked and with what arguments.
  window.__pidroidTauriCalls = [];

  // ── In-memory backends ──────────────────────────────────────────────
  // Stronghold values are byte arrays (Uint8Array roundtripped through JSON
  // arrays) — match the real plugin's wire shape so getCredential's
  // \`Uint8Array.from(v)\` decode works.
  const strongholdStore = new Map(); // key: client||recordKey → number[]
  const fsFiles = new Map(); // path → string

  // ── net_fetch / platform-approval state ─────────────────────────────
  // Mirrors Rust's ApprovalStore for the "network_fetch" scope: a set of
  // origins the user has already granted, and pending token → origin for
  // approvals not yet resolved. Scoped to this IIFE's closure, so it resets
  // naturally on every navigation (this script re-runs on every page.goto,
  // including the fixture's clean about:blank hop between tests).
  const grantedFetchOrigins = new Set();
  const pendingFetchApprovals = new Map(); // token -> origin
  let nextApprovalTokenId = 1;

  function fetchOriginOf(url) {
    try {
      return new URL(String(url)).origin;
    } catch {
      return String(url);
    }
  }

  // Inline mirrors of src/lib/binary-envelope.ts (this script cannot import).
  const te = (s) => new TextEncoder().encode(s);
  function encodeEnvelopeInline(meta, payload) {
    const metaBytes = te(JSON.stringify(meta));
    const out = new Uint8Array(4 + metaBytes.length + payload.length);
    new DataView(out.buffer).setUint32(0, metaBytes.length, true);
    out.set(metaBytes, 4);
    out.set(payload, 4 + metaBytes.length);
    return out;
  }
  function decodeEnvelopeInline(value) {
    const bytes = value instanceof Uint8Array ? value : new Uint8Array(value);
    const metaLen = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(0, true);
    const meta = JSON.parse(new TextDecoder().decode(bytes.subarray(4, 4 + metaLen)));
    return { meta, payload: bytes.subarray(4 + metaLen) };
  }
  // fsFiles now stores Uint8Array values; bytesOf tolerates legacy string seeds.
  const bytesOf = (v) => (typeof v === "string" ? te(v) : v);

  // Pre-seed an Anthropic API key so the agent worker boots into a
  // credentials-available state. The StrongholdAuthStorage adapter stores
  // its entire payload at key "credentials/auth-storage/json-blob".
  const encoder = new TextEncoder();
  const seedJson = JSON.stringify({
    anthropic: { type: "api_key", key: "sk-test-e2e-anthropic-key" },
  });
  strongholdStore.set(
    "pidroid-vault||credentials/auth-storage/json-blob",
    Array.from(encoder.encode(seedJson)),
  );

  // Synthetic models.json text — pi-coding-agent only checks .pi entries.
  const MOCK_MODELS_JSON = JSON.stringify({
    name: "@earendil-works/pi-coding-agent",
    version: "0.74.0",
  });

  // Shared by the fs_read_file and fs_read_bytes cases (bundled read-only mount).
  const MOCK_BUNDLED_README =
    "# pi-coding-agent (E2E mock)\\n\\nThis is the bundled README served by the mock BundledResourcesDriver. It is used by E2E tests to verify that the read tool can fetch bundled documentation from the /assets/pi-coding-agent mount without hitting the real Rust backend.\\n\\nLorem ipsum placeholder so the content length exceeds 100 characters as required by the test assertion.";

  function strongholdHandle(cmd, args) {
    switch (cmd) {
      case "plugin:stronghold|initialize":
      case "plugin:stronghold|load":
      case "plugin:stronghold|destroy":
      case "plugin:stronghold|save":
        return null;
      case "plugin:stronghold|save_store_record": {
        // If the test has set the failure flag, reject once then clear it.
        if (window.__pidroidFailStrongholdNext) {
          window.__pidroidFailStrongholdNext = false;
          throw new Error("Stronghold write rejected (test-injected failure)");
        }
        const key = (args.client || "") + "||" + args.key;
        if (args.value == null) strongholdStore.delete(key);
        else strongholdStore.set(key, args.value);
        return null;
      }
      case "plugin:stronghold|create_client":
      case "plugin:stronghold|load_client":
        return null;
      case "plugin:stronghold|get_store_record": {
        const key = (args.client || "") + "||" + args.key;
        return strongholdStore.has(key) ? strongholdStore.get(key) : null;
      }
      case "plugin:stronghold|remove_store_record": {
        const key = (args.client || "") + "||" + args.key;
        strongholdStore.delete(key);
        return null;
      }
      case "plugin:stronghold|execute_procedure":
        return [];
    }
    return undefined;
  }

  async function invoke(cmd, args = {}, _options) {
    // Record every invocation so tests can assert on Tauri command calls.
    window.__pidroidTauriCalls.push({ cmd, args });
    // Tauri events plugin uses its own internal IPC; if anything tries it
    // in tests, return a fake listener id.
    if (cmd === "plugin:event|listen") return { id: nextCallbackId++ };
    if (cmd === "plugin:event|unlisten") return null;

    if (cmd.startsWith("plugin:stronghold|")) {
      const r = strongholdHandle(cmd, args);
      if (r !== undefined) return r;
    }

    if (cmd.startsWith("plugin:path|")) {
      switch (cmd) {
        case "plugin:path|resolve_directory":
          // Map every BaseDirectory enum to the same virtual root —
          // tests don't care about distinct dirs.
          return "/mock/appdata";
        case "plugin:path|resolve":
          return (args.paths ?? []).join("/").replace(/\\/+/g, "/");
        case "plugin:path|normalize":
          return (args.path ?? "").replace(/\\/+/g, "/");
        case "plugin:path|join":
          return (args.paths ?? []).filter(Boolean).join("/");
        case "plugin:path|dirname": {
          const p = String(args.path ?? "");
          const i = p.lastIndexOf("/");
          return i > 0 ? p.slice(0, i) : "/";
        }
        case "plugin:path|basename":
          return String(args.path ?? "").split("/").pop() ?? "";
        case "plugin:path|extname": {
          const name = String(args.path ?? "").split("/").pop() ?? "";
          const i = name.lastIndexOf(".");
          return i > 0 ? name.slice(i + 1) : "";
        }
        case "plugin:path|is_absolute":
          return String(args.path ?? "").startsWith("/");
      }
    }

    switch (cmd) {
      case "llm_set_active_provider":
        return null;
      case "read_resource":
        if (args.name === "models.json") return MOCK_MODELS_JSON;
        return "";
      case "fs_read_file": {
        // Bundled read-only mount: serve a stub README for /assets/pi-coding-agent/* paths.
        // Kept working (decoding against the byte store) until Task 7 removes it.
        const rPath = String(args.path ?? "");
        if (rPath === "/assets/pi-coding-agent/README.md") {
          return MOCK_BUNDLED_README;
        }
        if (rPath.startsWith("/assets/pi-coding-agent/")) {
          throw new Error("not found");
        }
        if (fsFiles.has(rPath)) return new TextDecoder().decode(bytesOf(fsFiles.get(rPath)));
        throw new Error("ENOENT: " + rPath);
      }
      case "fs_write_file": {
        // Bundled read-only mount: reject writes to /assets/pi-coding-agent/*.
        // Kept working (encoding into the byte store) until Task 7 removes it.
        const wPath = String(args.path ?? "");
        if (wPath.startsWith("/assets/pi-coding-agent/")) {
          throw new Error("mount is read-only");
        }
        fsFiles.set(wPath, te(args.content ?? args.contents ?? ""));
        return null;
      }
      case "fs_read_bytes": {
        // MOCK_BUNDLED_README = the README string currently inlined in the
        // fs_read_file case — hoisted to a const above so both cases share it
        // until Task 7 deletes the old one.
        const rPath = String(args.path ?? "");
        if (rPath === "/assets/pi-coding-agent/README.md") return te(MOCK_BUNDLED_README).buffer;
        if (rPath.startsWith("/assets/pi-coding-agent/")) throw new Error("not found");
        // .slice() (not just .buffer) — a value written via fs_write_bytes is
        // a subarray view (decodeEnvelopeInline's payload) whose .buffer is
        // the WHOLE envelope, not just the payload region; .slice() copies
        // out just the view's own bytes before taking .buffer.
        if (fsFiles.has(rPath)) return bytesOf(fsFiles.get(rPath)).slice().buffer;
        throw new Error("ENOENT: " + rPath);
      }
      case "fs_write_bytes": {
        // args IS the raw envelope Uint8Array
        const { meta, payload } = decodeEnvelopeInline(args);
        const wPath = String(meta.path ?? "");
        if (wPath.startsWith("/assets/pi-coding-agent/")) throw new Error("mount is read-only");
        fsFiles.set(wPath, payload);
        return null;
      }
      case "fs_exists":
        return fsFiles.has(args.path);
      case "fs_remove":
        fsFiles.delete(args.path);
        return null;
      case "fs_mkdir":
        return null;
      case "fs_stat":
        throw new Error("[tauri-mock] fs_stat is not stubbed — add a mock or use a different path");
      case "fs_readdir":
        throw new Error("[tauri-mock] fs_readdir is not stubbed — add a mock or use a different path");
      case "fs_realpath":
        return null;
      case "fs_copy_in":
        // Used by export_session_jsonl — accept and record the path.
        fsFiles.set(args.path, te(args.contentBase64 ?? ""));
        return null;
      case "net_fetch": {
        // Mirrors src-tauri/src/net_fetch.rs: per-origin approval gate, then
        // a canned response — now over the binary envelope, not base64.
        // Throws the exact "NeedsApproval:<token>:network_fetch:<origin>"
        // wire format so withApproval's parseNeedsApproval
        // (src/lib/needs-approval.ts) matches unmodified. args IS the raw
        // envelope Uint8Array (mirrors fs_write_bytes above).
        const { meta: req } = decodeEnvelopeInline(args);
        const origin = fetchOriginOf(req.url);
        if (!grantedFetchOrigins.has(origin)) {
          const token = "e2e-fetch-token-" + nextApprovalTokenId++;
          pendingFetchApprovals.set(token, origin);
          throw new Error(\`NeedsApproval:\${token}:network_fetch:\${origin}\`);
        }
        const bodyText = "mock fetch body from " + origin;
        return encodeEnvelopeInline(
          { status: 200, statusText: "OK", url: String(req.url), headers: [["content-type", "text/plain"]], truncated: false },
          te(bodyText),
        ).buffer;
      }
      case "approval_request":
        return null;
      case "approval_grant": {
        // Mirrors Rust's ApprovalStore::grant: resolve the pending token to
        // its origin and record the grant so a retried net_fetch succeeds.
        // "once" is also recorded here (the mock has no separate short-lived
        // scope) — no journey in this suite depends on "once" NOT persisting.
        const origin = pendingFetchApprovals.get(args.token);
        if (origin !== undefined) {
          pendingFetchApprovals.delete(args.token);
          grantedFetchOrigins.add(origin);
        }
        return null;
      }
      case "approval_revoke":
        return null;
      case "list_mounts":
        return {
          version: 1,
          entries: [
            { prefix: "/assets/pi-coding-agent", driver_kind: "bundled_resources", capabilities: { readable: true, writable: false } },
            { prefix: "/home/user/.pi", driver_kind: "js", js_driver_id: "opfs", capabilities: { readable: true, writable: true } },
            { prefix: "/tmp", driver_kind: "js", js_driver_id: "memfs", capabilities: { readable: true, writable: true } },
            { prefix: "/", driver_kind: "sandbox", capabilities: { readable: true, writable: true } },
          ],
          child_mounts: {
            "/": [["assets", "bundled_resources"], ["home", "js"], ["tmp", "js"]],
            "/assets": [["pi-coding-agent", "bundled_resources"]],
            "/home": [["user", "js"]],
            "/home/user": [[".pi", "js"]],
          },
        };
      case "platform_info":
        return { platform: "test", os: "browser", arch: "x64" };
      case "get_current_deep_link":
        // No cold-start deep link in tests — return null.
        return null;
      // ── Phase 6 Task 5d: AgentService commands ─────────────────────────────
      // On desktop and in E2E tests there is no foreground AgentService, so
      // get_agent_service_status always reports not-running. start_agent_service,
      // stop_agent_service, and update_agent_notification are no-ops. agent_send /
      // agent_recv are never called because the in-process Worker path is taken.
      case "get_agent_service_status":
        return { running: false, agent_ready: false };
      case "start_agent_service":
      case "stop_agent_service":
      case "update_agent_notification":
        return null;
      case "agent_send":
      case "agent_recv":
        throw new Error("[tauri-mock] agent_send/agent_recv called in E2E test — service mode should not be active");
      case "oauth_token_refresh":
        // Default: return a canned refresh response so tests that don't
        // override this command still succeed. Individual tests override via
        // addInitScript-injected patched invoke.
        return {
          access_token: "ya29.refreshed-default",
          expires_in: 3600,
          token_type: "Bearer",
        };
      case "open_url":
        // Record the call; return null (no real browser open in tests).
        return null;
      case "share_text":
        // Stub the native Android share sheet — record the call and return
        // success. The real share_text command fires Intent.ACTION_SEND on
        // Android; in E2E tests we just want to verify the extension reaches
        // this point without error.
        return null;
      case "llm_request":
        // Mock fetch handles the real streaming. If anything still reaches
        // here, fail loudly so we notice during tests.
        throw new Error("llm_request hit Tauri mock — llm-fetch alias missed");
    }
    throw new Error("[tauri-mock] unhandled invoke: " + cmd);
  }

  function transformCallback(callback, _once) {
    const id = nextCallbackId++;
    callbacks.set(id, callback);
    return id;
  }

  function runCallback(id, data) {
    const cb = callbacks.get(id);
    cb?.(data);
  }

  window.__TAURI_INTERNALS__ = {
    invoke,
    transformCallback,
    runCallback,
    unregisterCallback: (id) => callbacks.delete(id),
    convertFileSrc: (p) => "asset://" + encodeURIComponent(p),
    callbacks,
    plugins: { path: { sep: "/", delimiter: ":" } },
  };
})();
`;
