// Android emulator harness.
//
// What it does:
//   - Confirms an emulator/device is connected via `adb`.
//   - Installs an APK and starts the app's main activity.
//   - Forwards the WebView's CDP socket to a localhost port.
//   - Exposes evaluate / tap / screenshot helpers so specs read like
//     ordinary high-level UI tests.
//
// What it deliberately does NOT do:
//   - Boot the emulator. We assume an emulator is already running
//     (`emulator -avd Pixel_8`); CI uses reactivecircus/android-emulator-runner
//     to provide one. Tests fail fast if no device is attached.
//   - Build the APK. The caller passes the APK path; the npm script
//     `test:android` builds first.

import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { writeFile } from "node:fs/promises";
import { existsSync } from "node:fs";
import { resolve } from "node:path";
import WebSocket from "ws";

const exec = promisify(execFile);

const PACKAGE = "app.pidroid";
const ACTIVITY = "app.pidroid.MainActivity";

export function adbBin(): string {
  const fromEnv = process.env.ADB;
  if (fromEnv && existsSync(fromEnv)) return fromEnv;
  const fromSdk = resolve(
    process.env.ANDROID_HOME ?? `${process.env.HOME}/Android/Sdk`,
    "platform-tools/adb",
  );
  if (existsSync(fromSdk)) return fromSdk;
  // Fall back to PATH lookup.
  return "adb";
}

const adbPath = adbBin();
async function adb(...args: string[]): Promise<string> {
  const { stdout } = await exec(adbPath, args, { maxBuffer: 32 * 1024 * 1024 });
  return stdout;
}

/**
 * Runs an arbitrary `adb shell` command line and returns stdout. Exposed for
 * specs that need to stage or inspect files under the app's external files dir
 * (`getExternalFilesDir(null)` → `/storage/emulated/0/Android/data/<pkg>/…`).
 * adb retains read/write access to `Android/data/<pkg>/` even on scoped-storage
 * API levels, so this can create the kind of *untracked* leftover files that
 * `DownloadEngine.sweepOrphanedFiles` exists to reclaim — files with no
 * requestStore record, which a real download through the plugin can't produce.
 */
export async function adbShell(...args: string[]): Promise<string> {
  return adb("shell", ...args);
}

export async function listDevices(): Promise<string[]> {
  const out = await adb("devices");
  return out
    .split("\n")
    .slice(1)
    .map((l) => l.split("\t")[0]?.trim())
    .filter((s): s is string => !!s && s !== "");
}

export async function installApk(apkPath: string): Promise<void> {
  if (!existsSync(apkPath)) throw new Error(`APK not found at ${apkPath}`);
  // Reinstall (-r) and downgrade-allowed (-d) so test-runs don't fail on
  // version-code drift.
  await adb("install", "-r", "-d", apkPath);
}

export async function clearAppData(): Promise<void> {
  await adb("shell", "pm", "clear", PACKAGE);
}

export async function startApp(): Promise<void> {
  await adb("shell", "am", "start", "-n", `${PACKAGE}/${ACTIVITY}`);
}

export async function forceStopApp(): Promise<void> {
  await adb("shell", "am", "force-stop", PACKAGE);
}

/** Force-stops only the isolated `:downloader` process (Task-Manager-style
 * kill), leaving the main app process running — used to verify process
 * isolation actually works (a stuck download's process being killed must
 * NOT take down the main app). `am force-stop` kills the whole app/UID by
 * package name with no per-process granularity, and `am kill` (which DOES
 * target a specific process by its full process name, but only if it's
 * killable — i.e. not foreground) is unreliable for a bound service
 * process. The reliable mechanism: find the `:downloader` process's PID via
 * `ps` filtered on the process name, then `kill` it directly — this is what
 * actually reproduces a Task-Manager "Stop" tap. See
 * `docs/superpowers/specs/2026-08-06-uidt-download-engine-design.md`'s "Why
 * a separate process" for what this is meant to prove.
 *
 * The kill must go through `run-as PACKAGE`, not a bare `adb shell kill`: the
 * `:downloader` process runs under the app's uid, but `adb shell` runs as the
 * `shell` user (uid 2000), which lacks permission to signal another uid's
 * process — a bare `kill -9` fails with "Operation not permitted" on any
 * non-rooted device (the norm: `sdk_gphone`/Play-store emulator images and all
 * physical devices reject `adb root`). `run-as` re-enters the debuggable app's
 * own uid, from which killing the app's own process is permitted, so this works
 * regardless of root. */
export async function killDownloaderProcess(): Promise<void> {
  const psOutput = await adb("shell", "ps", "-A");
  const line = psOutput.split("\n").find((l) => l.includes(`${PACKAGE}:downloader`));
  if (!line) return; // not running — nothing to kill, treat as already-stopped
  const pid = line.trim().split(/\s+/)[1];
  await adb("shell", "run-as", PACKAGE, "kill", "-9", pid);
}

/** Toggles the emulator/device's Wi-Fi radio via `svc wifi` — used to force
 * a "metered-only" network state (mobile data left on, Wi-Fi off) for the
 * blocked_metered classification test. Requires the device to actually
 * have simulated cellular data available (the default AVD config does). */
export async function setWifiEnabled(enabled: boolean): Promise<void> {
  await adb("shell", "svc", "wifi", enabled ? "enable" : "disable");
}

/** Airplane mode toggle, for the blocked_no_network classification test —
 * the one network state that's reliably scriptable across any AVD
 * configuration without depending on simulated cellular radio specifics. */
export async function setAirplaneMode(enabled: boolean): Promise<void> {
  await adb("shell", "cmd", "connectivity", "airplane-mode", enabled ? "enable" : "disable");
}

