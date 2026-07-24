// Vitest globalSetup for the Android emulator suite.
//
// Responsibilities:
//   - Spawn a Vite dev server with PIDROID_MOCK_LLM=1 PIDROID_TEST_SEAM=1
//     so the LLM mock alias and the window.__pidroidTest seam are baked into
//     the served bundle.
//   - adb reverse tcp:1420 → 1420 so the emulator's WebView can reach
//     the host's Vite server at http://localhost:1420.
//   - Generate tests/android/fixtures/download-1mb.bin once (if missing) —
//     the file-downloader spec fetches it through Vite's `/@fs/<abs-path>`
//     raw-file serving (no vite.config.ts change needed; Vite serves any
//     file under the project root that way by default) and compares its
//     downloaded sha256 against a host-side hash of this same file.
//   - Tear it all down at the end of the suite.
//
// The debug-mode APK (built with `tauri android build --debug`) expects a
// live dev server. We can't use a release APK because Wry only exposes
// WebView CDP (`setWebContentsDebuggingEnabled(true)`) in debug builds —
// without CDP the test harness has no way to introspect the page.

import { spawn, execFile } from "node:child_process";
import { promisify } from "node:util";
import { createHash, randomBytes } from "node:crypto";
import { existsSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, resolve } from "node:path";
import {
  adbBin,
  forceStopApp,
  forwardWebViewCdp,
  removeAllForwards,
  startApp,
  waitFor,
} from "./helpers/emulator";

const exec = promisify(execFile);

const PORT = 1420;

/** Absolute path to the 1 MB download fixture — also used by file-downloader.spec.ts. */
export const DOWNLOAD_FIXTURE_PATH = resolve(
  process.cwd(),
  "tests/android/fixtures/download-1mb.bin",
);

/**
 * Write a deterministic-per-run-but-not-committed ~1 MB fixture once. Not
 * committed (see .gitignore) — regenerated here on demand so a fresh
 * checkout doesn't need a binary blob in git history. Content doesn't need
 * to be reproducible across runs (the spec always hashes whatever is on
 * disk right before it downloads it), so plain crypto.randomBytes is fine
 * and — being high-entropy — makes any truncation/corruption bug in the
 * download path immediately visible as a hash mismatch.
 */
async function ensureDownloadFixture(): Promise<void> {
  if (existsSync(DOWNLOAD_FIXTURE_PATH)) return;
  await mkdir(dirname(DOWNLOAD_FIXTURE_PATH), { recursive: true });
  await writeFile(DOWNLOAD_FIXTURE_PATH, randomBytes(1_000_000));
}

// ---------------------------------------------------------------------------
// Local LLM (tauri-plugin-local-llm) model provisioning — Task 5.
//
// A REAL tiny .litertlm model (litert-community/Qwen3-0.6B), never a fake
// fixture: local-llm.spec.ts drives the actual LiteRT-LM engine, and a
// synthetic file would fail `Engine.initialize()` immediately rather than
// exercising anything the spec is meant to catch.
//
// This section only manages the HOST-SIDE cache
// ($HOME/.cache/pidroid-test-models). The `adb push` onto the device
// deliberately does NOT happen here — see pushModelToDevice()'s doc comment
// for why it must run from local-llm.spec.ts's own beforeAll instead, after
// that spec's own clearAppData() call.
//
// IMPLEMENTATION NOTE ON THE PINNED SHA256 (read before touching this file):
// This sandbox's egress proxy denies huggingface.co outright — confirmed
// with `curl -v` CONNECT attempts to huggingface.co, hf.co,
// cdn-lfs.huggingface.co and cdn-lfs-us-1.huggingface.co, all returning a
// bare "403 Forbidden" at the CONNECT-tunnel stage (see the recorded
// `recentRelayFailures` at $HTTPS_PROXY/__agentproxy/status), unlike
// dl.google.com/raw.githubusercontent.com/repo1.maven.org which all work
// fine from here. So the exact filename and a Hugging-Face-declared sha256
// could NOT be read and hardcoded as source-level constants the way Task 4
// pinned the litertlm Maven artifact — doing so from a web-search summary
// (unverifiable from this sandbox) would be exactly the kind of unconfirmed
// claim this codebase's citation discipline exists to prevent (see Task 4's
// report: "0 hallucination-risk symbols").
//
// Design instead: discover the filename from the HF API at *provision* time
// (never hardcoded), download it, and pin whatever sha256 either (a) Hugging
// Face's own API declares for that LFS blob, or (b) — if the API response
// doesn't include one — our own first successful download computed, into a
// local sidecar file. Every subsequent run (on any machine, once the cache
// is warm) verifies against that pinned value with zero network I/O. A
// maintainer with real HF access can upgrade past the trust-on-first-download
// case at any time by deleting the sidecar and re-running once, or by
// exporting PIDROID_LOCAL_LLM_MODEL_FILENAME to force a specific file.
const MODEL_REPO = "litert-community/Qwen3-0.6B";
export const MODEL_CACHE_DIR = resolve(process.env.HOME ?? "/root", ".cache/pidroid-test-models");
const MODEL_META_PATH = resolve(MODEL_CACHE_DIR, "qwen3-0.6b.meta.json");

