import { useEffect, useState } from "react";

export type ProbeStatus = "pass" | "fail" | "info";
export interface ProbeResult {
  name: string;
  status: ProbeStatus;
  detail: string;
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

  // Probe 11: Viewport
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

export function DiagnosticsView() {
  const [results, setResults] = useState<ProbeResult[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    runDiagnostics()
      .then((r) => {
        console.log(`[pidroid-diag:view] ${JSON.stringify(r)}`);
        return r;
      })
      .then(setResults)
      .catch((err) => setError(String(err)));
  }, []);

  if (error) return <div className="diag-error">Diagnostics error: {error}</div>;
  if (!results) return <div className="diag-loading">Running probes…</div>;

  return (
    <div className="diagnostics">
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
    </div>
  );
}