/** Polls until the device's ACTIVE default network is metered (cellular
 * only, no unmetered Wi-Fi) — i.e. `DownloadEngine.currentMeteredAvailability()`
 * would return `METERED_ONLY`.
 *
 * `svc wifi disable` returns as soon as the radio command is queued, well
 * before the framework has actually torn down the Wi-Fi network and switched
 * the default route to cellular. A `blocked_metered` test that starts a
 * download in that window still sees an UNMETERED default network, so the
 * engine's pre-attempt check does NOT block it — and because the fixture is
 * served over the `adb reverse` loopback (which transfers regardless of the
 * Wi-Fi/cellular default), the download then COMPLETES instead of blocking,
 * producing a flaky `reachedBlocked === false` / empty-`listDownloads()`
 * failure. Await this after `setWifiEnabled(false)` so the metered-only state
 * is settled before the download starts. */
export async function waitForMeteredOnly(timeoutMs = 20_000): Promise<void> {
  await waitFor(
    0,
    async () => {
      const out = await adb("shell", "dumpsys", "connectivity");
      const idMatch = out.match(/Active default network:\s*(\d+)/);
      if (!idMatch) return undefined;
      // Find the NetworkAgentInfo block for the active default network and
      // read its capabilities. Metered-only == that network is NOT unmetered.
      const block = out.match(
        new RegExp(`NetworkAgentInfo\\{network\\{${idMatch[1]}\\}[\\s\\S]*?nc\\{\\[([^\\]]*)\\]`),
      );
      if (!block) return undefined;
      return block[1].includes("NOT_METERED") ? undefined : true;
    },
    { timeoutMs, pollMs: 500, label: "metered-only default network" },
  );
}

/** Polls until the device has NO active default network — i.e.
 * `DownloadEngine.currentMeteredAvailability()` (ConnectivityManager.activeNetwork)
 * returns `NO_NETWORK`.
 *
 * The airplane-mode analogue of {@link waitForMeteredOnly}, and required for
 * the same reason: `cmd connectivity airplane-mode enable` returns before the
 * framework has torn down the active network, and the fixture transfers over
 * the `adb reverse` loopback regardless of airplane mode, so a download started
 * too soon COMPLETES instead of being classified `blocked_no_network`. Await
 * this after `setAirplaneMode(true)` so the no-network state is settled first. */
export async function waitForNoNetwork(timeoutMs = 20_000): Promise<void> {
  await waitFor(
    0,
    async () => {
      const out = await adb("shell", "dumpsys", "connectivity");
      // A numeric "Active default network: <id>" means a network is still up;
      // once it's gone (airplane mode settled) the line has no id.
      return /Active default network:\s*\d+/.test(out) ? undefined : true;
    },
    { timeoutMs, pollMs: 500, label: "no active network" },
  );
}

/** Grants or revokes POST_NOTIFICATIONS directly via `pm` — bypasses the
 * real runtime dialog (unlike SYSTEM_ALERT_WINDOW's `appops`, this is an
 * ordinary "dangerous" permission `pm grant`/`pm revoke` can set directly),
 * standing in for "the user tapped Allow/Deny" without having to drive the
 * system dialog's UI. */
export async function setNotificationPermission(granted: boolean): Promise<void> {
  await adb("shell", "pm", granted ? "grant" : "revoke", PACKAGE, "android.permission.POST_NOTIFICATIONS");
}

/** Reads the CURRENT grant state straight from `dumpsys package`'s runtime
 * permissions section — the same source of truth
 * `ContextCompat.checkSelfPermission` reads from inside the app. */
export async function isNotificationPermissionGranted(): Promise<boolean> {
  const out = await adb("shell", "dumpsys", "package", PACKAGE);
  const match = out.match(/android\.permission\.POST_NOTIFICATIONS:\s*granted=(true|false)/);
  return match?.[1] === "true";
}

/** True if a currently-active status-bar notification's dump contains
 * [matchText] — used to prove a notification the app posted is actually
 * VISIBLE to the user, not just that the underlying job/service ran. This
 * is the one thing `dumpsys package`'s permission-grant state can't tell
 * you: a granted permission plus a running job/service is necessary but
 * not sufficient proof the notification itself displayed. `--noredact`
 * keeps notification text un-redacted in the dump; without it, title/text
 * content can come back as "***" on some Android versions. */
export async function hasVisibleNotification(matchText: string): Promise<boolean> {
  const out = await adb("shell", "dumpsys", "notification", "--noredact");
  return out.includes(matchText);
}

/**
 * Best-effort probe for whether the system's own permission-request dialog
 * (PermissionController's GrantPermissionsActivity) is CURRENTLY foreground
 * — proves a runtime `requestPermissions` call genuinely fired, not just
 * that the permission ended up granted some other way (e.g. a stale `pm
 * grant` from an earlier test). `dumpsys window`'s exact format is not part
 * of any stable public API and can vary across Android/OEM builds, so
 * callers must treat a `false` here as inconclusive, not as proof the
 * dialog didn't appear — see this file's `hasVisibleNotification` for the
 * assertions that don't carry that caveat.
 */
export async function isPermissionDialogForeground(): Promise<boolean> {
  const out = await adb("shell", "dumpsys", "window");
  return /mCurrentFocus.*PermissionController/i.test(out) || /mCurrentFocus.*GrantPermissionsActivity/i.test(out);
}