/** Android package under test — matches PACKAGE in helpers/emulator.ts (not exported there). */
const APP_PACKAGE = "app.pidroid";

/** Where the model lands on-device, under the app's own external-files downloads root
 * (matches tauri-plugin-file-downloader's `getExternalFilesDir(null)/downloads` convention —
 * see DownloaderPlugin.kt — so a pushed model looks exactly like one the
 * file-downloader plugin would have fetched for real). */
const DEVICE_MODEL_DIR = `/storage/emulated/0/Android/data/${APP_PACKAGE}/files/downloads/models/qwen3-0.6b`;

interface ModelMeta {
  filename: string;
  sha256: string;
}

export interface LocalLlmModelInfo {
  /** Absolute host path to the cached, sha256-verified .litertlm file. */
  path: string;
  filename: string;
  sha256: string;
}

interface HfSibling {
  rfilename: string;
  size?: number;
  lfs?: { sha256?: string; size?: number };
}
interface HfModelInfo {
  siblings?: HfSibling[];
}

/** Vendor/hardware-specific artifacts (e.g. `Qwen3-0.6B.mediatek.mt6993.litertlm`,
 * per Task 4's report) that would fail Engine.initialize() on a plain x86_64
 * CPU-only emulator — excluded so the generic build is picked automatically. */
const VENDOR_FILENAME_BLOCKLIST = [
  "mediatek",
  "qualcomm",
  "samsung",
  "hexagon",
  "mtk",
  "exynos",
  "npu",
  "gpu",
];

async function readMeta(): Promise<ModelMeta | null> {
  try {
    return JSON.parse(await readFile(MODEL_META_PATH, "utf8")) as ModelMeta;
  } catch {
    return null;
  }
}

async function writeMeta(meta: ModelMeta): Promise<void> {
  await mkdir(MODEL_CACHE_DIR, { recursive: true });
  await writeFile(MODEL_META_PATH, JSON.stringify(meta, null, 2));
}

async function sha256File(path: string): Promise<string> {
  return createHash("sha256").update(await readFile(path)).digest("hex");
}

function pickModelFilename(info: HfModelInfo): string {
  const override = process.env.PIDROID_LOCAL_LLM_MODEL_FILENAME;
  if (override) return override;

  const candidates = (info.siblings ?? [])
    .map((s) => s.rfilename)
    .filter((name) => name.endsWith(".litertlm"))
    .filter((name) => !VENDOR_FILENAME_BLOCKLIST.some((bad) => name.toLowerCase().includes(bad)));

  if (candidates.length === 0) {
    throw new Error(
      `no generic (non-vendor-specific) .litertlm file found in ${MODEL_REPO}'s file list ` +
        `(siblings: ${JSON.stringify((info.siblings ?? []).map((s) => s.rfilename))}). ` +
        `Set PIDROID_LOCAL_LLM_MODEL_FILENAME to pick one explicitly.`,
    );
  }
  // Shortest name first: the generic/default quantization is typically named
  // plainly (e.g. "Qwen3-0.6B.litertlm"), while variant builds tend to add
  // suffixes. Deterministic tie-break so repeated runs never flip-flop.
  candidates.sort((a, b) => a.length - b.length || a.localeCompare(b));
  return candidates[0];
}

