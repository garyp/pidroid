// Browser-side mock for the Tauri IPC layer. Returned as a string so it can
// be injected via Playwright's `page.addInitScript`, which runs before any
// page script (including the worker's tauri-proxy host that the main thread
// installs). The mock services every invoke() the agent worker proxies to
// the main thread, so the real worker → main proxy round-trip is exercised
// end-to-end; only the destination Rust calls are stubbed.
//
// What's mocked:
//   plugin:stronghold|*    — sessionStorage-backed store, keyed by client
//                            name + key (survives page.reload() within a
//                            test's own browsing context, like real
//                            on-device Stronghold survives a worker
//                            restart; resets between tests since Playwright
//                            gives each test a fresh context)
//   fs_*                   — minimal in-memory file map; sessions go through
//                            OPFS (browser-native), so fs_* is only used by
//                            legacy auth migration and stays mostly empty
//   read_resource          — returns the bundled models.json text
//   llm_set_active_provider — no-op
//   net_fetch_open/read/abort — streaming fetch the guest fetch() and the
//                             web_fetch tool's fetchBuffered drain both drive:
//                             open runs the per-origin approval gate then
//                             registers a stream; read drains it in bounded
//                             chunks (MOCK_STREAM_MAX_CHUNK_BYTES) across
//                             multiple calls, then done; abort discards it.
//                             A "/echo" URL path mirrors back the request's
//                             body + Content-Type, for Blob/FormData
//                             round-trip journeys.
//   approval_enforce         — layer-2 write-approval gate (LayerDispatcher's
//                             ensureApproved): mirrors Rust's ApprovalStore::check
//                             via the general-purpose approval store below.
//   approval_grant           — records the grant so a retried net_fetch for
//                             that origin succeeds, OR resolves a pending
//                             approval_enforce token (write_extensions etc.);
//                             approval_request/approval_revoke are no-ops
//                             (unused by src/)
//   pin_extension /
//   check_extension_pin      — mirrors src-tauri/src/extension_pins.rs's
//                             ExtensionPinStore: an in-mock Map<name,
//                             {hash, capabilities}>. pin_extension upserts;
//                             check_extension_pin returns
//                             { approved: (pin exists && pin.hash === hash),
//                             capabilities } — same fail-closed semantics as
//                             the Rust store (unpinned name or mismatched
//                             hash both refuse). LayerDispatcher.writeFile
//                             calls pin_extension after an approved write to
//                             /home/user/.pi/resources/extensions/*.js;
//                             OPFSResourceLoader.loadExtensionsAsync calls
//                             check_extension_pin before evaluating each
//                             user-installed bundle.
//   list_mounts              — the mount snapshot, including the Phase-1 split
//                             of /home/user/.pi into per-category sub-mounts
//                             (resources: read+write+approval, agent/sessions:
//                             deny, settings: read+write+approval, etc.) so
//                             LayerDispatcher's per-mount policy exercises the
//                             same allow/deny logic the real Rust registry
//                             produces.
//   platform_info          — { platform: "test" }
//   plugin:file-downloader|* /
//   plugin:local-llm|status  — Task 10: Settings "Local model" section
//                             coverage. Scriptable via
//                             window.__pidroidLocalModelMock (seed
//                             list_downloads() rows, register a
//                             sha256-by-path table, emit DownloadEvents on a
//                             start_download/watch_download Channel, arm a
//                             one-shot cancel_download failure, set the
//                             local-llm|status() payload) — see that block's
//                             doc comment below for the full API and the
//                             Channel-handling rationale.
//   plugin:local-llm|get_device_soc — Task 8 (per-SoC model selection):
//                             scriptable via
//                             window.__pidroidLocalModelMock.setDeviceSoc();
//                             defaults to the desktop stub's all-null shape.
//   plugin:local-llm|load_model/
//   generate/cancel_generation/
//   unload_model             — Task 11: local-model-provider.ts's streamSimple
//                             calls these directly (see
//                             src/extensions-default/local-model-provider.ts).
//                             load_model always succeeds with a canned
//                             backend result; generate() is scripted per-call
//                             via window.__pidroidLocalModelMock.emitGenerateEvent
//                             (see that block's doc comment); cancel_generation/
//                             unload_model are no-ops (not exercised by any
//                             journey yet — no test aborts a local-model
//                             generation).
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
  //
  // Backed by sessionStorage (not a bare in-memory Map) so a genuine
  // page.reload() — the E2E stand-in for a worker restart, since Playwright
  // has no foreground-service re-host seam — actually exercises credential
  // persistence like the real on-device Stronghold file does, instead of
  // silently re-seeding. sessionStorage is scoped to this tab's browsing
  // context, and Playwright's \`page\` fixture gets a fresh context per test,
  // so cross-test isolation is preserved: only reloads *within* one test see
  // continuity.
  const STRONGHOLD_SESSION_KEY = "__pidroidMockStrongholdStore";
  function loadStrongholdStore() {
    try {
      const raw = sessionStorage.getItem(STRONGHOLD_SESSION_KEY);
      if (raw) return new Map(JSON.parse(raw));
    } catch (e) {
      console.warn("[tauri-mock] loadStrongholdStore: sessionStorage read failed, falling back to empty store", e);
    }
    return new Map();
  }
  function persistStrongholdStore() {
    try {
      sessionStorage.setItem(STRONGHOLD_SESSION_KEY, JSON.stringify(Array.from(strongholdStore.entries())));
    } catch (e) {
      console.warn("[tauri-mock] persistStrongholdStore: sessionStorage write failed, store will not persist across reload", e);
    }
  }
  const strongholdStore = loadStrongholdStore(); // key: client||recordKey → number[]
  const fsFiles = new Map(); // path → string

  // ── file-downloader / local-llm plugin mocks (Task 10 — Settings "Local
  // model" E2E coverage, tests/e2e/local-model-settings.spec.ts) ──────────
  // Exposed as window.__pidroidLocalModelMock so a spec can both pre-seed
  // state via an EXTRA page.addInitScript() call registered before
  // page.goto() (needed for the restart-reattach journey: list_downloads()
  // must already report a running row before LocalModelSection's mount
  // effect ever runs) and script live behaviour via page.evaluate() after
  // the app has started a download (emitting DownloadEvents, arming a
  // fail-next-cancel flag). Both work regardless of registration order:
  // setup.ts's fixture always registers THIS script (tauriMockInitScript)
  // first, so window.__pidroidLocalModelMock already exists before any
  // test-added init script or page.evaluate() call runs, on every
  // navigation.
  //
  // Channel handling: startDownload/watchDownload's \`onEvent\` argument
  // arrives here as the REAL @tauri-apps/api/core Channel instance, not a
  // serialized wire value — this mock's invoke() is installed directly as
  // window.__TAURI_INTERNALS__.invoke and called in-process (no real IPC
  // boundary crossed), so \`args.onEvent\` is the exact object the guest-js
  // module constructed (see start_download's \`new Channel()\` in
  // src-tauri/plugins/tauri-plugin-file-downloader/guest-js/index.ts).
  // Calling \`args.onEvent.onmessage(event)\` therefore drives the exact
  // callback the caller passed to startDownload/watchDownload, without
  // needing to replay Channel's raw \`{index, message}\` transformCallback
  // envelope.
  let nextMockDownloadId = 1;
  const mockDownloadChannels = new Map(); // downloadId -> Channel (has .onmessage)
  let mockListDownloadsRows = []; // DownloadEntry[] returned by list_downloads()
  let mockDownloadsRoot = "/mock/downloads-root";
  const mockSha256ByPath = new Map(); // absolutePath -> hex string
  const mockCancelShouldFail = new Set(); // downloadIds whose NEXT cancel_download() rejects once, then clears
  const mockPauseShouldFail = new Set(); // downloadIds whose NEXT pause_download() rejects once, then clears
  const mockUnpauseShouldFail = new Set(); // downloadIds whose NEXT unpause_download() rejects once, then clears
  let mockLocalLlmStatus = { loaded: false };
  // Task 8 (per-SoC model selection): plugin:local-llm|get_device_soc's
  // canned response. Defaults to the desktop stub's all-null shape (see
  // LocalLlm::get_device_soc in tauri-plugin-local-llm/src/desktop.rs) so
  // every spec that never calls setDeviceSoc keeps resolving "portable",
  // exactly like the real desktop/no-match case.
  let mockDeviceSoc = { socManufacturer: null, socModel: null, hardware: null, board: null };

  // ── plugin:local-llm generate/load_model (Task 11 — cross-tab local-model
  // chat journey, tests/e2e/local-model-journey.spec.ts) ──────────────────
  // load_model always succeeds with a canned backend result (streamSimple's
  // ensureModelLoaded doesn't check the download actually completed — see
  // local-model-provider.ts — so this stays simple and unconditional).
  //
  // generate() is scripted like startDownload/watchDownload above: the real
  // Channel instance arrives as args.onEvent, and the invoke() promise
  // resolves IMMEDIATELY — matching the real Kotlin host, whose generate
  // command calls invoke.resolve() as soon as the decode coroutine has been
  // *launched* ("Resolves immediately: generate's result is the event
  // stream, not a return value" — LocalLlmPlugin.kt's KDoc). An earlier
  // version of this mock left the promise PENDING until a terminal
  // done/error event arrived, with a comment claiming that mirrored the
  // Kotlin host; that was factually wrong and it encoded an inverted
  // contract that hid the C1 mid-decode-abort bug (see the whole-branch
  // review and tests/local-model-provider.test.ts's mid-decode-abort tests).
  // Resolving immediately costs the specs nothing: each LlmEvent is still
  // driven one at a time by emitGenerateEvent(), so intermediate DOM state
  // (a partial streamed message) stays deterministically observable between
  // calls rather than racing a synchronous burst. mockGenerateCalls records each call's
  // request payload (onEvent stripped, since a Channel instance isn't
  // structured-clone/JSON-safe across page.evaluate) in invocation order, so
  // a test can assert the SECOND generate() call's messages include the
  // toolResult produced by a tool the first call's tool_call event triggered.
  let nextGenerateCallIndex = 0;
  const mockGenerateCalls = []; // recorded { requestId, messages, systemPrompt?, tools?, ... } — no onEvent
  const mockGenerateChannels = new Map(); // callIndex -> Channel (has .onmessage) OR "__CHANNEL__:<id>" string marker
  const mockGenerateChannelNextIndex = new Map(); // callIndex -> next Channel message ordering index (string-marker path only)
  let mockLoadModelResult = { activeBackend: "gpu", supportsSpeculativeDecoding: false };
  let mockLoadModelError = null;

  window.__pidroidLocalModelMock = {
    // Seeds list_downloads()'s return value — used by the restart-reattach
    // journey to simulate an in-flight download surviving an app restart.
    seedListDownloads(rows) {
      mockListDownloadsRows = rows;
    },
    setDownloadsRoot(path) {
      mockDownloadsRoot = path;
    },
    // Registers the expected sha256 hex for a given absolute path. A path
    // with no registered value falls back to a hash that can never match a
    // real catalog sha256 (see the sha256 case below) — the corrupt-download
    // journey relies on that default rather than having to opt into an
    // explicitly wrong hash.
    setSha256(absolutePath, hex) {
      mockSha256ByPath.set(absolutePath, hex);
    },
    // Fires a DownloadEvent on the channel registered for downloadId by the
    // most recent start_download/watch_download call.
    emitDownloadEvent(downloadId, event) {
      const channel = mockDownloadChannels.get(downloadId);
      if (!channel) throw new Error("[tauri-mock] no channel registered for downloadId " + downloadId);
      channel.onmessage({ downloadId, ...event });
    },
    // Makes the NEXT cancel_download(downloadId) call reject once (then
    // reverts to normal success) — drives the failed-cancel journey.
    failNextCancel(downloadId) {
      mockCancelShouldFail.add(downloadId);
    },
    // Makes the NEXT pause_download(downloadId) / unpause_download(downloadId)
    // call reject once (then reverts to normal success) — drives the
    // failed-pause / failed-resume notice journeys.
    failNextPause(downloadId) {
      mockPauseShouldFail.add(downloadId);
    },
    failNextUnpause(downloadId) {
      mockUnpauseShouldFail.add(downloadId);
    },
    setLocalLlmStatus(status) {
      mockLocalLlmStatus = status;
    },
    // Task 8: overrides plugin:local-llm|get_device_soc's canned response —
    // e.g. a Pixel Tensor SoC, to drive the per-SoC variant-selection UI.
    setDeviceSoc(soc) {
      mockDeviceSoc = soc;
    },
    // Returns the most recently assigned start_download() downloadId, so
    // tests never have to hardcode/guess it.
    getLastDownloadId() {
      return nextMockDownloadId - 1;
    },
    // Overrides load_model()'s canned resolution (default: gpu backend, no
    // speculative decoding) — not asserted on by the journey today but kept
    // scriptable for parity with the other plugin mocks.
    setLoadModelResult(result) {
      mockLoadModelResult = result;
    },
    // Makes the NEXT load_model() call reject with \`message\` (then reverts
    // to the normal mockLoadModelResult success) — drives the "Load now"
    // failure path (e.g. a forced-"on" MTP-unsupported rejection).
    failNextLoadModel(message) {
      mockLoadModelError = message;
    },
    // Returns every plugin:local-llm|generate() call's request payload so far,
    // in invocation order (index 0 = first call). Each entry is the exact
    // LocalLlmRequest the provider sent (requestId/messages/systemPrompt/
    // tools/maxTokens/temperature), with \`onEvent\` stripped.
    getGenerateCalls() {
      return mockGenerateCalls.map((c) => ({ ...c }));
    },
    getGenerateCallCount() {
      return mockGenerateCalls.length;
    },
    // Fires an LlmEvent on the Channel registered for the callIndex-th
    // generate() invocation (0-based, in invocation order). A "done"/"error"
    // event also resolves that call's invoke() promise, matching the real
    // Kotlin host settling generate() only once the stream is exhausted.
    //
    // Unlike start_download/watch_download (invoked directly from the MAIN
    // THREAD by LocalModelSection.tsx, so args.onEvent there is the real
    // Channel instance — see the doc comment above), generate() is invoked
    // from INSIDE THE WORKER by local-model-provider.ts's streamSimple.
    // worker-tauri-proxy.ts serializes that Channel via its toJSON() into a
    // "__CHANNEL__:<workerId>" string marker before it ever reaches this
    // page's invoke(); worker-tauri-host.ts's rewriteChannelMarkers then
    // re-registers a NEW callback on the main thread (this mock's own
    // transformCallback below) and rewrites the marker to
    // "__CHANNEL__:<mainId>" — so by the time it lands in the
    // plugin:local-llm|generate case, args.onEvent is that STRING marker, not
    // a Channel object. Delivering an event therefore means calling this
    // mock's own runCallback(mainId, event) (which posts the event back to
    // the worker, where the worker-side Channel's real .onmessage dispatches
    // it) — not channel.onmessage(event) directly.
    emitGenerateEvent(callIndex, event) {
      const channel = mockGenerateChannels.get(callIndex);
      if (channel === undefined) throw new Error("[tauri-mock] no generate channel registered for call index " + callIndex);
      if (typeof channel === "string") {
        // [0-9]+, not \d+: this regex is embedded inside the OUTER template
        // literal (tauriMockInitScript) — a bare \d here is consumed by the
        // outer template's own escape processing before this script is ever
        // parsed as JS, silently degrading to a literal "d" (the same class
        // of bug the \` backtick-escaping elsewhere in this file guards
        // against) — [0-9] sidesteps needing a backslash escape at all.
        const match = /^__CHANNEL__:([0-9]+)$/.exec(channel);
        if (!match) throw new Error("[tauri-mock] unrecognized onEvent channel marker: " + channel);
        // Real @tauri-apps/api Channel instances expect an ORDERED wrapper —
        // { index, message } (see node_modules/@tauri-apps/api/core.js's
        // Channel constructor) — not the raw event. index just needs to
        // match Channel's internal expectation of "next index == 0, 1, 2...";
        // since each mock generate() call gets its own fresh channel/index
        // sequence and emitGenerateEvent is always called in order for a
        // given callIndex, a per-call counter starting at 0 satisfies it.
        const nextIndex = mockGenerateChannelNextIndex.get(callIndex) ?? 0;
        mockGenerateChannelNextIndex.set(callIndex, nextIndex + 1);
        runCallback(Number(match[1]), { index: nextIndex, message: event });
      } else {
        channel.onmessage(event);
      }
      if (event.type === "done" || event.type === "error") {
        // The invoke() promise for this call resolved long ago (immediately,
        // like the Kotlin host); the terminal event only ends the STREAM, so
        // all there is to do here is drop the channel registration.
        mockGenerateChannels.delete(callIndex);
      }
    },
  };

  // ── net_fetch / platform-approval state ─────────────────────────────
  // Mirrors Rust's ApprovalStore for the "network_fetch" scope: a set of
  // origins the user has already granted, and pending token → origin for
  // approvals not yet resolved. Scoped to this IIFE's closure, so it resets
  // naturally on every navigation (this script re-runs on every page.goto,
  // including the fixture's clean about:blank hop between tests).
  const grantedFetchOrigins = new Set();
  const pendingFetchApprovals = new Map(); // token -> origin
  let nextApprovalTokenId = 1;

  // ── General-purpose approval store (mirrors src-tauri/src/approval_policy.rs's
  // ApprovalStore) ──────────────────────────────────────────────────────
  // Backs \`approval_enforce\` (Task 12: the layer-2 LayerDispatcher's
  // write-approval gate for scopes like "write_extensions"/"write_settings").
  // Kept separate from the network_fetch-specific maps above so the existing
  // net_fetch approval flows (which mint/resolve their own tokens directly,
  // never going through approval_enforce) are untouched; approval_grant below
  // checks both stores.
  const pendingApprovals = new Map(); // token -> { action, target }
  const grantedSessionApprovals = []; // { action, target }[] — never consumed
  const grantedOnceApprovals = []; // { action, target }[] — consumed on first match
  let nextGeneralApprovalTokenId = 1;

  // ── Extension pin store (mirrors src-tauri/src/extension_pins.rs's
  // ExtensionPinStore) ─────────────────────────────────────────────────────
  // name -> { hash, capabilities }. Rust's ledger is a file on disk
  // (app_data_dir/.extension-pins.json) that survives a real app restart, so
  // — like strongholdStore above, and for the same reason — this is
  // sessionStorage-backed rather than a bare in-memory Map: the tamper and
  // unpinned E2E cases seed a pin (or deliberately don't) BEFORE a
  // page.goto("about:blank") + page.goto("/") reboot (the E2E stand-in for a
  // worker restart), and the pin must still be there afterwards for
  // OPFSResourceLoader's post-reboot loadExtensionsAsync() call to check
  // against. A bare closure Map would silently reset on that navigation and
  // every bundle would read back as "unpinned" regardless of what the test
  // seeded. sessionStorage scoping still keeps cross-test isolation, exactly
  // like strongholdStore's.
  const EXTENSION_PINS_SESSION_KEY = "__pidroidMockExtensionPins";
  function loadExtensionPinsStore() {
    try {
      const raw = sessionStorage.getItem(EXTENSION_PINS_SESSION_KEY);
      if (raw) return new Map(JSON.parse(raw));
    } catch (e) {
      console.warn("[tauri-mock] loadExtensionPinsStore: sessionStorage read failed, falling back to empty store", e);
    }
    return new Map();
  }
  function persistExtensionPinsStore() {
    try {
      sessionStorage.setItem(EXTENSION_PINS_SESSION_KEY, JSON.stringify(Array.from(extensionPins.entries())));
    } catch (e) {
      console.warn("[tauri-mock] persistExtensionPinsStore: sessionStorage write failed, pin will not survive reboot", e);
    }
  }
  const extensionPins = loadExtensionPinsStore();

  // Mirrors approval_policy.rs's free function \`matches\`: exact target match,
  // "*" wildcard, or a granted target that is a strict path-prefix ancestor of
  // the requested one (grant for ".../extensions" covers ".../extensions/x.js").
  function approvalMatches(grant, requested) {
    if (grant.action !== requested.action) return false;
    if (grant.target === "*") return true;
    return requested.target === grant.target || requested.target.startsWith(grant.target + "/");
  }

  // Mirrors approval_policy.rs's ApprovalStore::check. Throws the exact
  // "NeedsApproval:<token>:<action>:<target>" wire format on a miss (consumed
  // by src/lib/needs-approval.ts's parseNeedsApproval), same as approval_enforce.
  function approvalEnforce(action, target) {
    const scope = { action, target };
    if (grantedSessionApprovals.some((g) => approvalMatches(g, scope))) return;
    const onceIdx = grantedOnceApprovals.findIndex((g) => approvalMatches(g, scope));
    if (onceIdx !== -1) {
      grantedOnceApprovals.splice(onceIdx, 1);
      return;
    }
    const token = "e2e-approval-token-" + nextGeneralApprovalTokenId++;
    pendingApprovals.set(token, scope);
    throw new Error(\`NeedsApproval:\${token}:\${action}:\${target}\`);
  }

  // Pull-based streaming fetch state (net_fetch_open/read/abort). Mirrors the
  // Rust StreamRegistry: an open stream holds the canned body bytes and a
  // read offset; net_fetch_read hands back at most MOCK_STREAM_MAX_CHUNK_BYTES
  // per call (not the whole remaining body) so a canned body longer than that
  // genuinely round-trips over MULTIPLE net_fetch_read calls, same as the real
  // Rust path coalescing chunks up to STREAM_READ_COALESCE_BYTES — this is
  // what lets the streaming journey below assert "served across multiple
  // net_fetch_read calls", not a single one-shot slice.
  const fetchStreams = new Map(); // streamId -> { bytes: Uint8Array, offset: number }
  let nextFetchStreamId = 1;
  const MOCK_STREAM_MAX_CHUNK_BYTES = 16;

  // The canned response body for a given request URL, served by the streaming
  // net_fetch_open path (which both the guest fetch() and the web_fetch tool's
  // fetchBuffered drain go through).
  // reqHeaders/reqBody (present only from net_fetch_open, which decodes the
  // whole envelope) drive the "/echo" path used by the Blob/FormData
  // round-trip journey: it mirrors back whatever was actually sent (bytes +
  // Content-Type), so the test can assert on the real serialized multipart
  // wire shape rather than a hand-asserted canned value.
  function cannedFetchBody(url, reqHeaders, reqBody) {
    let pathname = String(url);
    try {
      pathname = new URL(String(url)).pathname;
    } catch {
      // Keep the raw string if URL parsing fails — same fallback as
      // fetchOriginOf below.
    }
    if (pathname === "/echo") {
      const ct = (reqHeaders || []).find(([k]) => String(k).toLowerCase() === "content-type");
      return {
        headers: ct ? [["content-type", ct[1]]] : [],
        bytes: reqBody instanceof Uint8Array ? reqBody : new Uint8Array(0),
      };
    }
    if (pathname === "/stream-test") {
      // 80 deterministic bytes — long enough that MOCK_STREAM_MAX_CHUNK_BYTES
      // (16) forces 5 net_fetch_read round-trips to drain, and short enough to
      // assert on directly (not just a length/checksum).
      return { headers: [["content-type", "text/plain"]], bytes: te("0123456789".repeat(8)) };
    }
    if (String(url).endsWith("/binary.bin")) {
      return { headers: [["content-type", "application/octet-stream"]], bytes: new Uint8Array([0, 255, 128, 1, 254, 0, 7]) };
    }
    return { headers: [["content-type", "text/plain"]], bytes: te("mock fetch body from " + fetchOriginOf(url)) };
  }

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
  //
  // Only seed if sessionStorage didn't already carry a store forward from an
  // earlier reload in this same test (see loadStrongholdStore above) —
  // otherwise a mid-test page.reload() would stomp a key the test just saved.
  const SEED_KEY = "pidroid-vault||credentials/auth-storage/json-blob";
  if (!strongholdStore.has(SEED_KEY)) {
    const encoder = new TextEncoder();
    const seedJson = JSON.stringify({
      anthropic: { type: "api_key", key: "sk-test-e2e-anthropic-key" },
    });
    strongholdStore.set(SEED_KEY, Array.from(encoder.encode(seedJson)));
    persistStrongholdStore();
  }

  // Synthetic models.json text — pi-coding-agent only checks .pi entries.
  const MOCK_MODELS_JSON = JSON.stringify({
    name: "@earendil-works/pi-coding-agent",
    version: "0.74.0",
  });

  // Bundled read-only mount README served by the fs_read_bytes case.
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
        persistStrongholdStore();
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
        persistStrongholdStore();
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
      case "fs_read_bytes": {
        // Bundled read-only mount: serve a stub README for /assets/pi-coding-agent/* paths.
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
        // Mirrors the Rust boundary: the bundled-docs mount is layer2_write:false,
        // so fs_write_bytes is rejected by per-mount policy (ensure_layer2_write)
        // before it ever reaches the read-only driver. See fs_bridge.rs.
        if (wPath.startsWith("/assets/pi-coding-agent/")) {
          throw new Error("path under mount '/assets/pi-coding-agent' is not writable (layer2_write denied by policy)");
        }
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
        // Kept for any other caller; export_session_jsonl uses export_write.
        fsFiles.set(args.path, te(args.contentBase64 ?? ""));
        return null;
      case "export_write":
        // Writes the export into the app CACHE dir and returns its absolute
        // path (the real command also prunes older exports). Mirror the shape:
        // a bare filename in, an absolute path out.
        // Plain concatenation, not a template literal: this whole mock is itself
        // a template string, so a backtick or an interpolation marker here —
        // even inside a comment — would break out of it.
        fsFiles.set("exports/" + args.name, te(args.contentBase64 ?? ""));
        return "/mock-cache/exports/" + args.name;
      case "net_fetch_open": {
        // Streaming fetch entry point: per-origin approval gate
        // (throws the exact NeedsApproval wire format before the FIRST read —
        // preserving the "approval once per origin, before the first byte"
        // contract the guest's fetchOpen depends on), then registers a stream
        // whose bytes net_fetch_read will drain. Response has no payload.
        const { meta: req, payload: reqBody } = decodeEnvelopeInline(args);
        const origin = fetchOriginOf(req.url);
        if (!grantedFetchOrigins.has(origin)) {
          const token = "e2e-fetch-token-" + nextApprovalTokenId++;
          pendingFetchApprovals.set(token, origin);
          throw new Error(\`NeedsApproval:\${token}:network_fetch:\${origin}\`);
        }
        const canned = cannedFetchBody(req.url, req.headers, reqBody);
        const streamId = nextFetchStreamId++;
        fetchStreams.set(streamId, { bytes: canned.bytes, offset: 0 });
        return encodeEnvelopeInline(
          {
            streamId,
            status: 200,
            statusText: "OK",
            url: String(req.url),
            redirected: false,
            responseType: "basic",
            headers: canned.headers,
          },
          new Uint8Array(0),
        ).buffer;
      }
      case "net_fetch_read": {
        // { streamId, maxBytes } meta, empty body. Hands back at most
        // MOCK_STREAM_MAX_CHUNK_BYTES per call (see its declaration above) —
        // NOT the whole remaining body in one slice — so a canned body longer
        // than that genuinely requires multiple net_fetch_read round-trips,
        // then { done: true } with an empty payload once drained.
        const { meta: rr } = decodeEnvelopeInline(args);
        const st = fetchStreams.get(rr.streamId);
        if (!st) throw new Error("net_fetch_read: unknown stream id " + rr.streamId);
        if (st.offset >= st.bytes.length) {
          fetchStreams.delete(rr.streamId);
          return encodeEnvelopeInline({ done: true }, new Uint8Array(0)).buffer;
        }
        const wanted = Math.min(rr.maxBytes || MOCK_STREAM_MAX_CHUNK_BYTES, MOCK_STREAM_MAX_CHUNK_BYTES);
        const end = Math.min(st.bytes.length, st.offset + wanted);
        const slice = st.bytes.subarray(st.offset, end);
        st.offset = end;
        return encodeEnvelopeInline({ done: false }, slice).buffer;
      }
      case "net_fetch_abort": {
        // Rust returns Result<(), String> (no envelope) — just discard the
        // stream and return null. Idempotent.
        const { meta: ab } = decodeEnvelopeInline(args);
        fetchStreams.delete(ab.streamId);
        return null;
      }
      case "approval_request":
        return null;
      case "approval_enforce": {
        // Layer-2 write-approval gate (LayerDispatcher.ensureApproved). Mirrors
        // Rust's approval_enforce command: returns null (Ok) on a granted scope,
        // throws "NeedsApproval:..." otherwise. Only network_fetch's dedicated
        // net_fetch_open path bypasses this — every other approval-gated action
        // (write_extensions, write_settings, ...) routes through here.
        approvalEnforce(args.action, args.target);
        return null;
      }
      case "approval_grant": {
        // Mirrors Rust's ApprovalStore::grant: resolve the pending token to
        // its origin and record the grant so a retried net_fetch succeeds.
        // "once" is also recorded here (the mock has no separate short-lived
        // scope) — no journey in this suite depends on "once" NOT persisting.
        const origin = pendingFetchApprovals.get(args.token);
        if (origin !== undefined) {
          pendingFetchApprovals.delete(args.token);
          grantedFetchOrigins.add(origin);
          return null;
        }
        // General-purpose approval store (see above) — write_extensions,
        // write_settings, etc. "once" is consumed on first matching check();
        // "session"/"project" persist for the rest of this page's lifetime
        // (Rust's Project == Session in Phase 3a; the mock mirrors that).
        const scope = pendingApprovals.get(args.token);
        if (scope !== undefined) {
          pendingApprovals.delete(args.token);
          if (args.lifetime === "once") grantedOnceApprovals.push(scope);
          else grantedSessionApprovals.push(scope);
        }
        return null;
      }
      case "approval_revoke":
        return null;
      case "pin_extension": {
        // Mirrors ExtensionPinStore::pin: upsert (name -> {hash, capabilities}),
        // last-write-wins, persisted so a later reboot still sees it.
        extensionPins.set(args.name, { hash: args.hash, capabilities: args.capabilities ?? [] });
        persistExtensionPinsStore();
        return null;
      }
      case "check_extension_pin": {
        // Mirrors ExtensionPinStore::check: approved iff a pin exists for this
        // name AND its hash matches exactly — an unpinned name and a
        // hash mismatch (tampered bytes) both refuse the same way.
        const pin = extensionPins.get(args.name);
        const approved = pin !== undefined && pin.hash === args.hash;
        return { approved, capabilities: approved ? pin.capabilities : [] };
      }
      case "list_mounts":
        // Mirrors src-tauri/src/lib.rs's mount registrations (Phase-1 Task 4
        // split of /home/user/.pi into per-category sub-mounts with their own
        // layer-2 policy — see docs referenced in AGENTS.md). Entries are
        // listed longest-prefix-first, matching FrozenMountRegistry::freeze's
        // sort, since matchMount (src/agent/mount/path.ts) does a linear scan
        // and returns the first prefix match.
        return {
          version: 1,
          entries: [
            // /home/user/.pi/agent/sessions — conversation history: DENY (no
            // agent read/write at all; Task 12's deny case).
            { prefix: "/home/user/.pi/agent/sessions", driver_kind: "js", js_driver_id: "opfs-sessions", capabilities: { readable: true, writable: true }, policy: { layer1_read: true, layer1_write: true, layer2_read: false, layer2_write: false, requires_write_approval: false } },
            { prefix: "/home/user/.pi/models.json", driver_kind: "js", js_driver_id: "opfs-models", capabilities: { readable: true, writable: true }, policy: { layer1_read: true, layer1_write: true, layer2_read: true, layer2_write: false, requires_write_approval: false } },
            { prefix: "/home/user/.pi/extensions", driver_kind: "js", js_driver_id: "opfs-ledger", capabilities: { readable: true, writable: true }, policy: { layer1_read: true, layer1_write: true, layer2_read: false, layer2_write: false, requires_write_approval: false } },
            // /home/user/.pi/resources — extensions/skills/resources: allowed
            // read+write, write gated behind approval_enforce (Task 12's allow
            // case).
            { prefix: "/home/user/.pi/resources", driver_kind: "js", js_driver_id: "opfs-resources", capabilities: { readable: true, writable: true }, policy: { layer1_read: true, layer1_write: true, layer2_read: true, layer2_write: true, requires_write_approval: true } },
            { prefix: "/assets/pi-coding-agent", driver_kind: "bundled_resources", capabilities: { readable: true, writable: false }, policy: { layer2_read: true, layer2_write: false, requires_write_approval: false } },
            { prefix: "/home/user/.pi/settings", driver_kind: "js", js_driver_id: "opfs-settings", capabilities: { readable: true, writable: true }, policy: { layer1_read: true, layer1_write: true, layer2_read: true, layer2_write: true, requires_write_approval: true } },
            // Base /home/user/.pi mount: DENY by default — only its explicit
            // sub-mounts above grant layer-2 access. Required by worker.ts's
            // "mount snapshot missing js:opfs base entry" boot check.
            { prefix: "/home/user/.pi", driver_kind: "js", js_driver_id: "opfs", capabilities: { readable: true, writable: true }, policy: { layer1_read: true, layer1_write: true, layer2_read: false, layer2_write: false, requires_write_approval: false } },
            { prefix: "/tmp", driver_kind: "js", js_driver_id: "memfs", capabilities: { readable: true, writable: true }, policy: { layer1_read: true, layer1_write: true, layer2_read: true, layer2_write: true, requires_write_approval: false } },
            { prefix: "/", driver_kind: "sandbox", capabilities: { readable: true, writable: true }, policy: { layer2_read: true, layer2_write: true, requires_write_approval: false } },
          ],
          child_mounts: {
            "/": [["assets", "bundled_resources"], ["home", "js"], ["tmp", "js"]],
            "/assets": [["pi-coding-agent", "bundled_resources"]],
            "/home": [["user", "js"]],
            "/home/user": [[".pi", "js"]],
            "/home/user/.pi": [
              ["agent", "js:opfs-sessions"],
              ["models.json", "js:opfs-models"],
              ["extensions", "js:opfs-ledger"],
              ["resources", "js:opfs-resources"],
              ["settings", "js:opfs-settings"],
            ],
            "/home/user/.pi/agent": [["sessions", "js:opfs-sessions"]],
          },
        };
      case "platform_info":
        return { platform: "test", os: "browser", arch: "x64" };
      case "get_current_deep_link":
        // No cold-start deep link in tests — return null.
        return null;
      // ── Task 10: file-downloader / local-llm plugin commands ────────────────
      // See the window.__pidroidLocalModelMock block above for the scriptable
      // state these read/write.
      case "plugin:file-downloader|start_download": {
        const downloadId = nextMockDownloadId++;
        mockDownloadChannels.set(downloadId, args.onEvent);
        return { downloadId };
      }
      case "plugin:file-downloader|watch_download": {
        mockDownloadChannels.set(args.downloadId, args.onEvent);
        return null;
      }
      case "plugin:file-downloader|force_resume": {
        // Mirrors the real UIDT engine: a TRUE resume that reuses the SAME
        // downloadId (see DownloadEngine.kt's forceResume — it does not
        // touch persisted bytesDownloaded/validator, it just re-schedules a
        // job for the existing request). It also re-registers the caller's
        // new Channel for that id, exactly as DownloaderPlugin.forceResume
        // does with its own channels[downloadId] = args.onEvent assignment.
        //
        // This used to mint a NEW downloadId, describing PR #104's
        // pre-migration DownloadManager-based cancel-and-recreate — factually
        // wrong since the UIDT migration (whole-branch review finding I8).
        mockDownloadChannels.set(args.downloadId, args.onEvent);
        return { downloadId: args.downloadId };
      }
      case "plugin:file-downloader|force_restart": {
        // Same same-id semantics as force_resume above (DownloadEngine.kt's
        // forceRestart re-schedules a job for the EXISTING downloadId), but
        // this is the byte-0 "discard partial progress" escape hatch rather
        // than a Range-based resume. The mock doesn't need to model
        // "discards bytes" itself — LocalModelSection's handleForceRestart
        // already optimistically resets bytesDownloaded to 0 client-side
        // before this call resolves (see its doc comment).
        mockDownloadChannels.set(args.downloadId, args.onEvent);
        return { downloadId: args.downloadId };
      }
      case "plugin:file-downloader|pause_download": {
        // Mirrors DownloadEngine.kt's pauseDownload: cancels the job outright
        // (real engine) but leaves the caller's existing Channel registered —
        // a paused download is still watchable, not removed, unlike cancel.
        // Returns void, matching the Rust command's Result<(), String>.
        if (mockPauseShouldFail.has(args.downloadId)) {
          mockPauseShouldFail.delete(args.downloadId);
          throw new Error("Pause failed (test-injected)");
        }
        return null;
      }
      case "plugin:file-downloader|unpause_download": {
        // Same same-id semantics as force_resume above (DownloadEngine.kt's
        // unpauseDownload re-schedules a job for the EXISTING downloadId,
        // clearing the paused flag) — reuses the caller's downloadId and
        // re-registers its new Channel, exactly as DownloaderPlugin.unpauseDownload
        // does with its own channels[downloadId] = args.onEvent assignment.
        if (mockUnpauseShouldFail.has(args.downloadId)) {
          mockUnpauseShouldFail.delete(args.downloadId);
          throw new Error("Unpause failed (test-injected)");
        }
        mockDownloadChannels.set(args.downloadId, args.onEvent);
        return { downloadId: args.downloadId };
      }
      case "plugin:file-downloader|list_downloads":
        return mockListDownloadsRows;
      case "plugin:file-downloader|cancel_download": {
        if (mockCancelShouldFail.has(args.downloadId)) {
          mockCancelShouldFail.delete(args.downloadId);
          throw new Error("Cancel failed (test-injected)");
        }
        mockDownloadChannels.delete(args.downloadId);
        return null;
      }
      case "plugin:file-downloader|remove_download": {
        mockDownloadChannels.delete(args.downloadId);
        return null;
      }
      case "plugin:file-downloader|sha256": {
        // Mirrors the Rust command's downloads-root containment check
        // (ensure_within_root in tauri-plugin-file-downloader/src/paths.rs):
        // sha256 is for verifying downloaded artifacts, not a general
        // content-hash oracle. Kept faithful here on purpose — a mock more
        // permissive than production is how a caller composing an
        // out-of-root path would pass E2E and fail on device.
        const p = String(args.absolutePath);
        // No regex: this code lives inside the OUTER template literal, whose
        // escape processing would eat a backslash before the regex is ever
        // parsed as JS (the same trap the [0-9]-not-backslash-d comment in
        // emitGenerateEvent above documents).
        let rootPrefix = mockDownloadsRoot;
        while (rootPrefix.endsWith("/")) rootPrefix = rootPrefix.slice(0, -1);
        if (p !== rootPrefix && !p.startsWith(rootPrefix + "/")) {
          throw new Error("path " + p + " is outside the downloads root " + rootPrefix);
        }
        const hex = mockSha256ByPath.get(args.absolutePath);
        // No registered value: fall back to a hash that can never match a
        // real catalog sha256 — see setSha256's doc comment above.
        return { hex: hex !== undefined ? hex : "0".repeat(64) };
      }
      case "plugin:file-downloader|promote_staged_file": {
        // Mirrors the Rust command (src/lib.rs's promote_staged_file): same
        // containment check as sha256 above, the destination is DERIVED by
        // stripping the staging suffix rather than supplied, and the move is
        // atomic. Kept faithful for the same reason the sha256 case is — a
        // mock more permissive than production is how a caller passing a
        // non-staging path passes E2E and fails on device.
        const p = String(args.absolutePath);
        let rootPrefix = mockDownloadsRoot;
        while (rootPrefix.endsWith("/")) rootPrefix = rootPrefix.slice(0, -1);
        if (p !== rootPrefix && !p.startsWith(rootPrefix + "/")) {
          throw new Error("path " + p + " is outside the downloads root " + rootPrefix);
        }
        // Keep in sync with STAGED_UPDATE_SUFFIX in src/local-llm/catalog.ts
        // and src-tauri/plugins/tauri-plugin-file-downloader/src/paths.rs.
        const suffix = ".pidroid-update-staged";
        if (!p.endsWith(suffix)) {
          throw new Error("invalid staged path " + p + ": must end with " + suffix);
        }
        const finalPath = p.slice(0, -suffix.length);
        if (finalPath === "" || finalPath.endsWith("/")) {
          throw new Error("invalid staged path " + p + ": nothing left after removing " + suffix);
        }
        // The bytes really do move: carry the staged file's registered hash
        // over to the final path (and drop it from the staging path), so a
        // later re-verify of the artifact sees the NEW content, exactly as a
        // real rename would leave it.
        const stagedHex = mockSha256ByPath.get(p);
        if (stagedHex !== undefined) {
          mockSha256ByPath.set(finalPath, stagedHex);
          mockSha256ByPath.delete(p);
        }
        return { path: finalPath };
      }
      case "plugin:file-downloader|get_downloads_root":
        return { path: mockDownloadsRoot };
      case "plugin:local-llm|status":
        return mockLocalLlmStatus;
      case "plugin:local-llm|get_device_soc":
        return mockDeviceSoc;
      case "plugin:local-llm|load_model": {
        if (mockLoadModelError) {
          const message = mockLoadModelError;
          mockLoadModelError = null;
          throw new Error(message);
        }
        return mockLoadModelResult;
      }
      case "plugin:local-llm|generate": {
        // args is { ...LocalLlmRequest, onEvent: Channel }. Strip onEvent
        // before recording — a real Channel instance isn't JSON-safe across
        // page.evaluate(), and getGenerateCalls() must return plain data.
        const { onEvent, ...request } = args;
        const callIndex = nextGenerateCallIndex++;
        mockGenerateCalls.push(request);
        mockGenerateChannels.set(callIndex, onEvent);
        // Resolves IMMEDIATELY, exactly like the Kotlin host — see the
        // scripting doc comment above window.__pidroidLocalModelMock's
        // declaration. The decode is now "running"; the test drives its
        // events (and terminates the stream) via
        // emitGenerateEvent(callIndex, ...).
        return null;
      }
      case "plugin:local-llm|cancel_generation":
      case "plugin:local-llm|unload_model":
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
      case "share_file":
        // Stub the native Android share sheet — record the call and return
        // success. The real share_file command fires Intent.ACTION_SEND with a
        // FileProvider content:// URI on Android; in E2E tests we just want to
        // verify the caller reaches this point without error.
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