// ---------------------------------------------------------------------------
// UI Automator dump-based interaction helpers (Task 8 of
// docs/superpowers/plans/2026-08-08-download-notification-actions.md).
//
// Everything above this point can only *observe* system UI (dumpsys).
// These helpers can additionally *drive* it: pull the current UI hierarchy
// via `adb shell uiautomator dump`, parse it well enough to find a node by
// its `text`/`resource-id` attribute, and tap that node's center via the
// existing `deviceTap`. This is the ONLY way this suite can prove a real
// tap on a notification's Pause/Resume/Cancel action button actually
// reaches `DownloadActionReceiver` -> `DownloadEngine` (see that
// receiver's own doc comment for the PendingIntent/action-string scheme)
// -- Robolectric cannot attest to a real tap, and Playwright/CDP cannot
// reach outside the WebView into the system notification shade at all.
//
// Deliberately NOT using androidx.test.uiautomator or Espresso (would mean
// standing up a parallel androidTest/connectedAndroidTest source set for no
// capability this plain `uiautomator dump` CLI approach doesn't already
// give us more cheaply) -- see the plan doc's "Tests" section for the full
// rationale.
//
// IMPORTANT (disclosed limitation): every selector/resource-id/format
// assumption below was written from reading DownloadEngine.kt's literal
// `Notification.Action` label strings ("Pause"/"Resume"/"Cancel" -- see
// `actionsFor`/`notificationAction`) and from well-known AOSP
// PermissionController resource-id conventions, NOT from an actual
// `uiautomator dump` captured on a running emulator -- this sandbox has no
// `/dev/kvm` and cannot boot one (see AGENTS.md). If a real device run
// finds a selector wrong, fix it here; the parsing/tap plumbing itself
// (parseUiAutomatorNodes, bounds math, deviceTap) does not depend on the
// specific strings/ids being right.

/** Device-side path uiautomator dumps its XML to. Arbitrary, just needs to
 * be somewhere `adb shell cat` can read back (external storage is normally
 * writable by `uiautomator`, which runs as `shell`). */
const UI_DUMP_DEVICE_PATH = "/sdcard/pidroid-uiautomator-dump.xml";

/**
 * Dumps the current UI hierarchy (whatever's on screen right now -- the
 * launcher, this app, the notification shade, a system dialog, ...) as
 * uiautomator's XML.
 *
 * Uses the well-established two-step "dump to a file on the device, then
 * `cat` it back" form rather than `uiautomator dump /dev/tty` (which some
 * docs claim streams XML straight to stdout): piping through a `/dev/tty`
 * redirect on the device side, THEN through adb's own stdout framing, has a
 * real risk of truncation/corruption, and its availability isn't
 * guaranteed across API levels/OEM images. Not verified against a real
 * device from this sandbox (no KVM -- see AGENTS.md); if this needs
 * revisiting, try `adb shell uiautomator dump /dev/tty` directly on a real
 * AVD and compare output before switching.
 */
export async function dumpUiHierarchyXml(): Promise<string> {
  await adb("shell", "uiautomator", "dump", UI_DUMP_DEVICE_PATH);
  return adb("shell", "cat", UI_DUMP_DEVICE_PATH);
}

export interface UiNode {
  text: string;
  resourceId: string;
  className: string;
  packageName: string;
  contentDesc: string;
  clickable: boolean;
  enabled: boolean;
  bounds: string;
}

/**
 * Minimal, dependency-free parse of uiautomator's dump XML: extracts every
 * `<node ...>` opening tag's attributes, regardless of whether that
 * particular tag is self-closed (`<node .../>`, the common case for leaf
 * nodes) or has children (`<node ...>...</node>`, for containers) -- we
 * only ever need a flat list of nodes with their own attributes (not the
 * tree/parent-child structure), so a single non-greedy tag-attribute regex
 * is enough and avoids pulling in an XML parsing dependency for one CLI
 * output's worth of well-formed, attribute-only-content XML.
 */
export function parseUiAutomatorNodes(xml: string): UiNode[] {
  const nodes: UiNode[] = [];
  const nodeTagRe = /<node\b([^>]*)>/g;
  const attrRe = /([\w-]+)="([^"]*)"/g;
  let tagMatch: RegExpExecArray | null;
  while ((tagMatch = nodeTagRe.exec(xml)) !== null) {
    const attrs: Record<string, string> = {};
    let attrMatch: RegExpExecArray | null;
    attrRe.lastIndex = 0;
    while ((attrMatch = attrRe.exec(tagMatch[1])) !== null) {
      attrs[attrMatch[1]] = attrMatch[2];
    }
    nodes.push({
      text: attrs["text"] ?? "",
      resourceId: attrs["resource-id"] ?? "",
      className: attrs["class"] ?? "",
      packageName: attrs["package"] ?? "",
      contentDesc: attrs["content-desc"] ?? "",
      clickable: attrs["clickable"] === "true",
      enabled: attrs["enabled"] === "true",
      bounds: attrs["bounds"] ?? "",
    });
  }
  return nodes;
}

/** Parses uiautomator's `bounds="[x1,y1][x2,y2]"` attribute format. */
export function parseUiBounds(bounds: string): { x1: number; y1: number; x2: number; y2: number } | null {
  const m = bounds.match(/\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]/);
  if (!m) return null;
  return { x1: Number(m[1]), y1: Number(m[2]), x2: Number(m[3]), y2: Number(m[4]) };
}

/** Center point of a `bounds` attribute, in device screen coordinates --
 * what `deviceTap` expects. */
export function centerOfUiBounds(bounds: string): { x: number; y: number } | null {
  const b = parseUiBounds(bounds);
  if (!b) return null;
  return { x: Math.round((b.x1 + b.x2) / 2), y: Math.round((b.y1 + b.y2) / 2) };
}

