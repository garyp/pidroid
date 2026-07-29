// On-device regression guard for the "Export JSONL kills the app" crash.
//
// ## The bug this locks down
//
// The share command is the only `#[tauri::command]` in src-tauri that is
// declared `async` AND makes a JNI call. Tauri dispatches async commands onto
// the async runtime, and a Tokio worker thread has no Java stack frames, so
// `FindClass` resolves against the system class loader — which does not know app
// classes. `find_class("app/pidroid/MainActivity")` therefore failed, and jni-rs
// reports a failed call as `Err(Error::JavaException)` while leaving the
// `ClassNotFoundException` **pending** on the thread. When the `AttachGuard`
// dropped, `DetachCurrentThread` ran with that exception still pending, so ART
// handed it to `RuntimeInit$KillApplicationHandler` and killed the process.
//
// Both halves of the fix are on this path: `jni_util::find_app_class` resolves
// MainActivity through the app class loader, and `jni_util::with_jvm` clears any
// pending exception before its guard detaches the thread.
//
// Symptom: tapping "Export JSONL" dropped the user to the home screen and
// Android reported "the app keeps crashing". Size-independent — a two-message
// session crashed just as reliably as a large one.
//
// ## Why only an on-device test catches it
//
// tests/e2e/session-list.spec.ts already drives this exact UI path, but against
// the mocked Tauri IPC (`tests/e2e/fixtures/tauri-mock.ts`), where `share_file`
// simply resolves. The crash lives entirely in the JNI/ART layer, so it is
// invisible to layers 1 and 2 by construction — see AGENTS.md, "Android
// verification is mandatory for worker-side changes".
//
// ## What this asserts
//
// The app's PID is unchanged after the export, and logcat shows neither a
// FATAL EXCEPTION nor a MainActivity ClassNotFoundException. A surviving PID is
// the load-bearing assertion: the old code killed the process outright, so any
// regression flips this red.
//
// Requires a running emulator/device (like every tests/android/*.spec.ts).
import { beforeAll, describe, expect, it } from "vitest";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import {
  adbBin,
  clearAppData,
  clearLogcat,
  dumpLogcat,
  evaluateInTarget,
  forceStopApp,
  forwardWebViewCdp,
  listDevices,
  startApp,
  waitFor,
} from "./helpers/emulator";

const execAsync = promisify(execFile);

async function adb(...args: string[]): Promise<string> {
  const { stdout } = await execAsync(adbBin(), args);
  return stdout;
}

/** The app's current PID, or null when the process is not running. */
async function appPid(): Promise<string | null> {
  const out = (await adb("shell", "pidof", "app.pidroid")).trim();
  return out.length > 0 ? out.split(/\s+/)[0]! : null;
}

let cdpPort = 0;

// A clean boot has no credential/model; seed both so a real prompt can drive
// the mock LLM (PIDROID_MOCK_LLM=1) and produce a session with JSONL to export.
const PROVIDER = "anthropic";
const MODEL = "claude-haiku-4-5";
const FAKE_KEY = `sk-test-share-text-${Date.now()}`;

