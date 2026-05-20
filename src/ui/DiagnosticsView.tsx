import { useEffect, useState } from "react";
import type { PiRpcClient } from "../pi-rpc/client";

export type ProbeStatus = "pass" | "fail" | "info";
export interface ProbeResult {
  name: string;
  status: ProbeStatus;
  detail: string;
}

async function probeOpfsInWorker(): Promise<{ status: "pass" | "fail"; detail: string }> {
  if (typeof Worker === "undefined") {
    return { status: "fail", detail: "Worker not defined in this environment" };
  }
  if (typeof navigator === "undefined" || !(navigator as any).storage?.getDirectory) {
    return { status: "fail", detail: "navigator.storage.getDirectory unavailable" };
  }
  // Random filename to avoid colliding with concurrent probe runs (React Strict
  // Mode double-invokes effects in dev; collision => NoModificationAllowedError).
  const probeName = `__worker_probe_${Date.now()}_${Math.random().toString(36).slice(2)}`;
  const workerCode = `
    self.onmessage = async (e) => {
      const probeName = e.data;
      try {
        const root = await navigator.storage.getDirectory();
        const fh = await root.getFileHandle(probeName, { create: true });
        if (typeof fh.createSyncAccessHandle !== "function") {
          self.postMessage({ ok: false, error: "no createSyncAccessHandle in worker" });
          return;
        }
        const handle = await fh.createSyncAccessHandle();
        try {
          const writeBuf = new TextEncoder().encode("hello-opfs");
          handle.write(writeBuf, { at: 0 });
          handle.flush();
          const readBuf = new Uint8Array(64);
          const n = handle.read(readBuf, { at: 0 });
          const readStr = new TextDecoder().decode(readBuf.slice(0, n));
          handle.close();
          await root.removeEntry(probeName);
          if (readStr !== "hello-opfs") {
            self.postMessage({ ok: false, error: "round-trip mismatch: got " + JSON.stringify(readStr) });
          } else {
            self.postMessage({ ok: true, detail: "wrote+read " + n + " bytes via sync handle" });
          }
        } catch (innerErr) {
          try { handle.close(); } catch {}
          try { await root.removeEntry(probeName); } catch {}
          throw innerErr;
        }
      } catch (err) {
        self.postMessage({ ok: false, error: String(err) });
      }
    };
  `;
  const blob = new Blob([workerCode], { type: "application/javascript" });
  const url = URL.createObjectURL(blob);
  const worker = new Worker(url);
  try {
    const result = await new Promise<{ ok: boolean; detail?: string; error?: string }>((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error("worker probe timed out after 5s")), 5000);
      worker.onmessage = (e) => {
        clearTimeout(timeout);
        resolve(e.data);
      };
      worker.onerror = (e) => {
        clearTimeout(timeout);
        reject(new Error("worker error: " + (e.message || "(no message)")));
      };
      worker.postMessage(probeName);
    });
    if (result.ok) {
      return { status: "pass", detail: result.detail ?? "ok" };
    } else {
      return { status: "fail", detail: result.error ?? "(no error)" };
    }
  } catch (err) {
    return { status: "fail", detail: `harness: ${String(err)}` };
  } finally {
    worker.terminate();
    URL.revokeObjectURL(url);
  }
}