/**
 * Pulls down the notification shade so its contents (including
 * per-notification action buttons, which are NOT part of the collapsed
 * status-bar view) become part of the UI hierarchy `dumpUiHierarchyXml`
 * can see.
 *
 * `cmd statusbar expand-notifications` is the modern (API 26+/Nougat+)
 * shortcut; `service call statusbar 1` is the older raw-Binder-transaction
 * fallback some pre-`cmd`-dispatch images still need. This project's AVDs
 * are all well above API 26 (see scripts/android-versions.env), so the
 * fallback is not expected to ever fire in practice -- kept defensively
 * rather than assumed unnecessary, since this sandbox cannot verify either
 * command against a real device.
 */
export async function expandNotificationShade(): Promise<void> {
  try {
    await adb("shell", "cmd", "statusbar", "expand-notifications");
  } catch {
    await adb("shell", "service", "call", "statusbar", "1");
  }
}

/** Counterpart to {@link expandNotificationShade} -- collapses the shade
 * back down, so it doesn't linger over the WebView for whatever the next
 * `evaluateInTarget`/screenshot call does. Best-effort: a failure here
 * doesn't invalidate whatever assertion already happened. */
export async function collapseNotificationShade(): Promise<void> {
  try {
    await adb("shell", "cmd", "statusbar", "collapse");
  } catch {
    await adb("shell", "service", "call", "statusbar", "2").catch(() => undefined);
  }
}

/**
 * Finds a clickable node whose `text` attribute exactly matches a
 * `Notification.Action` label. The three labels this suite taps
 * ("Pause"/"Resume"/"Cancel") are the literal strings
 * `DownloadEngine.kt`'s `actionsFor`/`notificationAction` set -- see that
 * file for the source of truth if this ever needs updating.
 *
 * Falls back to a non-clickable exact-text match (still returns it) so a
 * caller gets a clearer "found the label but it's not clickable" signal
 * rather than silently trying a different node -- action button text nodes
 * are expected to be clickable themselves on stock Android notification
 * layouts, but this hasn't been verified against a real dump from this
 * sandbox (no KVM).
 */
export async function findNotificationActionNode(label: string): Promise<UiNode | undefined> {
  const xml = await dumpUiHierarchyXml();
  const nodes = parseUiAutomatorNodes(xml);
  return nodes.find((n) => n.text === label && n.clickable) ?? nodes.find((n) => n.text === label);
}

/**
 * Expands one still-collapsed notification/group in the shade, if any, and
 * returns whether it tapped something.
 *
 * A notification's action buttons (Pause/Resume/Cancel) only render when it is
 * EXPANDED. Once an app has more than one notification the shade stacks/
 * auto-groups them collapsed, hiding those buttons — so a download notification
 * sitting next to the foreground-service notification (or a prior download's)
 * shows only its title/progress, not its actions. Android's expand affordance
 * is a node with resource-id `.../expand_button` whose contentDesc is "Expand"
 * while collapsed (and "Collapse" once open); tapping it opens that
 * notification (or, for a group summary, the group — whose children may then
 * need expanding in turn, hence the caller loops). Only ever taps an "Expand"
 * one, never a "Collapse", so this can't close a notification it already
 * opened.
 */
async function expandOneCollapsedNotification(): Promise<boolean> {
  const nodes = parseUiAutomatorNodes(await dumpUiHierarchyXml());
  const collapsed = nodes.find(
    (n) => n.resourceId.endsWith(":id/expand_button") && n.clickable && n.contentDesc === "Expand",
  );
  if (!collapsed) return false;
  const center = centerOfUiBounds(collapsed.bounds);
  if (!center) return false;
  await deviceTap(center.x, center.y);
  return true;
}

/**
 * Expands the notification shade, finds the node for `label`
 * ("Pause"/"Resume"/"Cancel"), and taps its center -- polling/re-expanding
 * up to `timeoutMs` since the shade's contents can take a moment to render
 * after `expandNotificationShade` returns (or the target notification may
 * not have posted/refreshed yet). Returns whether a tap was actually
 * delivered; callers should treat `false` as a hard test failure (there is
 * no legitimate reason the action button wouldn't eventually appear once
 * the underlying notification is up) -- see this file's canary-style
 * pattern elsewhere (`hasVisibleNotification`) for the same philosophy:
 * this helper doesn't paper over a miss, it reports one.
 *
 * If MULTIPLE notifications with the same label are visible at once (e.g.
 * two downloads both showing "Pause"), this taps whichever node
 * `parseUiAutomatorNodes` returns first -- callers are responsible for only
 * calling this when exactly one download's notification carries the label
 * being tapped (see download-notification-actions.spec.ts's test
 * ordering).
 */
export async function tapNotificationAction(
  label: "Pause" | "Resume" | "Cancel",
  opts?: { timeoutMs?: number },
): Promise<boolean> {
  const timeoutMs = opts?.timeoutMs ?? 15_000;
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    await expandNotificationShade();
    let node = await findNotificationActionNode(label);
    // The action buttons only render on an EXPANDED notification; the shade
    // collapses them once the app has more than one notification (see
    // expandOneCollapsedNotification). Expand collapsed notifications/groups
    // one at a time — expanding a group can reveal further-collapsed children —
    // and look again after each, up to a few levels.
    for (let i = 0; i < 4 && !node; i++) {
      if (!(await expandOneCollapsedNotification())) break;
      await new Promise((r) => setTimeout(r, 400));
      node = await findNotificationActionNode(label);
    }
    if (node) {
      const center = centerOfUiBounds(node.bounds);
      if (center) {
        await deviceTap(center.x, center.y);
        return true;
      }
    }
    await new Promise((r) => setTimeout(r, 500));
  }
  return false;
}

