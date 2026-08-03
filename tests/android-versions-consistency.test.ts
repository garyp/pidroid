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

/**
 * Every build.gradle.kts under `dir` that we own, repo-relative.
 *
 * Skips `.tauri/` — Tauri generates those modules into each plugin (and
 * gitignores them; see the plugins' .gitignore). They carry their own minSdk
 * (21 today) which is upstream's business, not ours, and regenerating them
 * would silently flip this test.
 */
function walkGradleModules(dir: string): string[] {
  return nativeFs
    .readdirSync(join(repoRoot, dir), { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile() && e.name === "build.gradle.kts")
    .map((e) => join(e.parentPath, e.name).slice(repoRoot.length))
    .filter((rel) => !rel.split("/").includes(".tauri"));
}

const versions = parseVersions();

describe("android-versions.env is the single source of truth", () => {
  it("parses the keys the scripts rely on", () => {
    // If a key is renamed, android-env.sh silently exports an empty compiler
    // path rather than failing, so assert the contract explicitly.
    expect(Object.keys(versions).sort()).toEqual(
      [
        "ANDROID_BUILD_TOOLS",
        "ANDROID_CMDLINE_TOOLS_SHA256",
        "ANDROID_CMDLINE_TOOLS_ZIP",
        "ANDROID_MIN_SDK",
        "ANDROID_NDK_VERSION",
        "ANDROID_PLATFORM",
        "JDK_VERSION",
        "LITERT_NPU_RUNTIME_VERSION",
        "LITERT_NPU_RUNTIME_SHA256",
      ].sort(),
    );
    for (const [key, value] of Object.entries(versions)) {
      expect(value, `${key} must not be empty`).not.toBe("");
    }
  });

  /** Value of a Gradle scalar assignment, anchored so `minSdk` can't match `targetMinSdk`. */
  function gradleScalar(source: string, key: string): string | undefined {
    return new RegExp(`(?:^|[^A-Za-z])${key}\\s*=\\s*(\\d+)`, "m").exec(source)?.[1];
  }

  it("matches compileSdk / targetSdk / minSdk in the app module", () => {
    const gradle = read("src-tauri/android/app/build.gradle.kts");
    expect(gradleScalar(gradle, "compileSdk"), "compileSdk vs ANDROID_PLATFORM").toBe(
      versions.ANDROID_PLATFORM,
    );
    expect(gradleScalar(gradle, "targetSdk"), "targetSdk vs ANDROID_PLATFORM").toBe(
      versions.ANDROID_PLATFORM,
    );
    // The load-bearing one: minSdk names the NDK clang wrappers
    // (<target>-linux-android<minSdk>-clang) that android-env.sh exports.
    expect(gradleScalar(gradle, "minSdk"), "minSdk vs ANDROID_MIN_SDK").toBe(
      versions.ANDROID_MIN_SDK,
    );
  });

  it("matches minSdk in every Gradle module, including the plugins", () => {
    // src-tauri/plugins/*/android/build.gradle.kts declare their own minSdk.
    // A per-module value that diverges breaks the ANDROID_MIN_SDK invariant
    // silently: the clang wrappers are named after it, so the Rust and Kotlin
    // halves of the same APK would target different API levels.
    //
    // compileSdk is deliberately NOT checked here — the plugin modules pin 34
    // while the app is on 36, which is a real and intentional difference.
    const modules = walkGradleModules("src-tauri/plugins");
    expect(modules.length, "expected plugin Gradle modules to exist").toBeGreaterThan(0);
    for (const rel of modules) {
      const minSdk = gradleScalar(read(rel), "minSdk");
      if (minSdk === undefined) continue; // module inherits; nothing to check
      expect(minSdk, `${rel} minSdk vs ANDROID_MIN_SDK`).toBe(versions.ANDROID_MIN_SDK);
    }
  });

  it("exports ANDROID_NDK_ROOT from android-env.sh, not just NDK_HOME", () => {
    // cargo_mobile2 hands cargo NDK_HOME + TARGET_CC/TARGET_CXX/TARGET_AR, which
    // is enough for a pure-Rust or cc-rs crate. It is NOT enough for a crate
    // whose build script drives CMake: those locate the NDK's own
    // android.toolchain.cmake by reading ANDROID_NDK / NDK_ROOT /
    // ANDROID_NDK_ROOT, and none of them fall back to NDK_HOME.
    //
    // This export therefore has to be deliberate. It was already present when
    // the 2026-07-31 llama.cpp spike found it load-bearing, but only
    // incidentally — nothing stopped a future cleanup from deleting it as
    // "redundant with NDK_HOME", which would break any CMake-based dependency
    // with a "Android NDK not found" panic that looks nothing like a missing
    // export. See docs/superpowers/decisions/2026-07-31-llama-cpp-android-build-spike.md.
    const script = read("scripts/android-env.sh");
    expect(script, "android-env.sh must export ANDROID_NDK_ROOT").toMatch(
      /^\s*export ANDROID_NDK_ROOT=/m,
    );
    // Both must point at the same resolved NDK; two different paths would be
    // worse than one missing export.
    const ndkHome = /^\s*export NDK_HOME="([^"]+)"/m.exec(script)?.[1];
    const ndkRoot = /^\s*export ANDROID_NDK_ROOT="([^"]+)"/m.exec(script)?.[1];
    expect(ndkHome, "NDK_HOME export not found").toBeDefined();
    expect(ndkRoot, "ANDROID_NDK_ROOT must resolve to the same NDK as NDK_HOME").toBe(ndkHome);
  });

  it("matches the emulator api-level in android.yml", () => {
    const apiLevels = yamlValues(".github/workflows/android.yml", "api-level");
    expect(apiLevels.length, "expected at least one api-level in android.yml").toBeGreaterThan(0);
    for (const level of apiLevels) {
      expect(level, "emulator api-level vs ANDROID_PLATFORM").toBe(versions.ANDROID_PLATFORM);
    }
  });

  it("matches java-version across every workflow that sets up a JDK", () => {
    // Enumerate the directory rather than listing workflows by hand: a new
    // workflow with its own setup-java is exactly the drift this file exists to
    // catch, and a hardcoded list cannot see it. The total-count guard matters
    // just as much — without it, renaming the key makes this pass vacuously.
    const found: Array<{ file: string; value: string }> = [];
    for (const file of nativeFs.readdirSync(join(repoRoot, ".github/workflows"))) {
      if (!file.endsWith(".yml") && !file.endsWith(".yaml")) continue;
      for (const value of yamlValues(`.github/workflows/${file}`, "java-version")) {
        found.push({ file, value });
      }
    }
    expect(found.length, "expected at least one java-version across the workflows").toBeGreaterThan(
      0,
    );
    for (const { file, value } of found) {
      expect(value, `${file} java-version vs JDK_VERSION`).toBe(versions.JDK_VERSION);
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

  it("matches the LiteRT NPU runtime version literal in fetch-npu-runtime.sh", () => {
    // fetch-npu-runtime.sh keeps its own version literal (rather than sourcing
    // android-versions.env) so it stays self-contained and can travel with the
    // local-llm plugin if that is ever extracted to its own repo. The two copies
    // must agree while they live here, or a pin bump in one place silently ships
    // an APK built against the wrong (or absent) NPU runtime.
    const script = read("scripts/fetch-npu-runtime.sh");
    // Matches `LITERT_NPU_RUNTIME_VERSION="${LITERT_NPU_RUNTIME_VERSION:-2.1.6}"`.
    const m = /LITERT_NPU_RUNTIME_VERSION="\$\{LITERT_NPU_RUNTIME_VERSION:-([^}]+)\}"/.exec(script);
    expect(m, "fetch-npu-runtime.sh must define a LITERT_NPU_RUNTIME_VERSION default").not.toBeNull();
    expect(m![1], "fetch-npu-runtime.sh version literal vs android-versions.env").toBe(
      versions.LITERT_NPU_RUNTIME_VERSION,
    );
  });

  it("matches the LiteRT NPU runtime sha256 literal in fetch-npu-runtime.sh", () => {
    // The script does NOT source android-versions.env — its own literal is what
    // actually enforces the pin at fetch time, so a hash set only in the env file
    // would be decorative. This test is what keeps the env file honest as the
    // documented source of truth.
    const script = read("scripts/fetch-npu-runtime.sh");
    // Matches `LITERT_NPU_RUNTIME_SHA256="${LITERT_NPU_RUNTIME_SHA256:-<hex>}"`.
    const m = /LITERT_NPU_RUNTIME_SHA256="\$\{LITERT_NPU_RUNTIME_SHA256:-([^}]*)\}"/.exec(script);
    expect(m, "fetch-npu-runtime.sh must define a LITERT_NPU_RUNTIME_SHA256 default").not.toBeNull();
    expect(m![1], "fetch-npu-runtime.sh sha256 literal vs android-versions.env").toBe(
      versions.LITERT_NPU_RUNTIME_SHA256,
    );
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
