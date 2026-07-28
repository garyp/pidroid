import { describe, it, expect } from "vitest";
import { join } from "node:path";

// Guard for the crash class documented in src-tauri/src/jni_util.rs:
//
// jni-rs surfaces a failed JNI call as Err(Error::JavaException) but leaves the
// throwable PENDING on the thread. When an AttachGuard drops, DetachCurrentThread
// runs with that exception still pending, and ART hands it to
// RuntimeInit$KillApplicationHandler → Process.killProcess(). That is how tapping
// "Export JSONL" used to drop the user to the home screen.
//
// jni_util::with_jvm is the one place allowed to attach, because it is the one
// place that clears before its guard drops — via catch_unwind + resume_unwind,
// so the guarantee holds on the panic path too. Any other
// `attach_current_thread` reintroduces the crash silently — no compile error,
// no test failure, just an app that occasionally vanishes. `deliver_direct_result` in service_ipc.rs was exactly
// that: a second copy of the bug on the busiest JNI path, missed by the first
// pass at this fix.
//
// So the invariant is greppable and enforced here rather than left to review.
//
// Scans .rs files as text via native fs, mirroring
// tests/no-pi-ai-compat-import.test.ts (see that file for why not execSync/grep).
declare const require: (id: string) => unknown;
const nativeFs = require("fs") as typeof import("fs");

const BANNED_CALL = "attach_current_thread";
const SCAN_ROOT = "src-tauri/src";
/** The single sanctioned attach site. */
const ALLOWED_FILE = "jni_util.rs";

function walkRustFiles(dir: string): string[] {
  return nativeFs
    .readdirSync(dir, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile() && entry.name.endsWith(".rs"))
    .map((entry) => join(entry.parentPath, entry.name));
}

/** Strip `//` line comments so prose mentioning the call doesn't trip the guard. */
function stripLineComments(source: string): string {
  return source
    .split("\n")
    .filter((line) => !line.trimStart().startsWith("//"))
    .join("\n");
}

describe("JNI attach goes through jni_util", () => {
  it("no Rust source outside jni_util.rs calls attach_current_thread", () => {
    const repoRoot = new URL("..", import.meta.url).pathname;
    const violations: string[] = [];

    for (const file of walkRustFiles(join(repoRoot, SCAN_ROOT))) {
      if (file.endsWith(ALLOWED_FILE)) continue;
      if (stripLineComments(nativeFs.readFileSync(file, "utf8")).includes(BANNED_CALL)) {
        violations.push(file.slice(repoRoot.length));
      }
    }

    expect(
      violations,
      `These files attach to the JVM directly instead of going through ` +
        `jni_util::with_jvm. A JNI error there leaves a pending Java exception, and ` +
        `detaching with one pending kills the app process. Route the call through ` +
        `with_jvm, which clears before its guard drops.`,
    ).toEqual([]);
  });

  it("jni_util.rs still has the attach it is allowed to have", () => {
    // Guards the guard: if with_jvm is renamed or refactored away, the test
    // above starts passing vacuously.
    const repoRoot = new URL("..", import.meta.url).pathname;
    const source = nativeFs.readFileSync(join(repoRoot, SCAN_ROOT, ALLOWED_FILE), "utf8");
    expect(stripLineComments(source)).toContain(BANNED_CALL);
  });
});