/**
 * Best-guess resource-ids for `PermissionController`'s
 * `GrantPermissionsActivity` Allow/Deny buttons, used by
 * {@link findPermissionDialogNode} below. `com.android.permissioncontroller`
 * is the modern (API 29+) package; `com.android.packageinstaller` is kept
 * as a fallback for older AOSP images that host the same activity under
 * the legacy package name. NOT verified against a real device from this
 * sandbox (no KVM) -- if these turn out wrong on the real AVD,
 * `findPermissionDialogNode`'s text-based fallback (below) is the second,
 * independent signal to fall back on, and both should be corrected
 * together once verified.
 */
const PERMISSION_ALLOW_RESOURCE_IDS = [
  "com.android.permissioncontroller:id/permission_allow_button",
  "com.android.permissioncontroller:id/permission_allow_foreground_only_button",
  "com.android.permissioncontroller:id/permission_allow_one_time_button",
  "com.android.packageinstaller:id/permission_allow_button",
];
const PERMISSION_DENY_RESOURCE_IDS = [
  "com.android.permissioncontroller:id/permission_deny_button",
  "com.android.permissioncontroller:id/permission_deny_and_dont_ask_again_button",
  "com.android.packageinstaller:id/permission_deny_button",
];

/**
 * Finds the real Allow/Deny button node on `PermissionController`'s
 * runtime permission dialog, by resource-id first (see the two ID lists
 * above), falling back to an exact-text match ("Allow"/"Deny"/"Don't
 * allow", case-insensitive) if none of the guessed ids hit -- a second,
 * independent signal so a wrong resource-id guess doesn't silently make
 * this function useless. Hardens {@link isPermissionDialogForeground}'s
 * existing `dumpsys window` regex probe (which can only ever say "some
 * PermissionController-ish window has focus", not "here is the actual
 * button, drive a real tap through it") -- kept alongside it, not
 * replacing it, since the old probe has zero uiautomator dependency and
 * stays useful as a first-pass, string-format-agnostic check.
 */
export async function findPermissionDialogNode(kind: "allow" | "deny"): Promise<UiNode | undefined> {
  const xml = await dumpUiHierarchyXml();
  const nodes = parseUiAutomatorNodes(xml);
  const ids = kind === "allow" ? PERMISSION_ALLOW_RESOURCE_IDS : PERMISSION_DENY_RESOURCE_IDS;
  const byId = nodes.find((n) => ids.includes(n.resourceId));
  if (byId) return byId;
  const textRe = kind === "allow" ? /^allow( only while using the app| once)?$/i : /^(deny|don.?t allow)$/i;
  return nodes.find((n) => n.clickable && textRe.test(n.text.trim()));
}

/** uiautomator-based alternative to {@link isPermissionDialogForeground} --
 * confirms the dialog is foreground by actually finding a real Allow/Deny
 * button in the current hierarchy, not by regex-matching a window-manager
 * dump whose format isn't part of any stable API (see that function's own
 * caveat). Still best-effort in the sense that the resource-id guesses
 * above are unverified -- see their own doc comment. */
export async function isPermissionDialogForegroundViaUiAutomator(): Promise<boolean> {
  return (
    (await findPermissionDialogNode("allow")) !== undefined || (await findPermissionDialogNode("deny")) !== undefined
  );
}

/** Finds and taps the real Allow/Deny button -- drives an actual tap
 * through the system permission dialog instead of only detecting it (the
 * plan's "bonus" ask). Returns whether a tap was delivered. */
export async function tapPermissionDialogButton(kind: "allow" | "deny"): Promise<boolean> {
  const node = await findPermissionDialogNode(kind);
  if (!node) return false;
  const center = centerOfUiBounds(node.bounds);
  if (!center) return false;
  await deviceTap(center.x, center.y);
  return true;
}

export async function clearLogcat(): Promise<void> {
  await adb("logcat", "-c");
}

export async function dumpLogcat(): Promise<string> {
  return adb("logcat", "-d");
}

/**
 * Best-effort snapshot of why the `:downloader` process is or isn't running,
 * for failure messages when a command keeps rejecting "download engine
 * service is not bound" after `killDownloaderProcess()`. Distinguishes "the
 * system never restarted the service" (empty `ps`, a restart delay in the
 * `dumpsys` ServiceRecord, or ActivityManager "Scheduling restart" lines)
 * from "it restarted but the plugin never rebound" (process present, no
 * connection in `dumpsys`). Never throws — a diagnostics failure must not
 * mask the real assertion.
 */
export async function downloaderDiagnostics(): Promise<string> {
  const section = async (title: string, fn: () => Promise<string>): Promise<string> => {
    try {
      return `--- ${title} ---\n${(await fn()).trim()}`;
    } catch (e) {
      return `--- ${title} (failed: ${String((e as Error)?.message ?? e)}) ---`;
    }
  };
  const tail = (text: string, maxLines: number) => text.split("\n").slice(-maxLines).join("\n");
  const parts = [
    await section("ps -A | downloader", async () =>
      (await adb("shell", "ps", "-A")).split("\n").filter((l) => l.includes(`${PACKAGE}:downloader`)).join("\n") ||
      "(no :downloader process)",
    ),
    await section(`dumpsys activity services ${PACKAGE}`, async () =>
      tail(await adb("shell", "dumpsys", "activity", "services", PACKAGE), 80),
    ),
    await section("logcat (downloader / service restart lines)", async () =>
      tail(
        (await dumpLogcat())
          .split("\n")
          .filter((l) => /downloader|DownloaderPlugin|DownloadEngine|Scheduling restart|Process .* has died|restart/i.test(l))
          .join("\n"),
        60,
      ),
    ),
  ];
  return parts.join("\n");
}