export async function runDiagnostics(): Promise<ProbeResult[]> {
  const results: ProbeResult[] = [];

  // Probe 1: User agent
  results.push({
    name: "User agent",
    status: "info",
    detail: navigator.userAgent,
  });

  // Probe 2: Vendor / platform
  results.push({
    name: "Vendor / platform",
    status: "info",
    detail: `vendor=${navigator.vendor ?? "(none)"} platform=${(navigator as any).platform ?? "(unknown)"}`,
  });

  // Probe 3: crossOriginIsolated
  results.push({
    name: "crossOriginIsolated",
    status: (globalThis as any).crossOriginIsolated ? "pass" : "fail",
    detail: `globalThis.crossOriginIsolated === ${(globalThis as any).crossOriginIsolated}`,
  });

  // Probe 4: SharedArrayBuffer constructor
  results.push({
    name: "SharedArrayBuffer constructor",
    status: typeof SharedArrayBuffer === "function" ? "pass" : "fail",
    detail: `typeof SharedArrayBuffer === ${typeof SharedArrayBuffer}`,
  });

  // Probe 5: Allocate a SharedArrayBuffer
  try {
    const sab = new SharedArrayBuffer(8);
    results.push({
      name: "Allocate SharedArrayBuffer(8)",
      status: "pass",
      detail: `byteLength=${sab.byteLength}`,
    });
  } catch (err) {
    results.push({
      name: "Allocate SharedArrayBuffer(8)",
      status: "fail",
      detail: `threw: ${String(err)}`,
    });
  }

  // Probe 6: Atomics object
  results.push({
    name: "Atomics object",
    status: typeof Atomics === "object" && Atomics !== null ? "pass" : "fail",
    detail: `typeof Atomics === ${typeof Atomics}`,
  });

  // Probe 7: Atomics.wait (requires SAB)
  try {
    const sab = new SharedArrayBuffer(8);
    const view = new Int32Array(sab);
    const result = Atomics.wait(view, 0, 1, 0);
    results.push({
      name: "Atomics.wait(view, 0, 1, 0)",
      status: "pass",
      detail: `returned "${result}"`,
    });
  } catch (err) {
    results.push({
      name: "Atomics.wait(view, 0, 1, 0)",
      status: "fail",
      detail: `threw: ${String(err)}`,
    });
  }

  // Probe 8: WebAssembly.promising (JSPI v3, May 2024+ spec)
  results.push({
    name: "WebAssembly.promising (JSPI v3)",
    status: typeof (WebAssembly as any).promising === "function" ? "pass" : "fail",
    detail: `typeof WebAssembly.promising === ${typeof (WebAssembly as any).promising}`,
  });

  // Probe 9: WebAssembly.Suspender (earlier JSPI spec)
  results.push({
    name: "WebAssembly.Suspender (older JSPI)",
    status: typeof (WebAssembly as any).Suspender === "function" ? "pass" : "fail",
    detail: `typeof WebAssembly.Suspender === ${typeof (WebAssembly as any).Suspender}`,
  });

  // Probe 10: WebAssembly.compile a minimal module
  const wasmBytes = new Uint8Array([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    0x01, 0x04, 0x01, 0x60, 0x00, 0x00,
    0x03, 0x02, 0x01, 0x00,
    0x07, 0x06, 0x01, 0x02, 0x6f, 0x6b, 0x00, 0x00,
    0x0a, 0x04, 0x01, 0x02, 0x00, 0x0b,
  ]);
  try {
    const module = await WebAssembly.compile(wasmBytes);
    const exports = WebAssembly.Module.exports(module);
    results.push({
      name: "WebAssembly.compile",
      status: "pass",
      detail: `compiled, exports: [${exports.map(e => e.name).join(",")}]`,
    });
  } catch (err) {
    results.push({
      name: "WebAssembly.compile",
      status: "fail",
      detail: `threw: ${String(err)}`,
    });
  }

  // Probes 11–14 run in the main WebView origin (http://tauri.localhost/).
  // On Android in service mode the agent worker lives in a different origin
  // (https://appassets.androidplatform.net/) with its own OPFS storage.
  // These results reflect OPFS availability in the *main* WebView, not the
  // agent's actual storage — a "pass" here does NOT guarantee the agent's
  // OPFS is healthy. The worker's OPFS is exercised by the agent's own
  // boot path (BashToolEnv, SessionManager) and validated via the Android
  // test suite, not here.

  // Probe 11: OPFS API exists (main WebView)
  results.push({
    name: "navigator.storage.getDirectory (main WebView)",
    status: typeof navigator.storage?.getDirectory === "function" ? "pass" : "fail",
    detail: `typeof === ${typeof navigator.storage?.getDirectory}`,
  });

  // Probe 12: Get OPFS root (main WebView)
  try {
    const root = await navigator.storage.getDirectory();
    results.push({
      name: "navigator.storage.getDirectory() (main WebView)",
      status: "pass",
      detail: `root kind=${root.kind} name="${root.name}"`,
    });
  } catch (err) {
    results.push({
      name: "navigator.storage.getDirectory() (main WebView)",
      status: "fail",
      detail: `threw: ${String(err)}`,
    });
  }

  // Probe 13: createSyncAccessHandle method exists on FileHandle prototype (main WebView)
  try {
    const root = await navigator.storage.getDirectory();
    const fh = await root.getFileHandle("__diag_probe", { create: true });
    const hasMethod = typeof (fh as any).createSyncAccessHandle === "function";
    try { await root.removeEntry("__diag_probe"); } catch {}
    results.push({
      name: "createSyncAccessHandle method on FileHandle (main WebView)",
      status: hasMethod ? "pass" : "fail",
      detail: `typeof fh.createSyncAccessHandle === ${typeof (fh as any).createSyncAccessHandle}`,
    });
  } catch (err) {
    results.push({
      name: "createSyncAccessHandle method on FileHandle (main WebView)",
      status: "fail",
      detail: `setup threw: ${String(err)}`,
    });
  }

  // Probe 14: createSyncAccessHandle actually works in a Worker spawned from
  // the main WebView (definitive test for THIS WebView's OPFS — not the
  // agent's, which runs in a separate WebView/origin on Android service mode).
  const workerResult = await probeOpfsInWorker();
  results.push({
    name: "createSyncAccessHandle in main-WebView Worker (round-trip)",
    status: workerResult.status,
    detail: workerResult.detail,
  });

  // Probe 15: Viewport
  results.push({
    name: "Viewport",
    status: "info",
    detail:
      typeof window !== "undefined"
        ? `${window.innerWidth}x${window.innerHeight} @${window.devicePixelRatio}x`
        : "(no window)",
  });

  return results;
}