describe("android export JSONL / share_file", () => {
  beforeAll(async () => {
    const devices = await listDevices();
    if (devices.length === 0) throw new Error("No emulator/device attached");
    await forceStopApp();
    await clearAppData();
    await clearLogcat();
    await startApp();
    cdpPort = await waitFor(
      0,
      async () => {
        try {
          return await forwardWebViewCdp();
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 30_000, label: "WebView CDP socket" },
    );
    await waitFor(
      cdpPort,
      async (p) => {
        const json = (await evaluateInTarget(
          p,
          "page",
          "JSON.stringify([...document.querySelectorAll('button.tab')].map(b => b.textContent.trim()))",
        )) as string | undefined;
        return json && json !== "[]" ? JSON.parse(json) : undefined;
      },
      // Service-mode boot (WASM + Stronghold + SessionManager) can take a while.
      { timeoutMs: 60_000, label: "tab bar render" },
    );
    await waitFor(
      cdpPort,
      async (p) => {
        const ready = (await evaluateInTarget(
          p,
          "page",
          "window.__pidroidTest?.isWorkerReady() === true",
        )) as boolean;
        return ready ? true : undefined;
      },
      { timeoutMs: 30_000, pollMs: 300, label: "worker ready (session_switched received)" },
    );
    await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        await window.__pidroidTest.setProviderApiKey(${JSON.stringify(PROVIDER)}, ${JSON.stringify(FAKE_KEY)});
        await window.__pidroidTest.sendSetModel(${JSON.stringify(PROVIDER)}, ${JSON.stringify(MODEL)});
      })()`,
    );
  }, 90_000);

  it("survives Export JSONL on a short session", async () => {
    // Produce a session with content: one prompt + one mock assistant reply.
    // Deliberately short — the crash was size-independent. (Size no longer
    // gates the share path either: share_file passes a FileProvider URI, so
    // nothing large crosses the Binder transaction.)
    await evaluateInTarget(
      cdpPort,
      "page",
      `(() => {
        const ta = document.querySelector('.editor textarea');
        const setter = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set;
        setter.call(ta, 'android export check');
        ta.dispatchEvent(new Event('input', { bubbles: true }));
        [...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Send').click();
        return 'sent';
      })()`,
    );
    await waitFor(
      cdpPort,
      async (p) => {
        const txt = (await evaluateInTarget(
          p,
          "page",
          "document.querySelector('.msg-assistant')?.textContent ?? ''",
        )) as string;
        return txt.includes("Hello! You said: android export check") ? txt : undefined;
      },
      { timeoutMs: 20_000, label: "assistant reply render" },
    );

    const pidBefore = await appPid();
    expect(pidBefore, "app should be running before the export").not.toBeNull();

    // Drive the real UI path: Sessions tab → ⋮ menu → Export JSONL.
    await evaluateInTarget(
      cdpPort,
      "page",
      `[...document.querySelectorAll('button')].find(b => b.textContent.trim() === 'Sessions').click()`,
    );
    await waitFor(
      cdpPort,
      async (p) => {
        const n = (await evaluateInTarget(
          p,
          "page",
          "document.querySelectorAll('.session-row').length",
        )) as number;
        return n > 0 ? n : undefined;
      },
      { timeoutMs: 15_000, label: "session row render" },
    );
    const clicked = (await evaluateInTarget(
      cdpPort,
      "page",
      `(async () => {
        const trigger = document.querySelector('button[aria-label="Session actions"]');
        if (!trigger) return 'no-trigger';
        trigger.click();
        // The menu is conditionally rendered on React state (menuOpen), so it is
        // not in the DOM synchronously after the click — wait a frame for React
        // to flush the re-render before querying for the item.
        await new Promise((r) => requestAnimationFrame(() => r(undefined)));
        const item = [...document.querySelectorAll('.session-menu-item')]
          .find(b => b.textContent.trim() === 'Export JSONL');
        if (!item) return 'no-menu-item';
        item.click();
        return 'clicked';
      })()`,
      { userGesture: true },
    )) as string;
    expect(clicked).toBe("clicked");

    // Give the invoke → JNI → share sheet round trip time to complete (and to
    // crash the process, if the regression is back).
    await new Promise((r) => setTimeout(r, 5_000));

    // Load-bearing assertion: same PID means the process was never killed.
    // Old behaviour: pidof returns null (killed) or a new PID (relaunched).
    const pidAfter = await appPid();
    expect(
      pidAfter,
      "app process died during Export JSONL — pending-exception crash is back",
    ).toBe(pidBefore);

    const log = await dumpLogcat();
    expect(log).not.toContain("FATAL EXCEPTION");
    // The specific throwable the old code left pending on the Tokio thread.
    expect(log).not.toMatch(/ClassNotFoundException.*MainActivity/);
  }, 90_000);
});