/**
 * Pull the WebView CDP unix socket, forward to localhost, return port.
 *
 * Picks the highest-PID socket so cross-restart suites don't grab a stale
 * one left over from the previous run. Also tears down our prior tcp
 * forwards on the way in to avoid accumulating mappings.
 */
export async function forwardWebViewCdp(): Promise<number> {
  // Remove any stale tcp forwards from previous calls so we don't accumulate
  // adb forward entries over a full suite run (each call picks a new random
  // port, and retries can call this multiple times). fileParallelism:false
  // guarantees this function is never called concurrently, so removeAllForwards
  // is safe here.
  await removeAllForwards();

  // /proc/net/unix lists all listening unix sockets; the WebView's is named
  // like @webview_devtools_remote_<pid>.
  const unixList = await adb("shell", "cat", "/proc/net/unix");
  const pids = [...unixList.matchAll(/@webview_devtools_remote_(\d+)/g)]
    .map((m) => Number(m[1]))
    .sort((a, b) => b - a);
  if (pids.length === 0) {
    throw new Error("WebView devtools socket not found — is the app launched?");
  }

  // Phase 6 Task 5b introduced a second WebView (AgentService's hidden WebView).
  // Both WebViews expose devtools sockets on debug builds (Android enables
  // WebView remote debugging for all WebViews when the app is debuggable).
  //
  // We must connect to the MAIN app WebView, not the service WebView, because:
  //   - window.__pidroidTest is only set in the main WebView.
  //   - CDP evaluations in the service WebView context would give wrong results.
  //
  // Identification:
  //   - Service WebView: serves agent-only.html from
  //     https://appassets.androidplatform.net/agent-only.html
  //   - Main app WebView (release): serves from http://tauri.localhost/
  //   - Main app WebView (debug/test): serves from http://localhost:1420/
  //     (Vite dev server, reached via `adb reverse tcp:1420 tcp:1420`)
  //
  // Strategy: forward each devtools socket, fetch /json/list, and return the
  // port whose page target is NOT served from appassets.androidplatform.net
  // (i.e. NOT the service WebView). Fall back to any socket with a page if
  // the service WebView is the only one found (shouldn't happen in normal tests).

  let fallbackPort: number | undefined;

  for (const pid of pids) {
    const socketName = `webview_devtools_remote_${pid}`;
    const port = 9000 + Math.floor(Math.random() * 1000);
    try {
      await adb("forward", `tcp:${port}`, `localabstract:${socketName}`);
      // 5 s, not 2 s: on a memory-stressed CI emulator (fresh app boot + GC +
      // sandboxed renderer competing for CPU) the /json/list response can
      // take several seconds. With a 2 s abort every poll failed for the full
      // 30 s CDP window even though the devtools socket existed (run #64).
      const r = await fetch(`http://localhost:${port}/json/list`, {
        signal: AbortSignal.timeout(5_000),
      });
      const list = (await r.json()) as CdpTarget[];
      if (!Array.isArray(list)) {
        await adb("forward", "--remove", `tcp:${port}`).catch(() => undefined);
        continue;
      }
      const hasPage = list.some((t) => t.type === "page");
      if (!hasPage) {
        await adb("forward", "--remove", `tcp:${port}`).catch(() => undefined);
        continue;
      }
      // Prefer the socket that does NOT serve from appassets.androidplatform.net
      // (that's the service WebView). The main app WebView serves from either
      // tauri.localhost (release) or localhost:1420 (debug/test with Vite dev server).
      const isMainAppWebView = list.some(
        (t) =>
          t.type === "page" &&
          !(t.url?.includes("appassets.androidplatform.net") ?? false),
      );
      if (isMainAppWebView) {
        return port;
      }
      // All pages are from appassets (service WebView) — keep as fallback.
      if (fallbackPort === undefined) {
        fallbackPort = port;
      } else {
        await adb("forward", "--remove", `tcp:${port}`).catch(() => undefined);
      }
    } catch {
      await adb("forward", "--remove", `tcp:${port}`).catch(() => undefined);
    }
  }

  if (fallbackPort !== undefined) {
    return fallbackPort;
  }
  throw new Error("No WebView devtools socket served a /json/list");
}

export async function removeAllForwards(): Promise<void> {
  await adb("forward", "--remove-all").catch(() => undefined);
}

/**
 * Wait for the app's WebView CDP socket to appear after startApp().
 *
 * On slow CI emulators the WebView occasionally never exposes its devtools
 * socket within the first window (nightly runs failed with
 * "waitFor(WebView CDP socket (initial)) timed out after 30000ms"). When that
 * happens, log a filtered logcat tail for diagnosis, force-stop and relaunch
 * the app once, and wait a second time before giving up.
 *
 * App data is deliberately NOT cleared on the relaunch: callers decide
 * whether a boot starts from clean data (some specs intentionally preserve
 * it across boots), and a launch that never exposed a CDP socket has not
 * gotten far enough to leave meaningful state behind.
 *
 * No port is returned — the WebView process can restart during the boot
 * sequence, leaving any forward set up here stale. Callers must re-run
 * forwardWebViewCdp() once their boot marker confirms readiness.
 */
