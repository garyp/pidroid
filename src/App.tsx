import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChatView } from "./ui/ChatView";
import { CredentialFailureBanner } from "./ui/CredentialFailureBanner";
import { DiagnosticsView } from "./ui/DiagnosticsView";
import { ExtensionUIHost } from "./ui/ExtensionUIHost";
import { SessionsView } from "./ui/SessionsView";
import { SettingsView } from "./ui/SettingsView";
import { PiRpcClient } from "./pi-rpc/client";
import { attachWorkerTauriHost } from "./lib/worker-tauri-host";
import { getCurrentDeepLinks, notifyDeepLinkReady, parseDeepLinkUri, subscribeDeepLink } from "./lib/deep-link";
import { handleOAuthCallback } from "./oauth";

type Tab = "chat" | "sessions" | "settings" | "diagnostics";

export function App() {
  const [client, setClient] = useState<PiRpcClient | null>(null);
  const [tab, setTab] = useState<Tab>("chat");

  useEffect(() => {
    let cancelled = false;
    let worker: Worker | null = null;
    (async () => {
      // llm_set_active_provider must run on the main thread (workers don't have Tauri IPC).
      invoke("llm_set_active_provider", { provider: "anthropic" }).catch((err) => {
        console.warn("[pidroid] llm_set_active_provider failed:", err);
      });
      if (cancelled) return;
      worker = new Worker(new URL("./agent/worker.ts", import.meta.url), {
        type: "module",
      });
      // Attach the Tauri IPC proxy host BEFORE the PiRpcClient takes over the
      // worker's onmessage. The host uses addEventListener and routes only
      // __tauri-tagged messages, so it coexists with the Pi RPC channel.
      attachWorkerTauriHost(worker);
      const rpcClient = new PiRpcClient(worker as unknown as never);
      // Record workerReady timing on the first session_switched event, which
      // is the first observable signal that the worker boot sequence completed.
      // Unsubscribed immediately after the first event so it doesn't linger.
      // Also capture the worker_boot_breakdown event so getPerfTimings() exposes
      // the per-phase breakdown to the perf baseline script and test seam.
      const unsubPerfWorkerReady = rpcClient.subscribe((ev) => {
        if (ev.type === "session_switched") {
          window.__pidroidPerfTimings.workerReady = performance.now();
          unsubPerfWorkerReady();
        }
        if (ev.type === "worker_boot_breakdown") {
          window.__pidroidPerfTimings.workerBootBreakdown = {
            persistMs: ev.persistMs,
            opfsInitMs: ev.opfsInitMs,
            modelsJsonMs: ev.modelsJsonMs,
            bashInitMs: ev.bashInitMs,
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
      // Expose client event dispatcher and bash helper for E2E tests.
      if (import.meta.env.PIDROID_TEST_SEAM === "1" && window.__pidroidTest) {
        window.__pidroidTest.fireCredentialPersistFailed = (message: string) => {
          rpcClient._dispatchEventForTesting({ type: "credential_persist_failed", message });
        };
        window.__pidroidTest.fireExtensionError = (source: string, message: string) => {
          rpcClient._dispatchEventForTesting({ type: "extension_error", source, message });
        };
        window.__pidroidTest.sendBash = (command, opts) => rpcClient.sendBash(command, opts);
        window.__pidroidTest.getCommands = () => rpcClient.sendGetCommands();
      }
      setClient(rpcClient);
    })();
    return () => {
      cancelled = true;
      worker?.terminate();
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
        console.log("[pidroid] deep-link received:", url, { path });
        if (path === "oauth-callback") {
          handleOAuthCallback(url).then(() => {
            console.log("[pidroid] OAuth callback handled successfully");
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
    };
  }, []);

  if (!client) return <div className="status">Booting agent…</div>;

  return (
    <div className="app">
      <CredentialFailureBanner client={client} />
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
      {tab === "chat" ? (
        <ChatView client={client} />
      ) : tab === "sessions" ? (
        <SessionsView client={client} onSwitched={() => setTab("chat")} />
      ) : tab === "settings" ? (
        <SettingsView client={client} />
      ) : (
        <DiagnosticsView client={client} />
      )}
      <ExtensionUIHost client={client} />
    </div>
  );
}
