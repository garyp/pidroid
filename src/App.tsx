import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChatView } from "./ui/ChatView";
import { CredentialFailureBanner } from "./ui/CredentialFailureBanner";
import { DiagnosticsView } from "./ui/DiagnosticsView";
import { ExtensionUIHost } from "./ui/ExtensionUIHost";
import { SessionsView } from "./ui/SessionsView";
import { SettingsView } from "./ui/SettingsView";
import { ThemeProvider } from "./ui/ThemeProvider";
import { PiRpcClient } from "./pi-rpc/client";
import type { EditorApi } from "./ui/Editor";
import type { Widget } from "./ui/WidgetSlot";
import { attachWorkerTauriHost } from "./lib/worker-tauri-host";
import { getConstrainedDecodingMode, getSpeculativeDecodingMode } from "./lib/local-llm-settings";
import {
  getCurrentDeepLinks,
  notifyDeepLinkReady,
  parseDeepLinkUri,
  redactDeepLinkForLog,
  subscribeDeepLink,
} from "./lib/deep-link";
import { cancelManualCodeCapture, resolveManualCodeCapture } from "./lib/oauth-interaction-bridge";
import { registerMessageRenderer } from "./ui/message-renderer-registry";
import { setRpcClientForRenderers } from "./ui/renderers/rpc-client-holder";
import { attachSurfaceStore, surfaceStore } from "./ui/a2ui/surface-store";
import { ErrorBoundary } from "./ui/ErrorBoundary";
import { attachSlotSurfaceStore, slotSurfaceStore } from "./ui/a2ui/slot-surface-store";
import { OverlayPanel } from "./ui/renderers/SlotPanel";
import { handleOAuthCallback } from "./oauth";
import {
  createServicePort,
  getAgentServiceStatus,
  openOverlaySettings,
  startAgentService,
  updateAgentNotification,
  type AgentServiceStatus,
  type ServiceRpcPort,
} from "./lib/service-transport";

type Tab = "chat" | "sessions" | "settings" | "diagnostics";

/**
 * Poll `get_agent_service_status` until `agent_ready` is true or timeout.
 * Returns the final status.
 */
async function waitForAgentReady(timeoutMs = 15_000, pollMs = 300): Promise<AgentServiceStatus> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const status = await getAgentServiceStatus();
    if (status.agent_ready) return status;
    // Permission not granted — return immediately so the caller can show the dialog
    // rather than waiting for the full timeout.
    if (status.overlay_permission_denied) return status;
    await new Promise((r) => setTimeout(r, pollMs));
  }
  throw new Error(
    "[pidroid] Timed out waiting for AgentService worker to become ready " +
    `(${timeoutMs}ms). Check logcat for '[pidroid] agent worker started'.`,
  );
}