export async function awaitInitialCdpSocket(options?: { timeoutMs?: number }): Promise<void> {
  const timeoutMs = options?.timeoutMs ?? 30_000;
  const attempt = (label: string) =>
    waitFor(
      0,
      async () => {
        try {
          await forwardWebViewCdp();
          return true;
        } catch {
          return undefined;
        }
      },
      { timeoutMs, pollMs: 500, label },
    );
  try {
    await attempt("WebView CDP socket (initial)");
    return;
  } catch (err) {
    console.warn(`[emulator] ${String(err)} — relaunching app once. Logcat tail:`);
    console.warn(await logcatTailForDiagnostics());
    await forceStopApp();
    await startApp();
  }
  await attempt("WebView CDP socket (after relaunch)");
}

/** Crash- and app-related logcat tail, for diagnosing boot failures. */
async function logcatTailForDiagnostics(maxLines = 100): Promise<string> {
  const log = await dumpLogcat().catch((e) => `dumpLogcat failed: ${String(e)}`);
  const relevant = log
    .split("\n")
    .filter((l) => /pidroid|Tauri|AndroidRuntime|FATAL|chromium|cr_/.test(l));
  return relevant.slice(-maxLines).join("\n");
}

export interface CdpTarget {
  id: string;
  type: "page" | "worker";
  title: string;
  url: string;
  webSocketDebuggerUrl: string;
}

export async function listCdpTargets(port: number): Promise<CdpTarget[]> {
  const res = await fetch(`http://localhost:${port}/json/list`);
  return (await res.json()) as CdpTarget[];
}

/**
 * Open a CDP WebSocket session and let the caller issue multiple methods
 * sharing state (e.g. Runtime.enable before Runtime.evaluate). Closes
 * the socket when the caller's function returns.
 */
export async function withCdpSession<T>(
  target: CdpTarget,
  fn: (call: (method: string, params?: Record<string, unknown>) => Promise<unknown>) => Promise<T>,
): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const ws = new WebSocket(target.webSocketDebuggerUrl);
    const pending = new Map<
      number,
      { resolve: (v: unknown) => void; reject: (e: Error) => void }
    >();
    let nextId = 1;
    const call = (method: string, params?: Record<string, unknown>): Promise<unknown> =>
      new Promise((res, rej) => {
        const id = nextId++;
        pending.set(id, { resolve: res, reject: rej });
        ws.send(JSON.stringify({ id, method, params: params ?? {} }));
      });
    ws.on("message", (data) => {
      const msg = JSON.parse(data.toString()) as {
        id?: number;
        result?: unknown;
        error?: { message: string };
      };
      if (msg.id == null) return;
      const entry = pending.get(msg.id);
      if (!entry) return;
      pending.delete(msg.id);
      if (msg.error) entry.reject(new Error(msg.error.message));
      else entry.resolve(msg.result);
    });
    ws.on("open", () => {
      fn(call).then(
        (v) => {
          ws.close();
          resolve(v);
        },
        (e) => {
          ws.close();
          reject(e);
        },
      );
    });
    ws.on("error", reject);
  });
}

/**
 * True for the transient CDP connection failures worth re-forwarding + retrying:
 * the forwarded tcp port dropping (`ECONNREFUSED`), the CDP socket closing
 * mid-request (`other side closed` / `UND_ERR_SOCKET`, `ECONNRESET`), etc.
 *
 * Crucially it walks the whole error chain: an undici `fetch` failure surfaces
 * as `TypeError: fetch failed` whose real code is nested in `err.cause` (often
 * an `AggregateError` whose `.errors[]` each carry the `ECONNREFUSED`). Matching
 * only the top-level `.message` (as this used to) missed every one of those, so
 * the retry never fired for the flaky post-relaunch reconnects.
 */
function isTransientCdpError(err: unknown): boolean {
  const CODES = ["ECONNREFUSED", "ECONNRESET", "ETIMEDOUT", "EPIPE", "UND_ERR_SOCKET"];
  const MESSAGES = ["ECONNREFUSED", "ECONNRESET", "other side closed", "socket hang up"];
  const seen = new Set<unknown>();
  const visit = (e: unknown): boolean => {
    if (e == null || typeof e !== "object" || seen.has(e)) return false;
    seen.add(e);
    const anyE = e as { code?: unknown; message?: unknown; cause?: unknown; errors?: unknown };
    if (typeof anyE.code === "string" && CODES.includes(anyE.code)) return true;
    if (typeof anyE.message === "string" && MESSAGES.some((m) => (anyE.message as string).includes(m)))
      return true;
    if (Array.isArray(anyE.errors) && anyE.errors.some(visit)) return true;
    return visit(anyE.cause);
  };
  return visit(err);
}

/** Evaluate JS in either the page (main thread) or worker target.
 *
 * When Phase 6 Task 5b is active, the app process hosts TWO WebViews:
 *   - Main app WebView: tauri.localhost (release) or localhost:1420 (debug/test)
 *   - Service WebView: appassets.androidplatform.net/agent-only.html
 *
 * Both share the same Chrome renderer process and therefore the same CDP devtools
 * socket. The `/json/list` response lists both page targets. We must connect to
 * the MAIN app WebView (the one NOT serving from appassets.androidplatform.net)
 * so that `window.__pidroidTest` and the tab bar are accessible.
 *
 * Retries on transient CDP connection failures (see isTransientCdpError:
 * ECONNREFUSED, a socket closing mid-request, etc.) by re-running
 * forwardWebViewCdp to obtain a fresh port mapping. WebView 148 on cold/loaded
 * emulators can drop the forwarded port or reset the CDP socket briefly after
 * an app boot or relaunch. Backoff: 1s → 2s → 4s (3 retries, max 4 attempts).
 */