// Logs probe results to console as a structured JSON line for adb logcat capture.
export async function logDiagnostics(label = "boot"): Promise<void> {
  try {
    const results = await runDiagnostics();
    console.log(`[pidroid-diag:${label}] ${JSON.stringify(results)}`);
  } catch (err) {
    console.error(`[pidroid-diag:${label}] runDiagnostics threw:`, err);
  }
}

interface ExtensionErrorEntry {
  source: string;
  message: string;
  time: number;
}

interface BashCapabilitiesState {
  degraded: boolean;
  loaded: string[];
  failed: Array<{ name: string; reason: string }>;
}

interface DiagnosticsViewProps {
  client?: PiRpcClient;
}

export function DiagnosticsView({ client }: DiagnosticsViewProps) {
  const [results, setResults] = useState<ProbeResult[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [extensionErrors, setExtensionErrors] = useState<ExtensionErrorEntry[]>([]);
  const [expandedErrors, setExpandedErrors] = useState<Set<number>>(new Set());
  const [bashCaps, setBashCaps] = useState<BashCapabilitiesState | null>(null);

  useEffect(() => {
    runDiagnostics()
      .then((r) => {
        console.log(`[pidroid-diag:view] ${JSON.stringify(r)}`);
        return r;
      })
      .then(setResults)
      .catch((err) => setError(String(err)));
  }, []);

  useEffect(() => {
    if (!client) return;
    return client.onExtensionError((source, message) => {
      setExtensionErrors((prev) => [...prev, { source, message, time: Date.now() }]);
    });
  }, [client]);

  useEffect(() => {
    if (!client) return;
    return client.onBashCapabilities((caps) => {
      setBashCaps(caps);
    });
  }, [client]);

  const toggleExpanded = (index: number) => {
    setExpandedErrors((prev) => {
      const next = new Set(prev);
      if (next.has(index)) {
        next.delete(index);
      } else {
        next.add(index);
      }
      return next;
    });
  };

  if (error) return <div className="diag-error">Diagnostics error: {error}</div>;
  if (!results) return <div className="diag-loading">Running probes…</div>;

  return (
    <div className="diagnostics">
      {bashCaps !== null && (
        <section className="diag-section">
          <h2>Bash Capabilities</h2>
          <div className="diag-list">
            <div className={`diag-row diag-${bashCaps.degraded ? "fail" : "pass"}`}>
              <div className="diag-name">JSPI / bash engine</div>
              <div className="diag-status">{bashCaps.degraded ? "DEGRADED" : "OK"}</div>
              <div className="diag-detail">
                {bashCaps.degraded
                  ? "JSPI unavailable — bash tool disabled"
                  : `${bashCaps.loaded.length} module(s) loaded`}
              </div>
            </div>
            {bashCaps.loaded.map((name) => (
              <div key={name} className="diag-row diag-pass">
                <div className="diag-name">{name}</div>
                <div className="diag-status">OK</div>
                <div className="diag-detail">loaded</div>
              </div>
            ))}
            {bashCaps.failed.map(({ name, reason }) => (
              <div key={name} className="diag-row diag-fail">
                <div className="diag-name">{name}</div>
                <div className="diag-status">FAIL</div>
                <div className="diag-detail">{reason}</div>
              </div>
            ))}
          </div>
        </section>
      )}
      {extensionErrors.length > 0 && (
        <section className="diag-section diag-section-errors">
          <h2>Resource Loading</h2>
          <p className="diag-help">
            {extensionErrors.length} error{extensionErrors.length !== 1 ? "s" : ""} occurred while loading extensions.
          </p>
          <div className="diag-list">
            {extensionErrors.map((e, i) => (
              <div
                key={i}
                className="diag-row diag-fail extension-error-item"
                onClick={() => toggleExpanded(i)}
                role="button"
                tabIndex={0}
                onKeyDown={(ev) => { if (ev.key === "Enter" || ev.key === " ") toggleExpanded(i); }}
                aria-expanded={expandedErrors.has(i)}
              >
                <div className="diag-name">{e.source}</div>
                <div className="diag-status">ERROR</div>
                {expandedErrors.has(i) && (
                  <div className="diag-detail">{e.message}</div>
                )}
              </div>
            ))}
          </div>
        </section>
      )}
      <section className="diag-section">
        <h2>WebView Capabilities</h2>
        <p className="diag-help">
          Tap "Run again" if the screen looks blank.
        </p>
        <button
          className="diag-rerun"
          onClick={() => {
            setResults(null);
            runDiagnostics().then(setResults);
          }}
        >
          Run again
        </button>
        <div className="diag-list">
          {results.map((r, i) => (
            <div key={i} className={`diag-row diag-${r.status}`}>
              <div className="diag-name">{r.name}</div>
              <div className="diag-status">{r.status.toUpperCase()}</div>
              <div className="diag-detail">{r.detail}</div>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