export function App() {
  const [client, setClient] = useState<PiRpcClient | null>(null);
  // clientRef mirrors client state so closures registered once (e.g. the
  // deep-link handler) can always read the current client without being
  // re-registered every time the client changes (which would re-subscribe
  // the Tauri deep-link plugin listener unnecessarily).
  const clientRef = useRef<PiRpcClient | null>(null);
  const [tab, setTab] = useState<Tab>("chat");

  // Clear slot surfaces when the user navigates away from the chat tab so
  // stale slot panels don't re-appear when they come back (SC7).
  useEffect(() => {
    if (tab !== "chat") slotSurfaceStore.reset();
  }, [tab]);

  // Keep a ref to the service port so we can dispose it on cleanup.
  const servicePortRef = useRef<ServiceRpcPort | null>(null);

  const [overlayPermissionDenied, setOverlayPermissionDenied] = useState(false);

  // ── Extension UI state (Phase 9 Task 6) ────────────────────────────────────
  // Lifted here because ExtensionUIHost (which mutates) and ChatView (which
  // reads) are both rendered at this level.
  const [extensionTitle, setExtensionTitle] = useState<string | null>(null);
  const [extensionWorkingMessage, setExtensionWorkingMessage] = useState<string | null>(null);
  // Single Map for footer entries — both setStatus (per-key) and setFooter
  // (replace-all) mutate this. Consolidated from the plan's two-slot model.
  const [extensionFooterEntries, setExtensionFooterEntries] = useState<Map<string, string>>(new Map());

  const onSetStatus = useCallback((key: string, text: string | null) => {
    setExtensionFooterEntries((prev) => {
      const next = new Map(prev);
      if (text === null) next.delete(key);
      else next.set(key, text);
      return next;
    });
  }, []);

  const onSetFooter = useCallback((entries: Array<{ key: string; text: string }>) => {
    setExtensionFooterEntries(new Map(entries.map((e) => [e.key, e.text])));
  }, []);

  // ── Extension UI state (Phase 9 Task 7) ────────────────────────────────────
  // Widget entries keyed by widget key; value: { lines, placement }.
  // Lifted to App so ExtensionUIHost (which mutates) and ChatView (which reads)
  // are both rendered at this level — mirroring Task 6's architecture.
  const [widgetEntries, setWidgetEntries] = useState<Map<string, { lines: string[]; placement: "above" | "below" }>>(new Map());

  const onSetWidget = useCallback((key: string, lines: string[] | null, placement: "above" | "below") => {
    setWidgetEntries((prev) => {
      const next = new Map(prev);
      if (lines === null) next.delete(key);
      else next.set(key, { lines, placement });
      return next;
    });
  }, []);

  // EditorApi ref — captured once when the Editor mounts via onEditorReady.
  // Lifted to App so ExtensionUIHost can call editorApiRef.current?.setText()
  // without needing a ChatView intermediary.
  const editorApiRef = useRef<EditorApi | null>(null);

  const onSetEditorText = useCallback((text: string) => {
    editorApiRef.current?.setText(text);
  }, []);

  const handleGrantOverlayPermission = useCallback(async () => {
    try {
      await openOverlaySettings();
    } catch (err) {
      console.error("[pidroid] open_overlay_settings failed:", err);
    }
  }, []);

  // Derive above/below widget arrays from the Map for ChatView to consume.
  const widgetsAbove: Widget[] = Array.from(widgetEntries.entries())
    .filter(([, v]) => v.placement === "above")
    .map(([key, v]) => ({ key, lines: v.lines }));
  const widgetsBelow: Widget[] = Array.from(widgetEntries.entries())
    .filter(([, v]) => v.placement === "below")
    .map(([key, v]) => ({ key, lines: v.lines }));

  useEffect(() => {
    let cancelled = false;
    let worker: Worker | null = null;

    (async () => {
      // llm_set_active_provider must run on the main thread (workers don't have Tauri IPC).
      invoke("llm_set_active_provider", { provider: "anthropic" }).catch((err) => {
        console.warn("[pidroid] llm_set_active_provider failed:", err);
      });
      if (cancelled) return;

      if (import.meta.env.PIDROID_TEST_SEAM === "1") {
        // main.tsx loads the test seam fire-and-forget (void import) so it
        // can't block first render. Under cold-start I/O pressure that chunk
        // can lose the race against this effect, in which case the
        // `window.__pidroidTest` guards below silently skip wiring the
        // worker-routed helpers and every seam method stays a rejecting stub
        // (observed as "<helper> still stubbed after 15s" in the Android
        // specs, nightly run #63). Importing the module again is a no-op once
        // it is loaded; awaiting it makes window.__pidroidTest deterministic
        // before either wiring path runs. Dead-code-eliminated in production
        // builds, same as the main.tsx import.
        await import("./test-seam");
        if (cancelled) return;
      }

      // ── Phase 6 Task 5d: Service-mode boot path ──────────────────────────
      //
      // On Android, AgentService hosts the worker in a separate hidden WebView.
      // We query service status; if it's already running and ready we attach via
      // Tauri-IPC transport. If it's running but not yet ready (booting), we poll
      // until it signals readiness. If it's not running (should not happen because
      // MainActivity.onCreate calls startAgentService()), we fall back to the
      // in-process worker path.
      //
      // On desktop (non-Android), get_agent_service_status returns running=false
      // and we skip to the in-process Worker path.

      let status: AgentServiceStatus;
      try {
        status = await getAgentServiceStatus();
      } catch (err) {
        // In desktop dev mode or test environments the command may not exist yet.
        console.debug("[pidroid] get_agent_service_status unavailable:", err);
        status = { running: false, agent_ready: false, overlay_permission_denied: false };
      }

      if (cancelled) return;

      const serviceIsUp = status.running || (!status.running && await tryStartService());
      if (serviceIsUp) {
        // Service is running (or we just started it). Wait for the worker to boot.
        console.log("[pidroid] service mode: agent_ready=", status.agent_ready, "— attaching via Tauri IPC");

        let readyStatus: AgentServiceStatus | undefined;
        try {
          if (status.agent_ready) {
            readyStatus = status;
          } else {
            // Service just started or is still booting — poll for readiness.
            console.log("[pidroid] waiting for agent worker to become ready…");
            readyStatus = await waitForAgentReady();
            if (readyStatus.overlay_permission_denied) {
              // Permission not granted — fall through to in-process worker and show dialog.
              console.warn("[pidroid] AgentService WebView not created: SYSTEM_ALERT_WINDOW not granted");
              setOverlayPermissionDenied(true);
              readyStatus = undefined;
            }
          }
        } catch (startErr) {
          // Service started but worker failed to boot. This is a hard error —
          // fail fast so the bug is visible rather than silently using in-process worker.
          console.error("[pidroid] AgentService worker boot failed:", startErr);
          // Fall through to in-process worker (show error in console; don't mask it).
          // TODO(5d): surface this error in UI (toast or diagnostics).
        }

        if (cancelled) return;

        if (readyStatus?.agent_ready) {
          // Create the Tauri-IPC transport and attach the client.
          const servicePort = await createServicePort();
          if (cancelled) {
            servicePort.dispose();
            return;
          }
          servicePortRef.current = servicePort;
          const rpcClient = new PiRpcClient(servicePort as unknown as never);

          // Re-apply PiDroid-owned worker state that has no SettingsManager
          // counterpart and therefore does NOT survive a worker restart. The
          // worker's own default is "auto", so without this the user's choice
          // would silently revert whenever the worker is recreated (foreground
          // service handoff, /clear, a crash) until they happened to reopen
          // Settings. See src/lib/local-llm-settings.ts.
          void rpcClient
            .setLocalLlmConstrainedDecoding(getConstrainedDecodingMode())
            .catch((err: unknown) => {
              console.warn("[pidroid] initial set_local_llm_constrained_decoding failed:", err);
            });
          void rpcClient
            .setLocalLlmSpeculativeDecoding(getSpeculativeDecodingMode())
            .catch((err: unknown) => {
              console.warn("[pidroid] initial set_local_llm_speculative_decoding failed:", err);
            });

          // Record workerReady timing — service is already ready so mark now.
          window.__pidroidPerfTimings.workerReady = performance.now();

          // Expose test seam helpers.
          if (import.meta.env.PIDROID_TEST_SEAM === "1" && window.__pidroidTest) {
            window.__pidroidTest.fireCredentialPersistFailed = (message: string) => {
              rpcClient._dispatchEventForTesting({ type: "credential_persist_failed", message });
            };
            window.__pidroidTest.fireExtensionError = (source: string, message: string) => {
              rpcClient._dispatchEventForTesting({ type: "extension_error", source, message });
            };
            window.__pidroidTest.getCommands = () => rpcClient.sendGetCommands();
            // LLM provider API key helpers — routed through Pi RPC → CredentialStore.
            window.__pidroidTest.setProviderApiKey = (provider, key) =>
              rpcClient.sendSetProviderApiKey(provider, key);
            window.__pidroidTest.getProviderApiKey = (provider) =>
              rpcClient.sendGetProviderApiKey(provider);
            // Route OPFS writes/clears through the worker so they land in the
            // worker's OPFS origin (service WebView) rather than the main
            // WebView's origin — the two are different on Android.
            window.__pidroidTest.writeOPFS = (parts, content) =>
              rpcClient._sendWorkerTestMessage({ op: "writeResource", parts, content });
            window.__pidroidTest.flushOPFS = () =>
              rpcClient._sendWorkerTestMessage({ op: "flushBuffer" });
            window.__pidroidTest.clearOPFS = () =>
              rpcClient._sendWorkerTestMessage({ op: "clearResources" });
            // Register a synthetic model provider directly on the worker's
            // ModelRuntime (Task 12: settings-refresh-models.spec.ts uses this
            // to make a "newly-available" model exist before the UI re-queries
            // list_models — see the doc comment on the op in worker-test-types.ts).
            window.__pidroidTest.registerTestModelProvider = (providerId, modelId, modelName) =>
              rpcClient._sendWorkerTestMessage({ op: "registerTestModelProvider", providerId, modelId, modelName });
            // Signal service mode so tests can verify the transport.
            window.__pidroidTest.serviceMode = true;
            // Extension UI test-seam helpers (Phase 9 Task 2).
            // Captured responses keyed by requestId; reset on each wiring.
            const _extUIResponses = new Map<string, unknown>();
            // Install a single persistent interceptor that records ALL
            // extension_ui_response events. Installing per-request breaks when
            // multiple requests are queued — the restore-on-match pattern
            // discards the outer interceptors for later request IDs.
            {
              const origSend = rpcClient.send.bind(rpcClient);
              (rpcClient as unknown as { send: typeof rpcClient.send }).send = (cmd) => {
                const c = cmd as { type?: string; requestId?: string; result?: unknown };
                if (c.type === "extension_ui_response" && c.requestId !== undefined) {
                  _extUIResponses.set(c.requestId, c.result);
                }
                return origSend(cmd);
              };
            }
            window.__pidroidTest.fireExtensionUIRequest = (
              requestId: string,
              method: string,
              params: unknown,
            ) => {
              rpcClient._dispatchEventForTesting({
                type: "extension_ui_request",
                requestId,
                method: method as import("./pi-rpc/types").ExtensionUIMethod,
                params,
              });
            };
            window.__pidroidTest.getLastExtensionUIResponse = (requestId: string): unknown =>
              _extUIResponses.get(requestId) ?? null;
            // getSettings — fetch current persisted settings via Pi RPC. Phase 10 Task 11.
            window.__pidroidTest.getSettings = () => rpcClient.getCurrentSettings();
            // sendSetModel / sendSetThinkingLevel — save settings via the same Pi RPC
            // commands SettingsView.handleSave uses. Used by settings-persistence.spec.ts
            // to drive the production save path without going through the Settings UI.
            window.__pidroidTest.sendSetModel = (provider, modelId) =>
              rpcClient.send({ type: "set_model", model: { id: modelId, provider } } as Omit<import("./pi-rpc/types").PiRpcCommand, "id">);
            window.__pidroidTest.sendSetThinkingLevel = (level) =>
              rpcClient.setThinkingLevel(level);
            // sendPrompt — entry point for session-resume tests. Routes through
            // the production `prompt` Pi RPC command (same path ChatView uses).
            window.__pidroidTest.sendPrompt = (message) => rpcClient.sendPrompt(message);
            // reloadExtensions — calls the production reload_extensions Pi RPC
            // command directly, the same method ChatView's /reload dispatch
            // calls. See the type declaration in src/types/global.d.ts for why
            // this is needed (Editor is disabled while isStreaming, so the
            // busy-path E2E scenario can't race a real in-flight turn via
            // literal keystrokes).
            window.__pidroidTest.reloadExtensions = () => rpcClient.reloadExtensions();
            // getMessages — retrieve messages from the current session via Pi RPC.
            window.__pidroidTest.getMessages = () => rpcClient.getMessages<unknown[]>();
            // fireCompactionEnd — simulate a compaction_end wire event (Task 9). A real
            // manual compaction needs a conversation exceeding the ~20k-token
            // keepRecentTokens default (pi-coding-agent's DEFAULT_COMPACTION_SETTINGS),
            // which is impractical to build via the mock-LLM path in a Playwright test.
            // This drives the same client dispatch path as the other synthetic-event
            // seams (fireExtensionError, fireCredentialPersistFailed) so the real
            // ChatView event handler + CompactionSummaryCard render for real.
            window.__pidroidTest.fireCompactionEnd = (fields) => {
              rpcClient._dispatchEventForTesting({
                type: "compaction_end",
                reason: fields.reason,
                aborted: false,
                willRetry: fields.willRetry ?? false,
                estimatedTokensAfter: fields.estimatedTokensAfter,
                result: {
                  summary: fields.summary ?? "Older messages compacted.",
                  firstKeptEntryId: "test-entry",
                  tokensBefore: fields.tokensBefore,
                  estimatedTokensAfter: fields.estimatedTokensAfter,
                },
              });
            };
            // fireAgentSettled — simulate the agent_settled wire event (Task 11).
            // Same synthetic-dispatch seam as fireCompactionEnd; a real "fully
            // settled including drained follow-ups" round trip isn't practical
            // to build from a Playwright test the same way manual compaction isn't.
            window.__pidroidTest.fireAgentSettled = () => {
              rpcClient._dispatchEventForTesting({ type: "agent_settled" });
            };
            // fireAgentStart — counterpart to fireAgentSettled; drives the
            // settled signal to false so a test can prove a real transition.
            window.__pidroidTest.fireAgentStart = () => {
              rpcClient._dispatchEventForTesting({ type: "agent_start" });
            };
            window.__pidroidTest.triggerRenderCrash = () => {
              registerMessageRenderer("test-crash-renderer", () => {
                throw new Error("[test-seam] intentional render crash for error boundary test");
              });
              rpcClient._dispatchEventForTesting({
                type: "custom_entry_appended",
                entryId: `crash-test-${Date.now()}`,
                customType: "test-crash-renderer",
                data: null,
              });
            };
            // getSessionId — returns the sessionId from the most recent
            // session_switched event. Tracked via subscription below.
            let _serviceSessionId: string | null = null;
            window.__pidroidTest.getSessionId = () => _serviceSessionId;
            rpcClient.subscribe((ev) => {
              if (ev.type === "session_switched" && window.__pidroidTest) {
                _serviceSessionId = ev.sessionId;
                window.__pidroidTest.getSessionId = () => _serviceSessionId;
              }
            });
          }

          clientRef.current = rpcClient;
          setClient(rpcClient);
          setRpcClientForRenderers(rpcClient);
          attachSurfaceStore(rpcClient);
          attachSlotSurfaceStore(rpcClient);
          console.log("[pidroid] attached to AgentService via Tauri-IPC transport (5d)");
          return;
        }
      }

      // ── In-process Worker path (desktop + fallback) ───────────────────────
      //
      // Non-Android or service failed to start: run the worker in-process in
      // the main WebView (original behaviour preserved).

      if (cancelled) return;
      worker = new Worker(new URL("./agent/worker.ts", import.meta.url), {
        type: "module",
      });
      // Attach the Tauri IPC proxy host BEFORE the PiRpcClient takes over the
      // worker's onmessage. The host uses addEventListener and routes only
      // __tauri-tagged messages, so it coexists with the Pi RPC channel.
      attachWorkerTauriHost(worker);
      const rpcClient = new PiRpcClient(worker as unknown as never);

      // Re-apply PiDroid-owned worker state that has no SettingsManager
      // counterpart and therefore does NOT survive a worker restart. The
      // worker's own default is "auto", so without this the user's choice
      // would silently revert whenever the worker is recreated (foreground
      // service handoff, /clear, a crash) until they happened to reopen
      // Settings. See src/lib/local-llm-settings.ts.
      void rpcClient
        .setLocalLlmConstrainedDecoding(getConstrainedDecodingMode())
        .catch((err: unknown) => {
          console.warn("[pidroid] initial set_local_llm_constrained_decoding failed:", err);
        });
      void rpcClient
        .setLocalLlmSpeculativeDecoding(getSpeculativeDecodingMode())
        .catch((err: unknown) => {
          console.warn("[pidroid] initial set_local_llm_speculative_decoding failed:", err);
        });
      // Record workerReady timing on the first session_switched event, which
      // is the first observable signal that the worker boot sequence completed.
      // Unsubscribed immediately after the first event so it doesn't linger.
      // Also capture the worker_boot_breakdown event so getPerfTimings() exposes
      // the per-phase breakdown to the perf baseline script and test seam.
      const unsubPerfWorkerReady = rpcClient.subscribe((ev) => {
        if (ev.type === "session_switched") {
          window.__pidroidPerfTimings.workerReady = performance.now();
          // Signal the test seam that the worker is fully ready (extensions loaded,
          // commands registered). Checked by __pidroidTest.isWorkerReady(). Phase 10 Task 11.
          if (import.meta.env.PIDROID_TEST_SEAM === "1" && window.__pidroidTest) {
            window.__pidroidTest.isWorkerReady = () => true;
          }
          unsubPerfWorkerReady();
        }
        if (ev.type === "worker_boot_breakdown") {
          window.__pidroidPerfTimings.workerBootBreakdown = {
            mountSnapshotMs: ev.mountSnapshotMs,
            persistMs: ev.persistMs,
            opfsInitMs: ev.opfsInitMs,
            approvalsMs: ev.approvalsMs,
            modelsJsonMs: ev.modelsJsonMs,
            authStorageMs: ev.authStorageMs,
            settingsMs: ev.settingsMs,
            resourceLoaderMs: ev.resourceLoaderMs,
            sessionManagerMs: ev.sessionManagerMs,
            runtimeMs: ev.runtimeMs,
            rpcServerMs: ev.rpcServerMs,
            totalMs: ev.totalMs,
          };
        }
      });
      // Expose client event dispatcher and test helpers for E2E tests.
      if (import.meta.env.PIDROID_TEST_SEAM === "1" && window.__pidroidTest) {
        window.__pidroidTest.fireCredentialPersistFailed = (message: string) => {
          rpcClient._dispatchEventForTesting({ type: "credential_persist_failed", message });
        };
        window.__pidroidTest.fireExtensionError = (source: string, message: string) => {
          rpcClient._dispatchEventForTesting({ type: "extension_error", source, message });
        };
        window.__pidroidTest.getCommands = () => rpcClient.sendGetCommands();
        // LLM provider API key helpers — routed through Pi RPC → CredentialStore.
        window.__pidroidTest.setProviderApiKey = (provider, key) =>
          rpcClient.sendSetProviderApiKey(provider, key);
        window.__pidroidTest.getProviderApiKey = (provider) =>
          rpcClient.sendGetProviderApiKey(provider);
        // Route OPFS writes/clears through the worker so they land in the
        // worker's OPFS origin rather than the main WebView's — the two can
        // differ (e.g. service mode on Android uses a separate WebView origin).
        window.__pidroidTest.writeOPFS = (parts, content) =>
          rpcClient._sendWorkerTestMessage({ op: "writeResource", parts, content });
        window.__pidroidTest.clearOPFS = () =>
          rpcClient._sendWorkerTestMessage({ op: "clearResources" });
        // Register a synthetic model provider directly on the worker's
        // ModelRuntime (Task 12: settings-refresh-models.spec.ts uses this to
        // make a "newly-available" model exist before the UI re-queries
        // list_models — see the doc comment on the op in worker-test-types.ts).
        window.__pidroidTest.registerTestModelProvider = (providerId, modelId, modelName) =>
          rpcClient._sendWorkerTestMessage({ op: "registerTestModelProvider", providerId, modelId, modelName });
        window.__pidroidTest.serviceMode = false;
        // Extension UI test-seam helpers (Phase 9 Task 2).
        // Captured responses keyed by requestId; reset on each wiring.
        const _extUIResponses = new Map<string, unknown>();
        // Install a single persistent interceptor that records ALL
        // extension_ui_response events. Installing per-request breaks when
        // multiple requests are queued — the restore-on-match pattern
        // discards the outer interceptors for later request IDs.
        {
          const origSend = rpcClient.send.bind(rpcClient);
          (rpcClient as unknown as { send: typeof rpcClient.send }).send = (cmd) => {
            const c = cmd as { type?: string; requestId?: string; result?: unknown };
            if (c.type === "extension_ui_response" && c.requestId !== undefined) {
              _extUIResponses.set(c.requestId, c.result);
            }
            return origSend(cmd);
          };
        }
        window.__pidroidTest.fireExtensionUIRequest = (
          requestId: string,
          method: string,
          params: unknown,
        ) => {
          rpcClient._dispatchEventForTesting({
            type: "extension_ui_request",
            requestId,
            method: method as import("./pi-rpc/types").ExtensionUIMethod,
            params,
          });
        };
        window.__pidroidTest.getLastExtensionUIResponse = (requestId: string): unknown =>
          _extUIResponses.get(requestId) ?? null;
        // getSettings — fetch current persisted settings via Pi RPC. Phase 10 Task 11.
        window.__pidroidTest.getSettings = () => rpcClient.getCurrentSettings();
        // sendSetModel / sendSetThinkingLevel — save settings via the same Pi RPC
        // commands SettingsView.handleSave uses. Used by settings-persistence.spec.ts
        // to drive the production save path without going through the Settings UI.
        window.__pidroidTest.sendSetModel = (provider, modelId) =>
          rpcClient.send({ type: "set_model", model: { id: modelId, provider } } as Omit<import("./pi-rpc/types").PiRpcCommand, "id">);
        window.__pidroidTest.sendSetThinkingLevel = (level) =>
          rpcClient.setThinkingLevel(level);
        // sendPrompt — entry point for session-resume tests. Routes through the
        // production `prompt` Pi RPC command (same path ChatView uses).
        window.__pidroidTest.sendPrompt = (message) => rpcClient.sendPrompt(message);
        // reloadExtensions — calls the production reload_extensions Pi RPC
        // command directly, the same method ChatView's /reload dispatch
        // calls. See the type declaration in src/types/global.d.ts for why
        // this is needed (Editor is disabled while isStreaming, so the
        // busy-path E2E scenario can't race a real in-flight turn via literal
        // keystrokes).
        window.__pidroidTest.reloadExtensions = () => rpcClient.reloadExtensions();
        // getMessages — retrieve messages from the current session via Pi RPC.
        window.__pidroidTest.getMessages = () => rpcClient.getMessages<unknown[]>();
        // fireCompactionEnd — simulate a compaction_end wire event (Task 9). See the
        // matching comment in the service-mode branch above for why a real manual
        // compaction isn't practical to drive from a Playwright test.
        window.__pidroidTest.fireCompactionEnd = (fields) => {
          rpcClient._dispatchEventForTesting({
            type: "compaction_end",
            reason: fields.reason,
            aborted: false,
            willRetry: fields.willRetry ?? false,
            estimatedTokensAfter: fields.estimatedTokensAfter,
            result: {
              summary: fields.summary ?? "Older messages compacted.",
              firstKeptEntryId: "test-entry",
              tokensBefore: fields.tokensBefore,
              estimatedTokensAfter: fields.estimatedTokensAfter,
            },
          });
        };
        // fireAgentSettled — simulate the agent_settled wire event (Task 11).
        // See the matching comment in the service-mode branch above.
        window.__pidroidTest.fireAgentSettled = () => {
          rpcClient._dispatchEventForTesting({ type: "agent_settled" });
        };
        // fireAgentStart — counterpart to fireAgentSettled; see the matching
        // comment in the service-mode branch above.
        window.__pidroidTest.fireAgentStart = () => {
          rpcClient._dispatchEventForTesting({ type: "agent_start" });
        };
        window.__pidroidTest.triggerRenderCrash = () => {
          registerMessageRenderer("test-crash-renderer", () => {
            throw new Error("[test-seam] intentional render crash for error boundary test");
          });
          rpcClient._dispatchEventForTesting({
            type: "custom_entry_appended",
            entryId: `crash-test-${Date.now()}`,
            customType: "test-crash-renderer",
            data: null,
          });
        };
        // getSessionId — returns the sessionId from the most recent
        // session_switched event. Tracked via a persistent subscription.
        let _inProcSessionId: string | null = null;
        window.__pidroidTest.getSessionId = () => _inProcSessionId;
        rpcClient.subscribe((ev) => {
          if (ev.type === "session_switched" && window.__pidroidTest) {
            _inProcSessionId = ev.sessionId;
            window.__pidroidTest.getSessionId = () => _inProcSessionId;
          }
        });
        // Expose surfaceStore messages for Phase 2 A2UI E2E tests.
        // Returns all buffered wire messages across every surface so tests can
        // assert op-type invariants (e.g. SC2: only updateDataModel after initial
        // updateComponents) without knowing the surfaceId in advance.
        window.__pidroidTest.getAllSurfaceMessages = () =>
          surfaceStore.getAllMessages();
      }
      clientRef.current = rpcClient;
      setClient(rpcClient);
      setRpcClientForRenderers(rpcClient);
      attachSurfaceStore(rpcClient);
      attachSlotSurfaceStore(rpcClient);
    })();

    return () => {
      cancelled = true;
      worker?.terminate();
      // Dispose the service port listener if we're in service mode.
      servicePortRef.current?.dispose();
      servicePortRef.current = null;
      setRpcClientForRenderers(null);
      surfaceStore.detach();
      slotSurfaceStore.detach();
    };
  }, []);

  // Deep-link subscription.  Registered once at mount, independent of the
  // agent worker lifecycle.  For Phase 6 T6 we log received URIs to the
  // console; OAuth routing (T7) will replace this handler.
  useEffect(() => {
    let unsubscribe: (() => void) | undefined;

    function handleDeepLink(url: string): void {
      try {
        const { path } = parseDeepLinkUri(url);
        // `url` may carry an OAuth authorization code/state (or worse) in its query
        // string — never log the raw value, only the redacted form. `path` alone
        // (the deep-link's hostname component, e.g. "oauth-callback") is not sensitive.
        console.log("[pidroid] deep-link received:", redactDeepLinkForLog(url), { path });
        if (path === "oauth-callback") {
          // If an Anthropic "Sign in with Claude" login is in-flight (Task 6),
          // its `manual_code` oauth_interaction handler has armed a capture via
          // armManualCodeCapture() (see extension-ui-handlers.ts /
          // oauth-interaction-bridge.ts). That capture — not the Google-flow
          // handleOAuthCallback() below — owns this callback: it forwards the
          // full URL back into the worker, where the Anthropic flow parses
          // code+state and validates CSRF itself. Routing it to
          // handleOAuthCallback() as well would incorrectly treat it as a
          // Google callback (consumeInFlightState has no matching entry for
          // Anthropic and would throw / clear unrelated in-flight state).
          if (resolveManualCodeCapture(url)) {
            console.log("[pidroid] deep-link resolved a pending OAuth manual-code capture");
            return;
          }
          handleOAuthCallback(url).then((providerId) => {
            console.log("[pidroid] OAuth callback handled successfully; activating provider:", providerId);
            // Activate the provider on both:
            //   1. The Rust side (llm_set_active_provider) — gates which URL the
            //      Rust request handler allows.  Must run on the main thread.
            //   2. The worker side (set_active_provider Pi RPC) — updates the
            //      worker-local activeProviderId so llm-fetch.ts injects the
            //      OAuth bearer token into inference requests immediately.
            // Fail fast: log clearly if either side fails so the user knows
            // their sign-in succeeded but provider activation did not.
            invoke("llm_set_active_provider", { provider: providerId }).catch((err: unknown) => {
              console.error("[pidroid] llm_set_active_provider after OAuth failed:", err);
            });
            // clientRef.current always holds the latest PiRpcClient even though
            // this handler closure was registered once (empty dep array).  Using
            // the state variable `client` here would always read null because the
            // deep-link effect runs before the worker boots.
            const rpcClient = clientRef.current;
            if (rpcClient) {
              rpcClient.setActiveProvider(providerId).catch((err: unknown) => {
                console.error("[pidroid] set_active_provider RPC after OAuth failed:", err);
              });
            } else {
              console.warn("[pidroid] set_active_provider skipped: RPC client not yet ready");
            }
          }).catch((err: unknown) => {
            console.error("[pidroid] OAuth callback error:", err);
            // Surface the error visibly — the user needs to know sign-in failed.
            alert(`Sign-in failed: ${err instanceof Error ? err.message : String(err)}`);
          });
        }
      } catch (err) {
        console.warn("[pidroid] deep-link parse error:", err);
      }
    }

    void (async () => {
      // Handle any URI that cold-started the app.
      try {
        const coldStartUrls = await getCurrentDeepLinks();
        if (coldStartUrls) {
          for (const url of coldStartUrls) {
            handleDeepLink(url);
          }
        }
      } catch (err) {
        // Non-Android environments (desktop dev) don't have the deep-link
        // plugin wired up the same way; log and continue.
        console.debug("[pidroid] get_current_deep_link unavailable:", err);
      }

      // Subscribe for deep links that arrive while the app is running.
      try {
        unsubscribe = await subscribeDeepLink(handleDeepLink);
        // On Android: signal Kotlin that the CustomEvent listener is now
        // registered. MainActivity will replay any cold-start URI that arrived
        // before the WebView was ready (via __deepLinkBridge.notifyReady()).
        notifyDeepLinkReady();
      } catch (err) {
        console.warn("[pidroid] subscribeDeepLink failed:", err);
      }
    })();

    return () => {
      unsubscribe?.();
      // Safety net: if this surface (and thus the whole deep-link
      // subscription) tears down while a "Sign in with Claude" manual_code
      // capture is still pending (e.g. HMR, or the App itself unmounting),
      // cancel it rather than leaving the worker's login_provider RPC
      // hanging forever with no one left to feed it a deep link. The
      // primary cancel trigger is Task 6's UI-driven cancel action, which
      // calls cancelManualCodeCapture() directly — this is a fallback for
      // when there's no UI left to click it.
      cancelManualCodeCapture("deep-link subscription torn down");
    };
  }, []);

  // ── Phase 6 Task 5e: Reflect active session in the foreground notification ──
  //
  // Subscribe to session lifecycle events and update the Android persistent
  // notification with the active session name. `update_agent_notification` is
  // a no-op on desktop, so no platform check is needed here.
  //
  // `session_info_changed` carries the user-visible session name on a live
  // rename. `session_switched` carries the newly-active session's stored name
  // directly (see PiRpcEvent doc comment) — it is NOT always "New session":
  // switching into a previously-named session must show that name right away,
  // not fall back to a placeholder that only a later rename would replace.
  useEffect(() => {
    if (!client) return;
    return client.subscribe((ev) => {
      if (ev.type === "session_info_changed") {
        const sessionTitle = ev.name ?? "New session";
        void updateAgentNotification("PiDroid agent", sessionTitle);
      } else if (ev.type === "session_switched") {
        void updateAgentNotification("PiDroid agent", ev.name ?? "New session");
      }
    });
  }, [client]);

  if (!client) return <ThemeProvider><div className="status">Booting agent…</div></ThemeProvider>;

  return (
    <ThemeProvider>
      <div className="app">
        <ErrorBoundary>
          <CredentialFailureBanner client={client} />
        </ErrorBoundary>
        {overlayPermissionDenied && (
          <div style={{ padding: "8px 16px", background: "#2a1a0e", color: "#ffb347", display: "flex", alignItems: "center", gap: "12px", fontSize: "13px", flexShrink: 0 }}>
            <span style={{ flex: 1 }}>Background agent disabled — grant overlay permission for background persistence.</span>
            <button
              style={{ padding: "4px 12px", background: "#e67e22", color: "white", border: "none", borderRadius: "4px", cursor: "pointer", flexShrink: 0 }}
              onClick={handleGrantOverlayPermission}
            >
              Grant
            </button>
          </div>
        )}
        <nav className="tab-bar">
          <button
            className={tab === "chat" ? "tab active" : "tab"}
            onClick={() => setTab("chat")}
          >
            Chat
          </button>
          <button
            className={tab === "sessions" ? "tab active" : "tab"}
            onClick={() => setTab("sessions")}
          >
            Sessions
          </button>
          <button
            className={tab === "settings" ? "tab active" : "tab"}
            onClick={() => setTab("settings")}
          >
            Settings
          </button>
          <button
            className={tab === "diagnostics" ? "tab active" : "tab"}
            onClick={() => setTab("diagnostics")}
          >
            Diagnostics
          </button>
        </nav>
        <ErrorBoundary key={tab}>
          {tab === "chat" ? (
            <ChatView
              client={client}
              extensionTitle={extensionTitle}
              extensionWorkingMessage={extensionWorkingMessage}
              extensionFooterEntries={extensionFooterEntries}
              widgetsAbove={widgetsAbove}
              widgetsBelow={widgetsBelow}
              onEditorReady={(api) => { editorApiRef.current = api; }}
            />
          ) : tab === "sessions" ? (
            <SessionsView client={client} onSwitched={() => setTab("chat")} />
          ) : tab === "settings" ? (
            <SettingsView client={client} />
          ) : (
            <DiagnosticsView client={client} />
          )}
        </ErrorBoundary>
        <ErrorBoundary>
          <ExtensionUIHost
            client={client}
            onSetTitle={setExtensionTitle}
            onSetWorkingMessage={setExtensionWorkingMessage}
            onSetStatus={onSetStatus}
            onSetFooter={onSetFooter}
            onSetWidget={onSetWidget}
            onSetEditorText={onSetEditorText}
          />
        </ErrorBoundary>
        <ErrorBoundary>
          <OverlayPanel />
        </ErrorBoundary>
      </div>
    </ThemeProvider>
  );
}