export async function evaluateInTarget(
  port: number,
  targetType: "page" | "worker",
  expression: string,
  opts?: { userGesture?: boolean },
): Promise<unknown> {
  const MAX_ATTEMPTS = 4;
  let currentPort = port;
  let lastError: unknown;

  for (let attempt = 0; attempt < MAX_ATTEMPTS; attempt++) {
    try {
      const targets = await listCdpTargets(currentPort);
      let target: CdpTarget | undefined;
      if (targetType === "page") {
        // Prefer the main app WebView page (NOT the service WebView's agent-only.html).
        // Both pages appear in the same /json/list when both WebViews are in the same process.
        target =
          targets.find(
            (t) =>
              t.type === "page" &&
              !(t.url?.includes("appassets.androidplatform.net") ?? false),
          ) ?? targets.find((t) => t.type === "page");
      } else {
        target = targets.find((t) => t.type === targetType);
      }
      if (!target) throw new Error(`No CDP target of type ${targetType}`);
      return await withCdpSession(target, async (call) => {
        await call("Runtime.enable");
        const r = (await call("Runtime.evaluate", {
          expression,
          returnByValue: true,
          awaitPromise: true,
          userGesture: opts?.userGesture ?? false,
        })) as {
          result: { type: string; value?: unknown; description?: string };
          exceptionDetails?: {
            text?: string;
            exception?: { description?: string; value?: unknown };
          };
        };
        // A thrown promise rejection inside an awaitPromise:true eval surfaces
        // as exceptionDetails — we want this to bubble up so tests fail loudly
        // rather than silently asserting on `undefined`.
        if (r.exceptionDetails) {
          const desc =
            r.exceptionDetails.exception?.description ??
            (r.exceptionDetails.exception?.value as string | undefined) ??
            r.exceptionDetails.text ??
            "unknown CDP exception";
          throw new Error(`evaluateInTarget exception: ${desc}`);
        }
        if (r.result.type === "undefined") return undefined;
        // Use `value` when present (including when it's null or false).
        // Fall back to `description` only when `value` is absent (undefined).
        // Note: `??` would convert null → description (wrong); use explicit check.
        return "value" in r.result ? r.result.value : r.result.description;
      });
    } catch (err) {
      lastError = err;
      const transient = isTransientCdpError(err);

      if (!transient || attempt === MAX_ATTEMPTS - 1) {
        // Non-retryable error, or retries exhausted — fail immediately.
        throw err;
      }

      const backoffMs = 1_000 * Math.pow(2, attempt); // 1s, 2s, 4s
      console.warn(
        `[evaluateInTarget] transient CDP error on port ${currentPort} (attempt ${attempt + 1}/${MAX_ATTEMPTS}): ` +
          `${err instanceof Error ? err.message : String(err)} — re-forwarding CDP and retrying in ${backoffMs}ms…`,
      );
      await new Promise((r) => setTimeout(r, backoffMs));

      // Re-run forwardWebViewCdp to obtain a fresh port mapping.
      try {
        currentPort = await forwardWebViewCdp();
      } catch (fwdErr) {
        throw new Error(
          `evaluateInTarget: CDP reconnect failed after ECONNREFUSED on port ${currentPort}: ${String(fwdErr)}`,
        );
      }
    }
  }

  // Should be unreachable, but TypeScript needs a definite return/throw.
  throw lastError ?? new Error("evaluateInTarget: exhausted retries");
}

/** True touchscreen tap via adb (uses device-space coordinates). */
export async function deviceTap(x: number, y: number): Promise<void> {
  await adb("shell", "input", "tap", String(x), String(y));
}

export async function deviceText(text: string): Promise<void> {
  // `input text` requires spaces escaped as %s.
  const escaped = text.replace(/ /g, "%s");
  await adb("shell", "input", "text", escaped);
}

export async function deviceBack(): Promise<void> {
  await adb("shell", "input", "keyevent", "KEYCODE_BACK");
}

export async function screenshot(toPath: string): Promise<void> {
  const { stdout } = await exec(adbPath, ["exec-out", "screencap", "-p"], {
    encoding: "buffer" as never,
    maxBuffer: 32 * 1024 * 1024,
  });
  await writeFile(toPath, stdout as unknown as Buffer);
}

/**
 * The log line emitted by src/agent/worker.ts at the end of a successful boot.
 *
 * Used as a readiness marker in specs that poll logcat.
 * Kept as a constant so a future edit to the actual console.log in worker.ts
 * surfaces here as a compile-time failure instead of silently breaking every
 * logcat poll (see commit 15ce873 for the original race this guards against).
 *
 * IMPORTANT: if you change the log line in src/agent/worker.ts:417, update
 * this constant too — otherwise every android spec that waits on this marker
 * (javascript.spec.ts, foreground-service.spec.ts, the a2ui specs, ...) will
 * silently time out.
 */
export const AGENT_WORKER_BOOT_MARKER =
  "[pidroid] agent worker started (Phase 4a";

/** Wait until `condition(port)` resolves truthy or until ms elapse. */
export async function waitFor<T>(
  port: number,
  condition: (port: number) => Promise<T | undefined>,
  options?: { timeoutMs?: number; pollMs?: number; label?: string },
): Promise<T> {
  const timeoutMs = options?.timeoutMs ?? 10_000;
  const pollMs = options?.pollMs ?? 250;
  const label = options?.label ?? "condition";
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const v = await condition(port);
      if (v) return v;
    } catch {
      // ignore transient errors
    }
    await new Promise((r) => setTimeout(r, pollMs));
  }
  throw new Error(`waitFor(${label}) timed out after ${timeoutMs}ms`);
}
