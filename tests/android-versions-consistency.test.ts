import { describe, it, expect } from "vitest";
import { join } from "node:path";

// scripts/android-versions.env is only a single source of truth if nothing else
// hardcodes the same numbers. Several things legitimately must agree with it and
// cannot read a shell file:
//
//   - build.gradle.kts (compileSdk/targetSdk/minSdk) — Gradle, not shell
//   - the workflows' emulator api-level and java-version — YAML literals
//   - package.json's JAVA_HOME fallback — a shell default inside a JSON string
//
// Drift is quiet in every direction. A minSdk bump that misses the env file
// yields NDK wrappers named -android<old>-, which surfaces as `ToolNotFound:
// aarch64-linux-android-clang` and reads like a broken NDK install. An
// api-level bump that misses the emulator means the nightly tests a different
// platform than the app targets.
//
// Scans as text via native fs, mirroring tests/no-pi-ai-compat-import.test.ts
// (see that file for why not execSync/grep).
declare const require: (id: string) => unknown;
const nativeFs = require("fs") as typeof import("fs");

const repoRoot = new URL("..", import.meta.url).pathname;
const read = (rel: string) => nativeFs.readFileSync(join(repoRoot, rel), "utf8");

/** Parse the KEY=value env file. Deliberately strict — no expansion, no quotes. */
function parseVersions(): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of read("scripts/android-versions.env").split("\n")) {
    const m = /^([A-Z0-9_]+)=(.*)$/.exec(line.trim());
    if (m) out[m[1]!] = m[2]!;
  }
  return out;
}

/** All values of a scalar YAML key, e.g. `api-level: 36` -> ["36"]. */
function yamlValues(file: string, key: string): string[] {
  return [...read(file).matchAll(new RegExp(`^\\s*${key}:\\s*'?"?([^'"\\s#]+)`, "gm"))].map(
    (m) => m[1]!,
  );
}

const versions = parseVersions();

describe("android-versions.env is the single source of truth", () => {
  it("parses the keys the scripts rely on", () => {
    // If a key is renamed, android-env.sh silently exports an empty compiler
    // path rather than failing, so assert the contract explicitly.
    expect(Object.keys(versions).sort()).toEqual(
      [
        "ANDROID_BUILD_TOOLS",
        "ANDROID_CMDLINE_TOOLS_ZIP",
        "ANDROID_MIN_SDK",
        "ANDROID_NDK_VERSION",
        "ANDROID_PLATFORM",
        "JDK_VERSION",
      ].sort(),
    );
    for (const [key, value] of Object.entries(versions)) {
      expect(value, `${key} must not be empty`).not.toBe("");
    }
  });

  it("matches compileSdk / targetSdk / minSdk in build.gradle.kts", () => {
    const gradle = read("src-tauri/android/app/build.gradle.kts");
    const scalar = (key: string) => /(\d+)/.exec(new RegExp(`${key}\\s*=\\s*(\\d+)`).exec(gradle)?.[1] ?? "")?.[1];

    expect(scalar("compileSdk"), "compileSdk vs ANDROID_PLATFORM").toBe(versions.ANDROID_PLATFORM);
    expect(scalar("targetSdk"), "targetSdk vs ANDROID_PLATFORM").toBe(versions.ANDROID_PLATFORM);
    // The load-bearing one: minSdk names the NDK clang wrappers
    // (<target>-linux-android<minSdk>-clang) that android-env.sh exports.
    expect(scalar("minSdk"), "minSdk vs ANDROID_MIN_SDK").toBe(versions.ANDROID_MIN_SDK);
  });

  it("matches the emulator api-level in android.yml", () => {
    const apiLevels = yamlValues(".github/workflows/android.yml", "api-level");
    expect(apiLevels.length, "expected at least one api-level in android.yml").toBeGreaterThan(0);
    for (const level of apiLevels) {
      expect(level, "emulator api-level vs ANDROID_PLATFORM").toBe(versions.ANDROID_PLATFORM);
    }
  });

  it("matches java-version across every workflow that sets up a JDK", () => {
    const workflows = ["android.yml", "android-build.yml", "build-apk.yml"];
    for (const wf of workflows) {
      for (const v of yamlValues(`.github/workflows/${wf}`, "java-version")) {
        expect(v, `${wf} java-version vs JDK_VERSION`).toBe(versions.JDK_VERSION);
      }
    }
  });

  it("matches the JAVA_HOME fallback baked into package.json's android scripts", () => {
    // package.json hardcodes `${JAVA_HOME:-/usr/lib64/jvm/java-21-openjdk-21}`.
    // The path is distro-specific (android-env.sh discovers it properly), but
    // the major version in it must still track JDK_VERSION.
    const scripts = JSON.stringify(JSON.parse(read("package.json")).scripts);
    const fallbacks = [...scripts.matchAll(/JAVA_HOME:-[^}]*?java-(\d+)-openjdk/g)].map((m) => m[1]!);
    expect(fallbacks.length, "expected a JAVA_HOME fallback in package.json").toBeGreaterThan(0);
    for (const major of fallbacks) {
      expect(major, "package.json JAVA_HOME fallback vs JDK_VERSION").toBe(versions.JDK_VERSION);
    }
  });

  it("keeps the setup instructions out of AGENTS.md", () => {
    // The install used to be a ~30-line copy-pasteable block in AGENTS.md with
    // the versions inline. It drifted from CI within a day. If it comes back,
    // this fails: the doc should point at the scripts instead.
    const agents = read("AGENTS.md");
    expect(agents, "AGENTS.md should reference the setup script").toContain(
      "scripts/setup-android-env.sh",
    );
    for (const stale of ["commandlinetools-linux-", "ndk;", "build-tools;"]) {
      expect(agents, `AGENTS.md should not hardcode "${stale}" — use android-versions.env`)
        .not.toContain(stale);
    }
  });
});