/**
 * Race a promise against a wall-clock deadline. Rejects if the deadline
 * elapses before the wrapped promise settles.
 */
function withTimeout<T>(p: Promise<T>, ms: number, label: string): Promise<T> {
  return Promise.race([
    p,
    new Promise<T>((_, reject) =>
      setTimeout(
        () => reject(new Error(`[pidroid] ${label} timed out after ${ms} ms`)),
        ms,
      ),
    ),
  ]);
}

/**
 * Try to start AgentService. Returns true if the service starts and becomes
 * running, false if start fails or times out.
 *
 * Each Tauri IPC invoke is guarded by a 3 s timeout so that a hung IPC
 * channel (observed in WebKitGTK headless mode with TAURI_WEBVIEW_AUTOMATION)
 * does not block the entire boot path. On desktop / non-Android targets the
 * status is always `running: false`, so the in-process Worker path is taken
 * after at most ~4 s (500 ms delay + two 3 s IPC probes worst-case).
 */
async function tryStartService(): Promise<boolean> {
  try {
    await withTimeout(startAgentService(), 3_000, "startAgentService");
    // Give the service a moment to start (startForegroundService is async on Android).
    await new Promise((r) => setTimeout(r, 500));
    const status = await withTimeout(
      getAgentServiceStatus(),
      3_000,
      "getAgentServiceStatus (tryStart)",
    );
    return status.running;
  } catch (err) {
    console.warn("[pidroid] tryStartService failed:", err);
    return false;
  }
}