/**
 * Ensures the real Qwen3-0.6B .litertlm model is cached at MODEL_CACHE_DIR,
 * verified by sha256. Fast path (already cached, sidecar meta present, hash
 * still matches) does zero network I/O — this is what keeps repeated
 * `npm run test:android` runs cheap once the cache is warm.
 *
 * Throws with a clear, actionable message if the model cannot be provisioned
 * (not cached and Hugging Face unreachable, or a corrupt/mismatched download).
 * Callers that want a non-fatal "best effort" (global-setup warming the
 * cache for the whole suite) must catch and log; local-llm.spec.ts's own
 * beforeAll lets it propagate so the failure is attributed to that spec.
 */
export async function ensureLocalLlmModelCached(): Promise<LocalLlmModelInfo> {
  const cachedMeta = await readMeta();
  if (cachedMeta) {
    const cachedPath = resolve(MODEL_CACHE_DIR, cachedMeta.filename);
    if (existsSync(cachedPath)) {
      const actual = await sha256File(cachedPath);
      if (actual === cachedMeta.sha256) {
        return { path: cachedPath, filename: cachedMeta.filename, sha256: actual };
      }
      console.warn(
        `[global-setup] cached model ${cachedPath} failed its sha256 check ` +
          `(expected ${cachedMeta.sha256}, got ${actual}) — re-downloading`,
      );
    }
  }

  let info: HfModelInfo;
  try {
    const res = await fetch(`https://huggingface.co/api/models/${MODEL_REPO}`, {
      signal: AbortSignal.timeout(20_000),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    info = (await res.json()) as HfModelInfo;
  } catch (err) {
    throw new Error(
      `local-llm model is not cached at ${MODEL_CACHE_DIR} and Hugging Face is unreachable ` +
        `from this machine (${String(err)}). Either run this once with network access to ` +
        `huggingface.co, or pre-populate the cache manually: download a .litertlm file from ` +
        `https://huggingface.co/${MODEL_REPO} into ${MODEL_CACHE_DIR}/<filename> and write ` +
        `${MODEL_META_PATH} as {"filename": "<filename>", "sha256": "<sha256 of that file>"}.`,
    );
  }

  const filename = pickModelFilename(info);
  const destPath = resolve(MODEL_CACHE_DIR, filename);
  await mkdir(MODEL_CACHE_DIR, { recursive: true });

  console.log(`[global-setup] downloading ${filename} from ${MODEL_REPO} (this can take a while)…`);
  await exec(
    "curl",
    [
      "-L",
      "--fail",
      "--retry",
      "2",
      "-o",
      destPath,
      `https://huggingface.co/${MODEL_REPO}/resolve/main/${filename}`,
    ],
    { maxBuffer: 32 * 1024 * 1024 },
  );

  const actualSha256 = await sha256File(destPath);
  const declaredSha256 = info.siblings?.find((s) => s.rfilename === filename)?.lfs?.sha256;
  if (declaredSha256 && declaredSha256 !== actualSha256) {
    throw new Error(
      `downloaded ${filename}'s sha256 (${actualSha256}) does not match Hugging Face's declared ` +
        `LFS sha256 (${declaredSha256}) — corrupted download, refusing to use it`,
    );
  }
  if (!declaredSha256) {
    console.warn(
      `[global-setup] Hugging Face's model API did not include an lfs.sha256 for ${filename}; ` +
        `pinning our own computed hash (${actualSha256}) as a trust-on-first-download baseline`,
    );
  }

  await writeMeta({ filename, sha256: actualSha256 });
  return { path: destPath, filename, sha256: actualSha256 };
}

/**
 * True only when this vitest invocation is either the full untargeted suite
 * (which includes local-llm.spec.ts) or explicitly targets local-llm.spec.ts.
 * Gates model provisioning so every other spec — and every machine without
 * the model cached — stays fast and unaffected, per the Task 5 brief.
 */
function shouldProvisionLocalLlmModel(): boolean {
  const specArgs = process.argv.filter((a) => a.endsWith(".spec.ts"));
  if (specArgs.length === 0) return true; // no file filter → full suite
  return specArgs.some((a) => a.includes("local-llm"));
}

/**
 * Pushes the cached model onto the device, at the path local-llm.spec.ts
 * passes to `loadModel`.
 *
 * Deliberately NOT called from setup() below. `pm clear` (clearAppData())
 * wipes the app's external app-specific directory
 * (`/storage/emulated/0/Android/data/<pkg>/...`, where this lands) the same
 * way it wipes app_data_dir on modern scoped-storage Android — see
 * extension-pin.spec.ts's `restartApp()` comment for the internal-storage
 * analogue of the same fact. Every spec in this suite, including
 * local-llm.spec.ts, calls clearAppData() in its own beforeAll, so a push
 * done once here in global setup would be silently undone before the first
 * test ever ran. Call this from local-llm.spec.ts's beforeAll, AFTER its
 * clearAppData().
 *
 * Tries a direct `adb push` first; on scoped-storage API levels that deny
 * shell writes under Android/data/<pkg>/ (the default is that they're
 * denied unless adbd is rooted), falls back to push-to-/data/local/tmp +
 * `adb shell run-as <pkg> cp`, which debug builds allow (per the brief).
 */
export async function pushModelToDevice(hostPath: string, filename: string): Promise<string> {
  const adb = adbBin();
  const devicePath = `${DEVICE_MODEL_DIR}/${filename}`;

  try {
    await exec(adb, ["push", hostPath, devicePath], { maxBuffer: 32 * 1024 * 1024 });
    return devicePath;
  } catch (directErr) {
    console.warn(
      `[global-setup] direct adb push to ${devicePath} failed (${String(directErr)}); ` +
        `falling back to push + run-as cp`,
    );
    const tmpPath = `/data/local/tmp/${filename}`;
    await exec(adb, ["push", hostPath, tmpPath], { maxBuffer: 32 * 1024 * 1024 });
    await exec(adb, ["shell", "run-as", APP_PACKAGE, "mkdir", "-p", DEVICE_MODEL_DIR]);
    await exec(adb, ["shell", "run-as", APP_PACKAGE, "cp", tmpPath, devicePath]);
    await exec(adb, ["shell", "rm", "-f", tmpPath]).catch(() => undefined);
    return devicePath;
  }
}

let viteProc: ReturnType<typeof spawn> | undefined;

async function waitForServer(url: string, timeoutMs = 30_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(1_000) });
      if (r.ok) return;
    } catch {
      // not up yet
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Vite dev server did not respond at ${url} within ${timeoutMs}ms`);
}

export async function setup(): Promise<void> {
  const adb = adbBin();

  // 0. Generate the file-downloader spec's 1 MB fixture once, before Vite
  //    starts (nothing depends on ordering relative to Vite here — it's a
  //    plain file on disk Vite will pick up on request regardless of when
  //    it was written).
  await ensureDownloadFixture();

  // 0b. Kick off the local-llm model cache warm-up (host-side only — see
  //     ensureLocalLlmModelCached()'s doc comment) in the background so it
  //     overlaps with Vite/adb/warm-up-boot below instead of adding to this
  //     function's critical path. Gated to local-llm.spec.ts runs (and full
  //     untargeted suite runs) so every other spec, and every machine
  //     without the model cached, is unaffected. Never allowed to fail the
  //     whole suite here: a network hiccup surfaces as local-llm.spec.ts's
  //     own beforeAll throwing a clearly-attributed error instead of taking
  //     down every other spec's chance to run.
  const localLlmWarmup = shouldProvisionLocalLlmModel()
    ? ensureLocalLlmModelCached().catch((err: unknown) => {
        console.warn(
          `[global-setup] local-llm model warm-up did not complete (${String(err)}) — ` +
            `local-llm.spec.ts will retry and fail with a clear message if it's still unavailable`,
        );
      })
    : Promise.resolve();

  // 1. Spawn `vite` directly (not via `npm run dev` which spawns under bash;
  //    we want fine-grained control over the lifetime). PIDROID_MOCK_LLM=1
  //    activates the llm-fetch swap; PIDROID_TEST_SEAM=1 exposes
  //    window.__pidroidTest for credential helpers. PIDROID_TEST_FIXTURES=1
  //    registers vite.config.ts's dev-server-only /test-fixtures/* endpoints
  //    (large deterministic body + same-origin redirect) that
  //    javascript-fetch.spec.ts's on-device streaming/abort/redirect specs
  //    fetch through the adb-reverse loopback below.
  viteProc = spawn("npx", ["vite", "--port", String(PORT), "--strictPort"], {
    cwd: process.cwd(),
    env: { ...process.env, PIDROID_MOCK_LLM: "1", PIDROID_TEST_SEAM: "1", PIDROID_TEST_FIXTURES: "1" },
    stdio: "ignore",
    detached: false,
  });

  // Register signal handlers so Vite is killed even on Ctrl-C or crash —
  // without this the process holds port 1420 and the next run dies with
  // --strictPort. Also remove the adb reverse mapping.
  const cleanup = () => {
    viteProc?.kill("SIGKILL");
    viteProc = undefined;
    void exec(adbBin(), ["reverse", "--remove", "tcp:1420"]).catch(() => {});
  };
  process.once("SIGINT", cleanup);
  process.once("SIGTERM", cleanup);
  process.once("exit", cleanup);

  await waitForServer(`http://localhost:${PORT}/`, 30_000);

  // 2. Make the host's Vite server reachable inside the emulator. `adb
  //    reverse` routes the emulator's outgoing connections to localhost:N
  //    back to the host's localhost:N.
  await exec(adb, ["reverse", "tcp:1420", "tcp:1420"]);

  // 3. Start with SYSTEM_ALERT_WINDOW denied so the first spec that runs
  //    (regardless of order) boots in in-process-worker mode. The
  //    foreground-service spec explicitly grants and revokes it for its own
  //    tests; all other specs need in-process mode for correct Pi RPC
  //    behaviour (the service relay does not yet support all Pi RPC
  //    commands end-to-end).
  await exec(adb, ["shell", "appops", "set", "app.pidroid", "SYSTEM_ALERT_WINDOW", "deny"]).catch(
    () => undefined,
  );

  // 4. Warm-up boot. Android dexopts freshly installed APKs (the app and, in
  //    CI, the just-installed WebView 148) in the background on first use; on
  //    a cold CI runner that I/O storm can keep the WebView's devtools socket
  //    from appearing for many minutes, burning per-test budgets one timeout
  //    at a time (nightly runs #66/#69 lost ~28 min of the suite to this
  //    before the emulator stabilised). Boot the app once with a generous
  //    budget OUTSIDE any test's timeout, then force-stop. On a warm machine
  //    the socket appears in a couple of seconds, so local runs barely notice.
  try {
    await startApp();
    await waitFor(
      0,
      async () => {
        try {
          await forwardWebViewCdp();
          return true;
        } catch {
          return undefined;
        }
      },
      { timeoutMs: 300_000, pollMs: 1_000, label: "warm-up boot CDP socket" },
    );
  } catch (err) {
    // Don't fail the whole suite from setup — the specs' own CDP retries
    // produce better-attributed failures if the emulator is truly broken.
    console.warn(`[global-setup] warm-up boot: ${String(err)} — continuing`);
  } finally {
    await removeAllForwards();
    await forceStopApp().catch(() => undefined);
  }

  // 5. Rejoin the background model warm-up kicked off in step 0b — by now it
  //    has had the whole of steps 1-4 to overlap with, so this rarely adds
  //    wall-clock time on a warm cache (no-op) and only blocks on step 4's
  //    budget when a real download is still in flight.
  await localLlmWarmup;
}

export async function teardown(): Promise<void> {
  if (viteProc) {
    viteProc.kill("SIGKILL");
    viteProc = undefined;
  }
  try {
    await exec(adbBin(), ["reverse", "--remove", "tcp:1420"]);
  } catch {
    // best effort
  }
}
