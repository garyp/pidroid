#!/usr/bin/env bash
# Runs the debug APK's in-app self-tests on a run.cloud Android emulator.
#
#   scripts/emulator-selftest.sh <suite>                    # `all` or a suite name, e.g. `core`
#     suites in `all`: core, saf, notify, calendar, html, images, restore, lifecycle; on their own: perf, htmlperf, mmrprobe, splitprobe, splitlifecycle,
#     packages (downloads from the real npm registry), packagesperf, packagesperf_bg (press Home when
#     the log says "waiting for Home") and probe_<stream|whole>_<MiB>[_data<cap MiB>] (bundling memory)
#   scripts/emulator-selftest.sh ui                         # the Flutter UI test (below)
#   scripts/emulator-selftest.sh --after-terminate <suite>  # stop the app first (Q7)
#   scripts/emulator-selftest.sh --cards <log> [<out.md>]   # the card table from a saved `ui` log
#   scripts/emulator-selftest.sh --check-shards             # ui/integration_test/shards.txt, without an emulator
#
# Builds the debug APK for x86_64, pushes it with `runcloud asset push`, creates an emulator
# with it installed, grants POST_NOTIFICATIONS (and the Calendar permissions for `calendar` and `all`), launches the app, opens pidroid-debug://selftest/<suite>, follows logcat
# until `SELFTEST DONE` (printing the `PidroidTest` lines), then deletes the emulator.
# Suite `ui` is the emulator UI test instead (plan 1c Task 10): the debug APK is built with
# ui/integration_test/app_test.dart as its Dart entry point; the app is launched with no deep
# link, runs the tests at once and logs them under the tag
# `flutter` (`flutter : PidroidTest <line>`, C15). Same pass/fail rules.
# run.cloud also opens the app as it installs it: the test APK runs nothing until
# `pidroid-debug://ui-go`, which this script opens before its launch, so the journeys always
# start on unused data (open that link yourself when driving the test APK by hand).
# `KEEP_LOGCAT=<file>` copies the whole raw logcat (JSON lines) there before the run ends.
# `UI_ONLY=<test>,<test>` (suite `ui`) runs only those tests, in their usual order (say
# `UI_ONLY=anytype_fake` for J47); the DONE line then expects that many. The list goes to the app
# in the `ui-go` link, so one test APK runs any of them. Every journey
# sets up what it needs itself (`ensureKey`, seeded conversations, ...), so any subset runs, except
# the chains in ui/integration_test/shards.txt, whose tests build on each other: a chain runs whole.
#
# A run of `ui` keeps the test APK it built (`app-ui.apk` in $UI_LOG_DIR, default a new temporary
# directory), and `UI_APK=<apk>` runs that APK without building. A failed run ends by printing the
# command that reruns, with the same APK, the journeys that did not pass or whose drive failed (each
# with its chain), one command per failed shard. Run it from the same checkout: it takes the mock GitHub and the drives' files from there.
# `--rerun-list <log> <test>,<test>...` prints that list from a saved log.
#
# J67 (`share_own_change`) needs a mock GitHub on the emulator: a run with it (the full `ui` run's shard, or `UI_ONLY`
# naming it) starts scripts/emulator/mock-github.mjs and tunnel.mjs, downloading `@run-cloud/sdk` and chisel into
# $RUNCLOUD_DIR once. It needs `*.run.cloud` reachable and a linux_amd64 host.
#
# The own-code journeys (J55-J57, docs/testing/user-journeys.md) and the cold-start timing line run alone with
# `QUIET_S=300 UI_ONLY=edit_builtin,broken_edit,looping_edit_watchdog,cold_start_timing scripts/emulator-selftest.sh ui`; the timing line is
# the `INFO cold_start:` line (and `INFO edit_builtin: the candidate was built ...` is the first build of an edit). They
# need no key but the one `ensureKey` sets. `looping_edit_watchdog` uses the debug core's `sourceLoopInstall` and
# `sourceRestartAgent` ops, which scripts/release-check.sh proves are not in the release core.
#
# Sharding (suite `ui`, no `UI_ONLY`): `UI_SHARDS=<n>` (default 3) splits the journeys into n shards,
# each run on its own emulator (its own `UI_ONLY`), in parallel. Each shard builds the same APK, one
# at a time behind the flock below (one Gradle project, one APK path), so the first shard starts
# first and the others shortly after. The shards are the whole chains of
# ui/integration_test/shards.txt packed by their recorded seconds (longest first, each onto the
# least loaded shard, later shards lightly loaded for starting later). Each shard is this script run
# on its own with `UI_SHARD_CHILD=<k>`; its output goes to $UI_LOG_DIR/shard-<k>.out (stdout: the
# test lines) and .err (stderr: the run's notes), and to the terminal prefixed `[s<k>] `. The run
# ends when every shard has: it fails if any shard failed or the passed counts do not add up to every
# test in ui/integration_test/app_test.dart; it prints one combined `SELFTEST DONE` line, writes the card
# table from the shards' lines together and leaves the measured seconds per test in
# $UI_LOG_DIR/durations.txt (to refresh shards.txt). `UI_SHARDS=1` is the old single emulator run.
# `--after-terminate` runs `terminate-app` and `launch-app` before the deep link, so the run's
# `last exit: reason=<n> <description>` line records how a terminate shows up (for the README;
# not a test). A passing `ui` run writes the approval cards each test showed and answered (W16, the
# integration test's `CARD shown|answered <kind> <id>` lines) as a table to $CARDS_OUT (default
# docs/perf/<UTC date>-cards.md); `--cards` writes the same table from a saved log of the run's
# printed lines (stdout), to <out.md> or stdout, and starts nothing. Exits non-zero on any FAIL, on a missing DONE line, on a DONE line whose
# passed + failed is not its expected test count (a test lost across a resume), on a crash of the app
# (a FATAL EXCEPTION or a fatal signal), or 25 minutes after the launch.
#
# Fail-fast (journey audit Part 2): the run stops at once, prints the rest of the log and the app's
# last lines, deletes the emulator and exits 1 on the first DRIVE-FAIL, the first `FAIL` line, a
# crash of the app, or QUIET_S seconds (default 60; 100 for lifecycle and all; 300 for perf, htmlperf, mmrprobe and splitprobe) with no
# new test line. KEEP_GOING=1, the default for `ui`, carries on past a `FAIL` line or a DRIVE-FAIL
# to DONE, to find every failed journey in one run (a crash, PiDroid's own error dialog or the
# silence still stop it); the run fails all the same. After a failed drive it presses Back and
# launches the app again first. KEEP_GOING=0 stops at the first.
#
# Drives (the user journeys, docs/testing/user-journeys.md): a test that needs what only the
# device's own UI can do (the system pickers, the notification shade, Home, Back) logs
# `DRIVE <n> <command>[ ; <command>]...` and waits for the effect; this script runs the commands
# once, in order, through the runcloud CLI (`drive` below), and logs `DRIVE-OK <n>` or
# `DRIVE-FAIL <n>: <why>`. Any DRIVE-FAIL fails the run. Commands: `home`, `back`, `launch`,
# `terminate`, `shade` (opens the notification shade), `tap <label>` and `expect <label>` (the
# accessibility node whose label, value or hint is <label> (any case), or starts with it for
# `~<label>`, or has role <role> for `#<role>`, within 20 s; the last such node, which draws on
# top; `tap` taps it once its center holds still for 2 s and is still there just before the
# tap), `tap? <label>` (the same, but nothing happens when none shows within 6 s),
# `type <text>`, `key <key> [--shift]` (a keyboard key), `focus <label>` (Tab until that node,
# or role `#<role>`, has the focus), `press <label>` (Tab until that node has the focus, then
# Enter: for buttons whose neighbour a tap could hit, like a notification's actions),
# `pick <label>` (a `tap` on a picker's item that must then go away, aimed again if it stays),
# `root <label>` (opens a picker's roots drawer and taps the root <label>, opening it again when the
# root does not show), `passphrase <text>` (the restore screen: types it and
# checks the backup, retrying until the backup's parts are listed), `upload <file>` (a repository file into the gallery),
# `open <url>`, `grant <service>` (run.cloud's `permissions grant` for the app, e.g. `calendar`), `sleep <s>` and `memwarn` (`simulate-memory-warning`, suite splitprobe). Before each command that sends input, a system error dialog of
# another app ("… keeps stopping") is closed first; PiDroid's own crash or ANR dialog fails the
# drive instead (`close_error_dialog`).
#
# The runcloud CLI (pinned) is installed into $RUNCLOUD_DIR (default ~/.cache/pidroid-runcloud).
# Needs ANDROID_HOME and Flutter (the toolchain in ui/android/README.md) and RUN_CLOUD_API_KEY; in a
# Claude cloud session the proxy injects the real key, so a dummy one is set (AGENTS.md).
set -euo pipefail

# The W16 card table (markdown) from the printed test lines in $1, for commit $2. A test's lines come
# before its `PASS <name>` or `FAIL <name>` line, which the integration test logs as the next test
# starts; lines that come again (a re-followed log) count once.
card_table() {
  node -e '
    const [file, commit] = process.argv.slice(1);
    const seen = new Set();
    const rows = [];
    let shown = 0, answered = 0, kinds = new Map();
    const flush = (name) => {
      if (shown || answered || name) rows.push({ name: name ?? "(after the last test)", shown, answered, kinds });
      shown = 0; answered = 0; kinds = new Map();
    };
    for (const line of require("fs").readFileSync(file, "utf8").split("\n")) {
      if (seen.has(line)) continue;
      seen.add(line);
      let m;
      if ((m = /^CARD (shown|answered) (\S+) \S+$/.exec(line))) {
        if (m[1] === "shown") shown++;
        else { answered++; kinds.set(m[2], (kinds.get(m[2]) ?? 0) + 1); }
      } else if ((m = /^(?:PASS|FAIL) ([A-Za-z0-9_]+)\b/.exec(line))) {
        flush(m[1]);
      }
    }
    flush(null);
    const total = (k) => rows.reduce((n, r) => n + r[k], 0);
    const out = [
      "# Approval cards per journey (W16)",
      "",
      `The \`ui\` emulator run at ${commit}: the approval and install cards each test of`,
      "`ui/integration_test/app_test.dart` showed and answered, counted by `scripts/emulator-selftest.sh` from the",
      "test'"'"'s `CARD shown <kind>` and `CARD answered <kind>` lines (W16, data for the Phase 10 approval-fatigue review).",
      "It counts the cards the journey answered: a card is logged when the test finds it (`cardWith`, `waitArmed`,",
      "or one showing in `answerWithoutCard`) and when the test answers it (`answerCard`, `allowOnce`, `cardAnswered`,",
      "including an answer from the notification shade). Cards a journey checks for and never answers count as shown only.",
      "The kind is the tool that asked (approval cards) or `extension` / `skill` (install cards).",
      "",
      "| Test | Shown | Answered | Answered by kind |",
      "|---|---:|---:|---|",
      ...rows.map((r) => `| \`${r.name}\` | ${r.shown} | ${r.answered} | ${[...r.kinds].map(([k, n]) => `\`${k}\` ${n}`).join(", ")} |`),
      `| **Total** (${rows.length} tests) | ${total("shown")} | ${total("answered")} | |`,
      "",
    ];
    process.stdout.write(out.join("\n"));
  ' "$1" "$2"
}

# The names of the tests `ui/integration_test/app_test.dart` registers, in order, one per line.
ui_test_names() {
  grep -o "^  pidroidTest('[A-Za-z0-9_]*'" "$ROOT/ui/integration_test/app_test.dart" | sed "s/.*('//; s/'//"
}

# The tests of $2 (comma separated) to run again after a run with log $1: those without a PASS line and those
# whose drive failed, each with its whole chain of ui/integration_test/shards.txt, in source order. All of $2 when
# that leaves none. A drive's journey is the one of the first result after its `DRIVE <n>` line; `DRIVE-FAIL <n>:`
# lines name the last such line before them.
ui_rerun_list() {
  node -e '
    const fs = require("fs");
    const [log, asked, shardsFile, names] = process.argv.slice(1);
    const requested = asked.split(",");
    const passed = new Set([...fs.readFileSync(log, "utf8").matchAll(/^PASS ([A-Za-z0-9_]+)\b/gm)].map((m) => m[1]));
    const results = [];
    const asked_at = new Map();
    const driven = new Set();
    const failedAt = [];
    fs.readFileSync(log, "utf8").split("\n").forEach((line, i) => {
      let m;
      if ((m = /^(?:PASS|FAIL) ([A-Za-z0-9_]+)\b/.exec(line))) results.push([i, m[1]]);
      else if ((m = /^DRIVE (\d+) /.exec(line))) asked_at.set(m[1], i);
      else if ((m = /^DRIVE-FAIL (\d+):/.exec(line)) && asked_at.has(m[1])) failedAt.push(asked_at.get(m[1]));
    });
    for (const at of failedAt) {
      const owner = results.find(([i]) => i > at);
      if (owner) driven.add(owner[1]);
    }
    let again = requested.filter((t) => !passed.has(t) || driven.has(t));
    if (!again.length) again = requested;
    const chains = fs.readFileSync(shardsFile, "utf8").split("\n")
      .map((l) => /^\d+\s+(\S+)$/.exec(l.replace(/#.*/, "").trim())?.[1].split(","))
      .filter(Boolean);
    const whole = new Set(again.flatMap((t) => chains.find((c) => c.includes(t)) ?? [t]));
    console.log(names.split("\n").filter((t) => whole.has(t)).join(","));
  ' "$1" "$2" "$ROOT/ui/integration_test/shards.txt" "$(ui_test_names)"
}

# Prints the command that reruns the unpassed journeys of $3 (log $2) with the test APK $1.
ui_rerun_hint() {
  local apk=""
  if [ -s "$1" ]; then apk="UI_APK=$1 "; fi
  echo "rerun: ${apk}UI_ONLY=$(ui_rerun_list "$2" "$3") mise exec -- scripts/emulator-selftest.sh ui" >&2
}

# Packs the chains of ui/integration_test/shards.txt into $1 shards: prints `<k> <test>,<test>,...`
# per non-empty shard (tests in source order). Fails when a test is missing from the file, listed
# twice or unknown (`ui_test_names` is the truth), when a chain's tests are not in source order,
# or when `export_restore` (which ends the process, the last test to run) is not the last test.
# Longest chain first onto the least loaded shard; shard k starts $UI_SHARD_STAGGER_S seconds
# (default 30: an up-to-date APK build) later than shard k-1, which counts as load.
ui_pack_shards() {
  node -e '
    const fs = require("fs");
    const [n, shardsFile, names, stagger] = [Number(process.argv[1]), process.argv[2], process.argv[3].split("\n").filter(Boolean), Number(process.argv[4])];
    const order = new Map(names.map((t, i) => [t, i]));
    const chains = [];
    const seen = new Set();
    for (const raw of fs.readFileSync(shardsFile, "utf8").split("\n")) {
      const line = raw.replace(/#.*/, "").trim();
      if (!line) continue;
      const m = /^(\d+)\s+(\S+)$/.exec(line);
      if (!m) throw new Error(`${shardsFile}: not "<seconds> <test>[,<test>...]": ${raw}`);
      const tests = m[2].split(",");
      for (const t of tests) {
        if (!order.has(t)) throw new Error(`${shardsFile}: unknown test ${t}`);
        if (seen.has(t)) throw new Error(`${shardsFile}: ${t} is listed twice`);
        seen.add(t);
      }
      for (let i = 1; i < tests.length; i++) {
        if (order.get(tests[i]) < order.get(tests[i - 1])) throw new Error(`${shardsFile}: ${tests.join(",")} is not in source order`);
      }
      chains.push({ seconds: Number(m[1]), tests });
    }
    const missing = names.filter((t) => !seen.has(t));
    if (missing.length) throw new Error(`${shardsFile}: tests not listed: ${missing.join(", ")}`);
    if (!seen.has("export_restore") || names[names.length - 1] !== "export_restore") {
      throw new Error("export_restore must be the last test of app_test.dart (it ends the process)");
    }
    const shards = Array.from({ length: n }, (_, k) => ({ load: k * stagger, tests: [] }));
    for (const c of chains.sort((a, b) => b.seconds - a.seconds)) {
      const s = shards.reduce((a, b) => (b.load < a.load ? b : a));
      s.load += c.seconds;
      s.tests.push(...c.tests);
    }
    shards.forEach((s, k) => {
      if (s.tests.length) console.log(`${k + 1} ${s.tests.sort((a, b) => order.get(a) - order.get(b)).join(",")} ${s.load}`);
    });
  ' "$1" "$ROOT/ui/integration_test/shards.txt" "$(ui_test_names)" "${UI_SHARD_STAGGER_S:-30}"
}

# `ui` split over $UI_SHARDS emulators (see the header). Never returns.
run_ui_shards() {
  local n="$1" dir started k tests load pid pids=() ks=() failed=() plan
  dir="${UI_LOG_DIR:-$(mktemp -d)}"
  mkdir -p "$dir"
  started=$SECONDS
  plan="$(ui_pack_shards "$n")" || exit 1
  echo "== ui in $(wc -l <<<"$plan") shards; logs in $dir ==" >&2
  local apk="${UI_APK:-$dir/app-ui.apk}"
  [ -n "${UI_APK:-}" ] || rm -f "$apk"
  trap 'kill "${pids[@]}" 2>/dev/null || true' INT TERM
  while read -r k tests load; do
    echo "shard $k (planned load $load s): $tests" >&2
    : >"$dir/shard-$k.out"
    : >"$dir/shard-$k.err"
    (
      UI_SHARD_CHILD="$k" UI_ONLY="$tests" UI_APK_OUT="$apk" "${BASH_SOURCE[0]}" ui </dev/null \
        > >(tee "$dir/shard-$k.out" | sed -u "s/^/[s$k] /") \
        2> >(tee "$dir/shard-$k.err" | sed -u "s/^/[s$k] /" >&2)
    ) &
    pids+=($!)
    ks+=("$k")
  done <<<"$plan"
  for i in "${!pids[@]}"; do
    wait "${pids[$i]}" || failed+=("${ks[$i]}")
  done
  sleep 2 # the last lines through tee and sed
  cat "$dir"/shard-*.out >"$dir/ui.log"
  # The seconds each test took (the integration test's `PASS <name> (<ms> ms)` lines): shards.txt's weights.
  grep -ho '^PASS [A-Za-z0-9_]* ([0-9]* ms)' "$dir/ui.log" | sed 's/^PASS \([A-Za-z0-9_]*\) (\([0-9]*\) ms)/\1 \2/' |
    awk '{ printf "%s %.0f\n", $1, $2 / 1000 }' >"$dir/durations.txt" || true
  local passed=0 bad=0 expected=0 line
  for k in "${ks[@]}"; do
    line="$(grep -o 'SELFTEST DONE passed=[0-9]* failed=[0-9]* expected=[0-9]*' "$dir/shard-$k.out" | tail -1 || true)"
    if [ -z "$line" ]; then
      echo "shard $k: no SELFTEST DONE line" >&2
      case " ${failed[*]:-} " in *" $k "*) ;; *) failed+=("$k") ;; esac
      continue
    fi
    read -r p f e < <(sed 's/.*passed=\([0-9]*\) failed=\([0-9]*\) expected=\([0-9]*\)/\1 \2 \3/' <<<"$line")
    passed=$((passed + p))
    bad=$((bad + f))
    expected=$((expected + e))
  done
  local total
  total="$(ui_test_names | wc -l)"
  echo "== ui shards done in $((SECONDS - started)) s (logs in $dir) ==" >&2
  if [ "${#failed[@]}" -gt 0 ] || [ "$bad" -ne 0 ] || [ "$passed" -ne "$total" ] || [ "$expected" -ne "$total" ]; then
    echo "FAILED: shards failed: ${failed[*]:-none}; SELFTEST DONE passed=$passed failed=$bad expected=$expected of $total tests" >&2
    # One command per failed shard, so that each rerun fits one emulator's time limit.
    for k in "${failed[@]}"; do
      ui_rerun_hint "$apk" "$dir/shard-$k.out" "$(awk -v k="$k" '$1 == k { print $2 }' <<<"$plan")"
    done
    exit 1
  fi
  echo "SELFTEST DONE passed=$passed failed=$bad expected=$expected ($n shards, $((SECONDS - started)) s)" >&2
  CARDS_OUT="${CARDS_OUT:-$ROOT/docs/perf/$(date -u +%F)-cards.md}"
  card_table "$dir/ui.log" "$(git -C "$ROOT" rev-parse --short HEAD)" >"$CARDS_OUT"
  echo "cards per test: $CARDS_OUT" >&2
  exit 0
}

if [ "${1:-}" = "--cards" ]; then
  if [ $# -lt 2 ] || [ $# -gt 3 ]; then
    echo "usage: $0 --cards <log> [<out.md>]" >&2
    exit 2
  fi
  ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  table="$(card_table "$2" "$(git -C "$ROOT" rev-parse --short HEAD)")"
  if [ $# -eq 3 ]; then echo "$table" >"$3"; else echo "$table"; fi
  exit 0
fi

# What a sharded `ui` run checks before it starts (ui_pack_shards), for the PR checks.
if [ "${1:-}" = "--check-shards" ]; then
  [ $# -eq 1 ] || { echo "usage: $0 --check-shards" >&2; exit 2; }
  ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  ui_pack_shards 1 >/dev/null
  exit 0
fi

if [ "${1:-}" = "--rerun-list" ]; then
  [ $# -eq 3 ] || { echo "usage: $0 --rerun-list <log> <test>,<test>..." >&2; exit 2; }
  ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
  ui_rerun_list "$2" "$3"
  exit 0
fi

AFTER_TERMINATE=
if [ "${1:-}" = "--after-terminate" ]; then
  AFTER_TERMINATE=1
  shift
fi
if [ $# -ne 1 ]; then
  echo "usage: $0 [--after-terminate] <suite>" >&2
  exit 2
fi
SUITE="$1"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
if [ "$SUITE" = ui ] && [ -z "${UI_ONLY:-}" ] && [ -z "${UI_SHARD_CHILD:-}" ] && [ "${UI_SHARDS:-3}" -gt 1 ]; then
  run_ui_shards "${UI_SHARDS:-3}"
fi
RUNCLOUD_VERSION=0.2.232
RUNCLOUD_DIR="${RUNCLOUD_DIR:-$HOME/.cache/pidroid-runcloud}"
TIMEOUT_S=$((25 * 60)) # from the launch
PACKAGE=app.pidroid.debug

if [ -f /root/.ccr/ca-bundle.crt ]; then
  # A Claude cloud session: Node's fetch must use the proxy, which holds the real key.
  export NODE_USE_ENV_PROXY=1 NODE_EXTRA_CA_CERTS=/root/.ccr/ca-bundle.crt
  export RUN_CLOUD_API_KEY="${RUN_CLOUD_API_KEY:-rc_dummy}"
fi
: "${RUN_CLOUD_API_KEY:?set RUN_CLOUD_API_KEY}"

RC="$RUNCLOUD_DIR/node_modules/.bin/runcloud"
if [ ! -x "$RC" ]; then
  mkdir -p "$RUNCLOUD_DIR"
  npm i --prefix "$RUNCLOUD_DIR" "runcloud@$RUNCLOUD_VERSION" >&2
fi

if [ "$SUITE" = ui ] && [ -n "${UI_APK:-}" ]; then
  [ -s "$UI_APK" ] || { echo "FAIL: no APK $UI_APK" >&2; exit 1; }
  APK="$(realpath "$UI_APK")"
  APK_KEPT="$APK"
else
  if ! command -v flutter >/dev/null; then
    echo "FAIL: flutter is not on PATH: run `mise install`, then this script through `mise exec --`" >&2
    exit 1
  fi
  # Two suites may run at once, each on its own emulator (e.g. `ui` and `all` at phase end). They
  # share one APK path and one Gradle project, so building and pushing the APK is serialized: a
  # second run waits here until the first has pushed its APK, then builds its own. Every command
  # run under the lock closes fd 9, so a Gradle or Flutter daemon it starts cannot keep the lock.
  mkdir -p "$ROOT/ui/android/app/build"
  exec 9>"$ROOT/ui/android/app/build/emulator-selftest.lock"
  echo "== wait for the APK build lock ==" >&2
  flock 9
  echo "== build the debug APK (x86_64) ==" >&2
  # The Flutter Gradle plugin loader reads ui/.flutter-plugins-dependencies (C10).
  (cd "$ROOT/ui" && flutter pub get >&2) 9>&-
  GRADLE_ARGS=(-q -Ppidroid.abis=x86_64 -Ptarget-platform=android-x64)
  if [ "$SUITE" = ui ]; then
    GRADLE_ARGS+=(-Ptarget=integration_test/app_test.dart)
  fi
  (cd "$ROOT/ui/android" && ./gradlew "${GRADLE_ARGS[@]}" :app:assembleDebug) 9>&-
  APK="$ROOT/ui/android/app/build/outputs/apk/debug/app-debug.apk"
  if [ "$SUITE" = ui ]; then
    # Kept for a rerun: another suite's build replaces the one at Gradle's path.
    APK_KEPT="${UI_APK_OUT:-${UI_LOG_DIR:-$(mktemp -d)}/app-ui.apk}"
    mkdir -p "$(dirname "$APK_KEPT")"
    cp "$APK" "$APK_KEPT"
  fi
fi

echo "== push $APK ==" >&2
ASSET="$("$RC" asset push --name pidroid-debug --json "$APK" 9>&- | node -e '
  const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
  const id = j.id ?? j.assetId ?? j.asset?.id;
  if (!id) { console.error("no asset id in " + JSON.stringify(j)); process.exit(1); }
  console.log(id);')"
echo "asset $ASSET" >&2
if [ "$SUITE" != ui ] || [ -z "${UI_APK:-}" ]; then
  flock -u 9
  exec 9>&-
fi

echo "== create the emulator ==" >&2
# The default inactivity timeout (60 s) is too short: no input reaches the device while the
# native suites run (only drives send any), and the ui suite can go minutes without a drive.
# splitprobe goes up to 11 minutes with only two drives (Home, then a memory warning at minute 5),
# and perf's turn_times (Phase 4 Task 11) about 12 minutes with none.
INACTIVITY=10m
if [ "$SUITE" = splitprobe ] || [ "$SUITE" = perf ]; then INACTIVITY=20m; fi
EMU="$("$RC" android create --install-asset "$ASSET" --hard-timeout 30m --inactivity-timeout "$INACTIVITY" --json | node -e '
  const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
  const id = j.id ?? j.sessionId ?? j.session?.id;
  if (!id) { console.error("no session id in " + JSON.stringify(j)); process.exit(1); }
  console.log(id);')"
echo "emulator $EMU" >&2
LOG="$(mktemp)"
cleanup() {
  local status=$?
  if [ "$SUITE" = ui ]; then
    # The failed drives join the run's lines, which the rerun list reads (a shard's: its .out).
    grep '^DRIVE-FAIL' "${DRIVE_LOG:-/dev/null}" | tee -a "$LOG" || true
    if [ "$status" -ne 0 ] && [ -z "${UI_SHARD_CHILD:-}" ]; then
      ui_rerun_hint "$APK_KEPT" "$LOG" "${UI_ONLY:-$(ui_test_names | paste -sd,)}" || true
    fi
  fi
  if [ -n "${LOGS_PID:-}" ]; then kill "$LOGS_PID" 2>/dev/null || true; fi
  if [ -n "${GITHUB_PIDS:-}" ]; then
    kill $GITHUB_PIDS 2>/dev/null || true
    echo "== the mock GitHub's requests ==" >&2
    tail -40 "$GITHUB_DIR/mock.log" >&2
    rm -rf "$GITHUB_DIR"
  fi
  echo "== delete the emulator $EMU ==" >&2
  "$RC" android delete "$EMU" >&2 || echo "WARNING: delete $EMU failed; delete it by hand" >&2
  if [ -n "${KEEP_LOGCAT:-}" ] && [ -n "${RAW:-}" ]; then cp "$RAW" "$KEEP_LOGCAT" && echo "logcat kept in $KEEP_LOGCAT" >&2; fi
  rm -f "$LOG" "${RAW:-}" "${DRIVE_LOG:-}"
}
trap cleanup EXIT

# J67 (`share_own_change`) pushes to github.com: a mock on this machine stands in, seeded from this checkout (the
# APK's shipped commit), and a tunnel puts it on the emulator's 127.0.0.1. The port is set before the first launch,
# as the app reads it when its process starts.
CHISEL_VERSION=1.11.5
CHISEL_SHA256=2506226c4710a3c8d3b332f83d0f3b412fe2a8436b710ea0dbec44b288ab309b # linux_amd64.gz
RUNCLOUD_SDK_VERSION=0.86.0
# wait_line <file> <sed expression> <pid>: the first match, while <pid> lives, for up to 90 s.
wait_line() {
  local i found
  for ((i = 0; i < 90; i++)); do
    found="$(sed -n "$2" "$1" | head -1)"
    if [ -n "$found" ]; then echo "$found"; return 0; fi
    kill -0 "$3" 2>/dev/null || break
    sleep 1
  done
  cat "$1" >&2
  return 1
}
start_github_mock() {
  local sdk="$RUNCLOUD_DIR/sdk" chisel="$RUNCLOUD_DIR/chisel-$CHISEL_VERSION" mock_port port
  if [ ! -d "$sdk/node_modules/@run-cloud/sdk" ]; then
    npm i --prefix "$sdk" "@run-cloud/sdk@$RUNCLOUD_SDK_VERSION" >&2 || return 1
  fi
  if [ ! -x "$chisel" ]; then
    curl -sSfL -o "$chisel.gz" \
      "https://github.com/jpillora/chisel/releases/download/v$CHISEL_VERSION/chisel_${CHISEL_VERSION}_linux_amd64.gz" || return 1
    echo "$CHISEL_SHA256  $chisel.gz" | sha256sum -c - >&2 || return 1
    gunzip -f "$chisel.gz" || return 1
    chmod +x "$chisel" || return 1
  fi
  GITHUB_DIR="$(mktemp -d)" || return 1
  node "$ROOT/scripts/emulator/mock-github.mjs" 0 dummy-token garyp/pidroid "$ROOT" >"$GITHUB_DIR/mock.log" 2>&1 &
  GITHUB_PIDS=$!
  mock_port="$(wait_line "$GITHUB_DIR/mock.log" 's|^mock GitHub on http://127.0.0.1:\([0-9]*\)/.*|\1|p' "$!")" || return 1
  RUNCLOUD_SDK="$sdk/node_modules/@run-cloud/sdk" CHISEL="$chisel" \
    node "$ROOT/scripts/emulator/tunnel.mjs" "$EMU" "$mock_port" >"$GITHUB_DIR/tunnel.log" 2>&1 &
  GITHUB_PIDS="$GITHUB_PIDS $!"
  port="$(wait_line "$GITHUB_DIR/tunnel.log" 's/^TUNNEL \([0-9]*\)$/\1/p' "$!")" || return 1
  "$RC" android open-url --id "$EMU" "pidroid-debug://github-mock?port=$port" >&2 || return 1
  sleep 3
  "$RC" android terminate-app "$EMU" "$PACKAGE" >&2 || return 1
  echo "mock GitHub: device port $port" >&2
}
if [ "$SUITE" = ui ] && { [ -z "${UI_ONLY:-}" ] || [[ ",$UI_ONLY," == *,share_own_change,* ]]; }; then
  # A failure here fails J67 alone ("no mock GitHub"), not the other journeys of the run.
  start_github_mock || echo "WARNING: no mock GitHub; share_own_change will fail" >&2
fi

# Before the first launch, for every suite (C4, C12): MainActivity asks for POST_NOTIFICATIONS
# while it is not granted, and that dialog must not cover the run; the `notify` suite posts.
"$RC" android permissions grant "$EMU" notifications --app "$PACKAGE" >&2
# The `calendar` suite (and `all`, which runs it) reads and seeds calendars (Phase 6b P20):
# run.cloud's `calendar` service grants the Calendar permissions before the launch.
if [ "$SUITE" = calendar ] || [ "$SUITE" = all ]; then
  "$RC" android permissions grant "$EMU" calendar --app "$PACKAGE" >&2
elif [ "$SUITE" = ui ]; then
  # J51 needs the Calendar permissions off at the start: the emulator comes up with them granted,
  # so reset them (the app then asks again); J52 grants them again with a drive.
  "$RC" android permissions reset "$EMU" calendar --app "$PACKAGE" >&2
fi

# run.cloud sometimes answers launch-app with "API 501 ... does not support app launch yet"
# right after create; try 4 times, 12 s apart, and fail after the last. Only that 501 is
# downgraded to a warning, and only for suites a deep link starts (not `ui` or
# `--after-terminate`, which need the launcher start): the deep link starts the app itself
# (seen on every session on 2026-11-27). Any other launch failure stays fatal.
launch() {
  local i out
  for i in 1 2 3 4; do
    if out="$("$RC" android launch-app "$EMU" "$PACKAGE" 2>&1)"; then
      echo "$out" >&2
      return 0
    fi
    echo "$out" >&2
    if [ "$i" -lt 4 ]; then
      echo "launch-app failed (attempt $i of 4); retrying in 12 s" >&2
      sleep 12
    fi
  done
  if [ "$SUITE" != ui ] && [ -z "$AFTER_TERMINATE" ] && grep -q 'API 501' <<<"$out"; then
    echo "WARNING: launch-app answered API 501 4 times; the deep link starts the app" >&2
    return 0
  fi
  echo "FAIL: launch-app failed 4 times" >&2
  exit 1
}

# The center of the (last) accessibility node matching $1 (see the header), as normalized "x y".
find_node() {
  "$RC" android accessibility-tree "$EMU" --json 2>/dev/null | node -e '
    const want = process.argv[1];
    const prefix = want.startsWith("~");
    // Case-insensitive: some apps show (and report) button text in capitals.
    const label = (prefix ? want.slice(1) : want).toLowerCase();
    let tree;
    try { tree = JSON.parse(require("fs").readFileSync(0, "utf8")); } catch { process.exit(1); }
    // The display size, read once per run ($DISPLAY_SIZE): a dialog window reports its own
    // size as the screen, while bounds are display coordinates.
    const fixed = (process.argv[2] || "").split("x").map(Number);
    const [width, height] = fixed[0] > 0 ? fixed : [tree.screen.width, tree.screen.height];
    const texts = n => [n.label, n.value, n.native?.contentDescription, n.native?.hint, n.native?.text]
      .filter(t => typeof t === "string").map(t => t.trim().toLowerCase());
    const hit = t => (prefix ? t.startsWith(label) : t === label);
    // `#<role>`: a node of that role (say `#text-field`).
    const match = n => (want.startsWith("#") ? n.role === want.slice(1) : texts(n).some(hit));
    const found = [];
    const walk = n => { if (match(n)) found.push(n); (n.children ?? []).forEach(walk); };
    (tree.roots ?? []).forEach(walk);
    // The last enabled match: later nodes draw on top (an open drawer over the breadcrumb that
    // repeats its root name).
    const n = found.filter(n => n.states?.enabled !== false && n.bounds.width > 0).pop() ?? found.pop();
    if (!n) process.exit(1);
    const b = n.bounds;
    console.log(((b.x + b.width / 2) / width).toFixed(4), ((b.y + b.height / 2) / height).toFixed(4));
  ' "$1" "${DISPLAY_SIZE:-}"
}

# The package of the (last) accessibility node labelled $1 (as `find_node` picks it), or `$2`
# set: whether such a node of package $2 shows (exit 0 or 1).
node_package() {
  "$RC" android accessibility-tree "$EMU" --json 2>/dev/null | node -e '
    const [want, pkg] = [process.argv[1].toLowerCase(), process.argv[2]];
    let tree;
    try { tree = JSON.parse(require("fs").readFileSync(0, "utf8")); } catch { process.exit(1); }
    const texts = n => [n.label, n.value, n.native?.contentDescription, n.native?.hint, n.native?.text]
      .filter(t => typeof t === "string").map(t => t.trim().toLowerCase());
    const found = [];
    const walk = n => { if (texts(n).includes(want)) found.push(n); (n.children ?? []).forEach(walk); };
    (tree.roots ?? []).forEach(walk);
    if (pkg) process.exit(found.some(n => n.native?.packageName === pkg) ? 0 : 1);
    const n = found.filter(n => n.states?.enabled !== false && n.bounds.width > 0).pop() ?? found.pop();
    if (!n?.native?.packageName) process.exit(1);
    console.log(n.native.packageName);
  ' "$1" "${2:-}"
}

# Waits up to $2 s (default 20) for a node matching $1 that stays put (the same center in three
# reads a second apart, so a dialog, the notification shade, a heads-up notification or a picker's
# roots drawer still moving is not tapped); prints its center.
wait_node() {
  local i xy last="" same=0
  for i in $(seq 1 $(( ${2:-20} / 2 ))); do
    if xy="$(find_node "$1")"; then
      if [ "$xy" = "$last" ]; then
        same=$((same + 1))
        if [ "$same" -ge 2 ]; then
          echo "$xy"
          return 0
        fi
      else
        same=0
      fi
      last="$xy"
      sleep 1
      continue
    fi
    last=""
    same=0
    sleep 2
  done
  [ -n "$last" ] && { echo "$last"; return 0; }
  return 1
}

# Tabs until the focused node is $1 (a label, or `#<role>`): at most $2 presses (default 8).
# Some windows report bounds relative to their content, under an action bar, so a tap would
# miss.
focus_node() {
  local k
  for k in $(seq 1 "${2:-8}"); do
    if "$RC" android accessibility-tree "$EMU" --json 2>/dev/null | node -e '
        const want = process.argv[1].toLowerCase();
        const t = JSON.parse(require("fs").readFileSync(0, "utf8"));
        const all = [];
        const w = n => { all.push(n); (n.children ?? []).forEach(w); };
        (t.roots ?? []).forEach(w);
        // A list tile is one node, its title on the first line of its label.
        const own = n => [n.label, n.value].filter(x => typeof x === "string").flatMap(x => [x, x.split("\n")[0]]).map(x => x.trim().toLowerCase()).filter(Boolean);
        const inside = (a, b) => a.x >= b.x && a.y >= b.y && a.x + a.width <= b.x + b.width && a.y + a.height <= b.y + b.height;
        const hit = all.filter(n => n.states?.focused).some(f => {
          if (want.startsWith("#")) return f.role === want.slice(1);
          if (own(f).includes(want)) return true;
          // An unlabelled focusable (a Compose button) whose label is a text node drawn inside
          // it, the only label there.
          if (own(f).length > 0) return false;
          const labels = all.filter(n => n !== f && own(n).length > 0 && inside(n.bounds, f.bounds));
          return labels.length > 0 && labels.every(n => own(n).includes(want));
        });
        process.exit(hit ? 0 : 1);' "$1"; then
      return 0
    fi
    "$RC" android press-key "$EMU" tab >/dev/null
    sleep 0.3
  done
  return 1
}

# What to do about a system error dialog ("<app> keeps stopping", "<app> isn't responding") in
# the accessibility tree on stdin (argv[1]: $DISPLAY_SIZE): prints `ours <text>` when the
# dialog names PiDroid (its own crash or ANR: never dismissed), `close <x> <y> <text>` for
# another app's dialog (its "Close app", else "Wait"), nothing (exit 1) without one.
ERROR_DIALOG_JS='
  let tree;
  try { tree = JSON.parse(require("fs").readFileSync(0, "utf8")); } catch { process.exit(1); }
  const fixed = (process.argv[1] || "").split("x").map(Number);
  const [width, height] = fixed[0] > 0 ? fixed : [tree.screen.width, tree.screen.height];
  const all = [];
  const walk = n => { all.push(n); (n.children ?? []).forEach(walk); };
  (tree.roots ?? []).forEach(walk);
  const text = n => [n.label, n.value, n.native?.text].filter(t => typeof t === "string").join(" ").trim();
  const errors = all.filter(n => /keeps stopping|isn.t responding|has stopped/i.test(text(n)));
  if (errors.length === 0) process.exit(1);
  const ours = errors.find(n => /pidroid/i.test(text(n)) || /^app\.pidroid/.test(n.native?.packageName ?? ""));
  if (ours) { console.log("ours " + text(ours).replace(/\s+/g, " ")); process.exit(0); }
  const button = ["close app", "wait"].map(l => all.find(n => text(n).toLowerCase() === l)).find(Boolean);
  if (!button) process.exit(1);
  const b = button.bounds;
  console.log("close",
    ((b.x + b.width / 2) / width).toFixed(4), ((b.y + b.height / 2) / height).toFixed(4),
    text(errors[0]).replace(/\s+/g, " "));
'

# Before a drive command that sends input ($1: the drive's number): closes another app's system
# error dialog, which takes the focus and would swallow the key or tap (on 2026-12-02 a Back
# meant for the app's drawer closed "Application Error: com.google.android.bluetooth" instead),
# and logs it. PiDroid's own error dialog (a crash or ANR) is left showing and fails the drive.
close_error_dialog() {
  local out x y
  out="$("$RC" android accessibility-tree "$EMU" --json 2>/dev/null | node -e "$ERROR_DIALOG_JS" "${DISPLAY_SIZE:-}")" || return 0
  case "$out" in
    "ours "*)
      echo "DRIVE-FAIL $1: PiDroid's own error dialog is showing: ${out#ours }" | tee -a "$DRIVE_LOG" >&2
      return 1 ;;
    "close "*)
      read -r _ x y _ <<<"$out"
      echo "drive $1: closing another app's error dialog: ${out#close * * }" >&2
      "$RC" android tap "$EMU" "$x" "$y" >/dev/null
      sleep 1 ;;
  esac
}

DRIVE_LOG="$(mktemp)"
DRIVES_DONE=" "
# Runs one DRIVE line's commands ($1: "<n> <command> ; <command> ...").
drive() {
  local n="${1%% *}" rest="${1#* }" cmd arg xy cmds
  # Whether the error-dialog check is current: it costs a tree read, so it runs again only after a
  # command that can bring a dialog up (a crash or an ANR after a tap, press or pick included).
  local dialog_checked=""
  IFS=';' read -r -a cmds <<<"$rest"
  for cmd in "${cmds[@]}"; do
    cmd="$(echo "$cmd" | sed 's/^ *//; s/ *$//')"
    arg="${cmd#* }"
    [ "$arg" = "$cmd" ] && arg=""
    echo "$(date +%T) drive $n: $cmd" >&2
    case "${cmd%% *}" in
      home|back|shade|tap|expect|'tap?'|type|key|focus|press|pick|root|passphrase)
        if [ -z "$dialog_checked" ]; then
          close_error_dialog "$n" || return 1
          dialog_checked=1
        fi ;;
    esac
    case "${cmd%% *}" in
      home|back|launch|terminate|shade|open|upload|sleep|passphrase|tap|press|pick|root) dialog_checked="" ;;
    esac
    case "${cmd%% *}" in
      home) "$RC" android press-button "$EMU" home >/dev/null ;;
      back) "$RC" android press-button "$EMU" back >/dev/null ;;
      launch) launch ;;
      terminate) "$RC" android terminate-app "$EMU" "$PACKAGE" >&2 ;;
      shade)
        # One swipe from the top edge: the notifications (a second one would open the full
        # Quick Settings over them).
        "$RC" android swipe "$EMU" 0.5 0.003 0.5 0.6 >/dev/null ;;
      tap|expect)
        if ! xy="$(wait_node "$arg")"; then
          echo "DRIVE-FAIL $n: no node \"$arg\" within 20 s" | tee -a "$DRIVE_LOG" >&2
          "$RC" android accessibility-tree "$EMU" 2>/dev/null | grep -v '^ *\(group\|other\) @' | head -80 >&2 || true
          return 1
        fi
        if [ "${cmd%% *}" = tap ]; then
          # Re-read just before the tap: a node that moved since it settled (the shade still
          # opening under a heads-up) is waited for again, at most twice.
          local again moved
          for again in 1 2; do
            [ "$(find_node "$arg" || true)" = "$xy" ] && break
            moved="$(wait_node "$arg")" || break
            xy="$moved"
          done
          echo "drive $n: tap at $xy" >&2
          # shellcheck disable=SC2086
          "$RC" android tap "$EMU" $xy >/dev/null
        fi ;;
      pick)
        # A picker's item or button that closes the picker: tapped as `tap` does, then it must
        # go away within 8 s. A tap that changed nothing (the list re-laid out under it: two
        # DocumentsUI taps were lost so on 2026-12-02) is aimed again from a fresh read, at most
        # twice; a node still there after that fails the drive.
        # Only the picker's own node counts (the app may show the picked name at once).
        local try gone pkg=""
        for try in 1 2 3; do
          if ! xy="$(wait_node "$arg")"; then
            if [ "$try" -gt 1 ]; then # gone between the checks: the picker closed
              gone=1
              break
            fi
            echo "DRIVE-FAIL $n: no node \"$arg\" within 20 s" | tee -a "$DRIVE_LOG" >&2
            return 1
          fi
          [ -n "$pkg" ] || pkg="$(node_package "$arg" || true)"
          if [ "$try" -gt 1 ] && [ -n "$pkg" ] && ! node_package "$arg" "$pkg"; then
            gone=1
            break
          fi
          echo "drive $n: pick at $xy in $pkg (try $try)" >&2
          # shellcheck disable=SC2086
          "$RC" android tap "$EMU" $xy >/dev/null
          gone=""
          # Checked soon and often: the app comes back at once when the tap worked, and
          # opens the next picker in the same folder a few seconds later, which a late check
          # would take for this one still showing (2026-12-03).
          for k in 1 2 3 4 5 6 7 8 9 10 11; do
            sleep 0.7
            if [ -n "$pkg" ]; then
              node_package "$arg" "$pkg" || { gone=1; break; }
            else
              find_node "$arg" >/dev/null || { gone=1; break; }
            fi
          done
          [ -n "$gone" ] && break
        done
        if [ -z "$gone" ]; then
          echo "DRIVE-FAIL $n: \"$arg\" still shows after 3 taps" | tee -a "$DRIVE_LOG" >&2
          return 1
        fi ;;
      root)
        # A tap on "Show roots" can be lost while the picker is still laying out, as a `pick`'s
        # can; the drawer then never opens. The button stays in the tree behind an open drawer,
        # so only the root showing tells that it opened.
        local try shown=""
        for try in 1 2 3; do
          if xy="$(wait_node "Show roots")"; then
            echo "drive $n: show roots at $xy (try $try)" >&2
            # shellcheck disable=SC2086
            "$RC" android tap "$EMU" $xy >/dev/null
          fi
          if xy="$(wait_node "$arg" 8)"; then
            shown=1
            break
          fi
        done
        if [ -z "$shown" ]; then
          echo "DRIVE-FAIL $n: no root \"$arg\" after 3 taps on \"Show roots\"" | tee -a "$DRIVE_LOG" >&2
          "$RC" android accessibility-tree "$EMU" 2>/dev/null | grep -v '^ *\(group\|other\) @' | head -80 >&2 || true
          return 1
        fi
        # shellcheck disable=SC2086
        "$RC" android tap "$EMU" $xy >/dev/null ;;
      'tap?')
        # An optional tap: nothing to do when no node matches within 6 s.
        if xy="$(wait_node "$arg" 6)"; then
          # shellcheck disable=SC2086
          "$RC" android tap "$EMU" $xy >/dev/null
        fi ;;
      type) "$RC" android type-text "$EMU" "$arg" >/dev/null ;;
      key) "$RC" android press-key "$EMU" $arg >/dev/null ;;
      focus) focus_node "$arg" 30 || {
          echo "DRIVE-FAIL $n: could not focus \"$arg\"" | tee -a "$DRIVE_LOG" >&2
          return 1
        } ;;
      press)
        # The node labelled <label> gets the keyboard focus (Tab, at most 30 presses), then
        # Enter: the accessibility focus names the button, so no coordinate can land on its
        # neighbour (a shade "Deny" tapped as "Allow once" twice on 2026-12-02).
        wait_node "$arg" >/dev/null || {
          echo "DRIVE-FAIL $n: no node \"$arg\" within 20 s" | tee -a "$DRIVE_LOG" >&2
          return 1
        }
        focus_node "$arg" 30 || {
          echo "DRIVE-FAIL $n: could not focus \"$arg\"" | tee -a "$DRIVE_LOG" >&2
          "$RC" android accessibility-tree "$EMU" 2>/dev/null | grep -v '^ *\(group\|other\) @' | head -80 >&2 || true
          return 1
        }
        "$RC" android press-key "$EMU" enter >/dev/null ;;
      passphrase)
        # The restore screen's passphrase, then Check backup, until the backup's parts are
        # listed (the keyboard sometimes drops the first characters): at most 3 tries. The
        # button under them can be below the fold, out of the tree; Tab scrolls to it. Each
        # try empties the field with Ctrl+A, Backspace: a field focused by Tab can hold its
        # cursor at the start, where Backspace deletes nothing and the retyped text joined
        # the old one (seen 2026-12-02).
        local try done=""
        for try in 1 2 3; do
          focus_node "#text-field" || continue
          "$RC" android press-key "$EMU" a --control >/dev/null
          "$RC" android press-key "$EMU" backspace >/dev/null
          sleep 1
          "$RC" android type-text "$EMU" "$arg" >/dev/null
          sleep 1
          focus_node "Check backup" || continue
          "$RC" android press-key "$EMU" enter >/dev/null
          sleep 6
          if "$RC" android accessibility-tree "$EMU" --json 2>/dev/null | node -e '
              const t = JSON.parse(require("fs").readFileSync(0, "utf8"));
              let ok = false;
              const w = n => { if (n.role === "checkbox" && (n.label ?? "").startsWith("Files")) ok = true; (n.children ?? []).forEach(w); };
              (t.roots ?? []).forEach(w);
              process.exit(ok ? 0 : 1);'; then
            done=1
            break
          fi
          echo "drive $n: the backup did not open (try $try)" >&2
        done
        if [ -z "$done" ]; then
          echo "DRIVE-FAIL $n: the restore screen did not accept the passphrase" | tee -a "$DRIVE_LOG" >&2
          "$RC" android accessibility-tree "$EMU" 2>/dev/null | grep -v '^ *\(group\|other\) @' | head -80 >&2 || true
          return 1
        fi ;;
      upload) "$RC" android upload-media "$EMU" "$ROOT/$arg" >&2 ;;
      open) "$RC" android open-url --id "$EMU" "$arg" >&2 ;;
      grant) "$RC" android permissions grant "$EMU" "$arg" --app "$PACKAGE" >&2 ;;
      sleep) sleep "$arg" ;;
      memwarn) "$RC" android simulate-memory-warning "$EMU" >&2 ;;
      *)
        echo "DRIVE-FAIL $n: unknown command \"$cmd\"" | tee -a "$DRIVE_LOG" >&2
        return 1 ;;
    esac || {
      echo "DRIVE-FAIL $n: \"$cmd\" failed" | tee -a "$DRIVE_LOG" >&2
      return 1
    }
    # Time for the screen to settle after a command that changes it (a picker's drawer closing over
    # its list is the case that needs it: the next pick would tap the drawer's scrim).
    sleep 1
  done
  echo "DRIVE-OK $n" | tee -a "$DRIVE_LOG" >&2
}

# run.cloud opened the app as it installed it, and the test APK runs nothing in that start. Let it run from the
# next one: open the link, wait for its screen (it says the flag is written), then stop the app so `launch` starts
# the Dart entry point afresh.
if [ "$SUITE" = ui ]; then
  # `only` names the journeys to run (none: all of them).
  "$RC" android open-url --id "$EMU" "pidroid-debug://ui-go${UI_ONLY:+?only=$UI_ONLY}" >&2
  wait_node "UI journeys may start" 60 >/dev/null || { echo "FAIL: pidroid-debug://ui-go did not open" >&2; exit 1; }
  "$RC" android terminate-app "$EMU" "$PACKAGE" >&2
fi

# The `ui` suite starts its tests at the launch: follow the log from before it. Follow mode
# writes one JSON object per log entry to $RAW; the filter below turns the PidroidTest entries
# into plain lines in $LOG, printed as they arrive, until SELFTEST DONE.
RAW="$(mktemp)"
"$RC" android logs "$EMU" -f --json >"$RAW" 2>&1 &
LOGS_PID=$!
RAW_SIZE=0
RAW_GREW=$SECONDS

launch
# The display size for the drives' taps (find_node), from the app's own full-screen window: its
# root node's bounds. The tree's `screen` is not used: it read 1337x2400 and 1151x2400 for a
# few seconds after the launch on a 1080x2400 emulator (2026-12-07), and a run that took that
# size aimed every drive tap at 0.81 of its x, which missed J9's `plan.txt` in the picker's
# second column (the "J9 picker flake" of plans 2f and 2g).
sleep 3
DISPLAY_SIZE="$("$RC" android accessibility-tree "$EMU" --json 2>/dev/null | node -e '
  try {
    const t = JSON.parse(require("fs").readFileSync(0, "utf8"));
    const w = (t.roots ?? []).find((n) => n.native?.packageName === process.argv[1] && n.bounds?.width > 0);
    const s = w ? { width: w.bounds.x + w.bounds.width, height: w.bounds.y + w.bounds.height } : t.screen;
    console.log(s.width + "x" + s.height);
  } catch { console.log(""); }' "$PACKAGE" || true)"
echo "display $DISPLAY_SIZE" >&2
# After the launch retries: the timeouts count from the launch that worked.
LAUNCHED=$SECONDS
if [ "$SUITE" != ui ]; then
  # Let the process start (the core init and the mock) before the deep link.
  sleep 5
  if [ -n "$AFTER_TERMINATE" ]; then
    echo "== terminate and launch again ==" >&2
    "$RC" android terminate-app "$EMU" "$PACKAGE" >&2
    sleep 2
    launch
    sleep 5
  fi
  "$RC" android open-url --id "$EMU" "pidroid-debug://selftest/$SUITE" >&2
fi

echo "== follow logcat (PidroidTest) ==" >&2
FILTER='
  const lines = require("fs").readFileSync(process.argv[1], "utf8").split("\n");
  for (const line of lines) {
    let e;
    try { e = JSON.parse(line); } catch { continue; }
    const tag = e.tag ?? e.logTag ?? "";
    const msg = e.message ?? e.msg ?? e.text ?? e.line ?? "";
    const text = typeof msg === "string" ? msg : JSON.stringify(msg);
    // Logcat threadtime text ("<date> <time> <pid> <tid> I PidroidTest: <line>") or a tagged
    // entry; either way print only <line>.
    // The UI test logs through Dart, tag `flutter` (C15).
    const m = /\sPidroidTest\s*: (.*)$/.exec(text) ?? /flutter\s*: PidroidTest (.*)$/.exec(text);
    if (m) console.log(m[1]);
    else if (tag === "PidroidTest") console.log(text);
    else if (tag === "flutter" && text.startsWith("PidroidTest ")) console.log(text.slice(12));
    // Sizes, times and peak RSS from the isolated converter (suites html and images, tag
    // PidroidConvert), as CONVERT <line>.
    else if (tag === "PidroidConvert" || /\sPidroidConvert\s*: /.test(text)) console.log("CONVERT " + text.replace(/^.*PidroidConvert\s*: /, ""));
    // How a notification action answered (ApprovalReceiver, tag Pidroid), as APPROVAL <line>.
    else if (/\sPidroid\s*: approval /.test(text) || (tag === "Pidroid" && text.startsWith("approval "))) console.log("APPROVAL " + text.replace(/^.*Pidroid\s*: /, ""));
    // A crash of the app: the Java runtime ("FATAL EXCEPTION" then "Process: <pkg>, PID: n")
    // or a native fatal signal ("Fatal signal ... (<pkg>)", debuggerd ">>> <pkg> <<<").
    else if (/Process: app\.pidroid\.debug, PID/.test(text) ||
             /Fatal signal .*\(app\.pidroid\.debug\)/.test(text) ||
             />>> app\.pidroid\.debug <<</.test(text)) console.log("CRASH " + text.trim());
    // (After the app crash check.) The isolated converter process (`<pkg>:convert`) dying or failing, which the tests expect
    // for hostile input: its fatal signal, Java crash or SELinux denials, and the platform image
    // decoder messages (as CONVERT-PROC <line>; never a failure of the run).
    else if (/app\.pidroid\.debug:convert/.test(text) || /isolated_app/.test(text) ||
             ["AndroidRuntime", "HeifDecoderImpl", "ImageDecoder", "AvifDecoder", "CrabbyAvif"].includes(tag)) console.log("CONVERT-PROC " + (tag ? tag + ": " : "") + text.trim());
  }'
# Brings the app back to the front after a failed drive left its later commands unrun: Back closes the
# notification shade, a picker or another app's screen, and the launch returns to PiDroid.
recover_app() {
  local i
  for i in 1 2 3; do
    "$RC" android press-button "$EMU" back >/dev/null || true
    sleep 1
  done
  launch
}

# Whether a failed journey or drive leaves the run going (see the header).
if [ "$SUITE" = ui ]; then KEEP_GOING="${KEEP_GOING:-1}"; else KEEP_GOING="${KEEP_GOING:-0}"; fi
PRINTED=0
FOLLOWS=0
STREAM_ENDED=
# No new test line for this long fails the run (the app is stuck, e.g. behind another app, where
# a pump waits for ever). About twice the longest gap measured in passing runs (2026-12-07, with
# the debug 10 s heartbeat; drives excluded): 28 s in `ui`, 11 s in `all`. The line at the end of
# each run prints the run's own longest gap. The measurement suites (perf, htmlperf, mmrprobe)
# were not measured and keep 300 s, as does splitprobe (one sample a minute). Keep it under run.cloud's 10-minute idle end.
case "$SUITE" in
  perf | htmlperf | mmrprobe | splitprobe) QUIET_S="${QUIET_S:-300}" ;;
  # `schedule_survives_kill` is silent from the kill until its reminder's alarm restarts the process: about 55 s.
  lifecycle | all) QUIET_S="${QUIET_S:-100}" ;;
  *) QUIET_S="${QUIET_S:-60}" ;;
esac
LAST_LINE=$SECONDS
MAX_QUIET=0  # the longest gap so far, printed at the end to keep QUIET_S honest
SEEN_LINES=0 # distinct test lines seen (a re-follow's `--tail` brings old lines again)
# --- quiet watchdog (begin) ---
# A new distinct test line: the app is not quiet. Distinct, so the lines a re-follow's `--tail`
# brings again do not count as output.
note_test_lines() {
  local seen gap
  seen=$(sort -u "$LOG" | wc -l)
  if [ "$seen" -gt "$SEEN_LINES" ]; then
    gap=$((SECONDS - LAST_LINE))
    if [ "$gap" -gt "$MAX_QUIET" ]; then MAX_QUIET=$gap; fi
    LAST_LINE=$SECONDS
    SEEN_LINES=$seen
  fi
}
# Whether the app has logged no test line for QUIET_S s. Judged only while the log stream is
# live (it wrote within 10 s; logcat writes every few seconds): while it is stalled the app's
# lines may be waiting unread, and the re-follow brings them back (`--tail`) after up to 45 s.
# Better than resetting the clock at a re-follow, which would hide an app that is really stuck
# behind a stream that keeps stalling; this way the quiet time still counts, and is judged as
# soon as the stream is live again. The ui suite's first line has its own 90 s check (below).
quiet_too_long() {
  if [ "$SUITE" = ui ] && [ "$PRINTED" -eq 0 ]; then return 1; fi
  [ $((SECONDS - RAW_GREW)) -lt 10 ] && [ $((SECONDS - LAST_LINE)) -ge "$QUIET_S" ]
}
# --- quiet watchdog (end) ---
# Stops the run at once (journey audit Part 2): the rest of the log, the app's last lines, exit 1;
# the EXIT trap deletes the emulator. The verdict is the one the end of the run would reach.
fail_fast() {
  sleep 3 # the rest of a crash report or of the failing test's lines
  node -e "$FILTER" "$RAW" >"$LOG"
  tail -n +$((PRINTED + 1)) "$LOG"
  echo "FAILED (fail-fast, $((SECONDS - LAUNCHED)) s after the launch): $1" >&2
  local gap=$((SECONDS - LAST_LINE))
  if [ "$gap" -lt "$MAX_QUIET" ]; then gap=$MAX_QUIET; fi
  echo "longest gap between test lines (drives excluded): $gap s (QUIET_S $QUIET_S)" >&2
  echo "the app's last log lines:" >&2
  grep -E 'Pidroid|pidroid|flutter|AndroidRuntime|FATAL|ActivityManager: (Kill|Process)' "$RAW" | tail -n 40 >&2 || true
  kill "$LOGS_PID" 2>/dev/null || true
  exit 1
}
while :; do
  node -e "$FILTER" "$RAW" >"$LOG"
  tail -n +$((PRINTED + 1)) "$LOG"
  note_test_lines
  PRINTED=$(wc -l <"$LOG")
  grep -q 'SELFTEST DONE' "$LOG" && break
  # A crash or a FAIL stops the run before any new drive: a DRIVE line logged after it is the
  # next test's (seen 2026-12-07: user_stop_pauses' terminate ran after kill_resume's FAIL).
  if grep -q '^CRASH ' "$LOG"; then fail_fast "$PACKAGE crashed"; fi
  if [ "$KEEP_GOING" != 1 ] && grep -q '^FAIL ' "$LOG"; then
    fail_fast "$(grep -m1 '^FAIL ' "$LOG")"
  fi
  # Each new DRIVE line, once, in order. The loop runs in this shell (input from a process
  # substitution), so fail_fast's exit ends the script.
  while read -r line; do
    n="${line#DRIVE }"
    n="${n%% *}"
    case "$DRIVES_DONE" in *" $n "*) continue ;; esac
    DRIVES_DONE="$DRIVES_DONE$n "
    if ! drive "${line#DRIVE }"; then
      # PiDroid's own error dialog is a crash or an ANR: every journey after it would meet it.
      if [ "$KEEP_GOING" != 1 ] || grep -q "PiDroid's own error dialog" "$DRIVE_LOG"; then
        fail_fast "drive $n failed: $(grep "^DRIVE-FAIL $n:" "$DRIVE_LOG" | tail -1)"
      fi
      echo "drive $n failed; its journey fails, and the run carries on" >&2
      recover_app
    fi
    # A drive can take minutes: it is not the app being quiet.
    LAST_LINE=$SECONDS
  done < <(grep '^DRIVE [0-9]' "$LOG" || true)
  # The emulator's logcat is never quiet for long (the system logs every few seconds): a
  # follower that wrote nothing for 45 s has stalled without ending (seen 2026-12-02: no line
  # for 23 minutes after a re-follow). Stop it and follow again like an ended one.
  size=$(wc -c <"$RAW")
  if [ "$size" -ne "$RAW_SIZE" ]; then
    RAW_SIZE=$size
    RAW_GREW=$SECONDS
  elif [ $((SECONDS - RAW_GREW)) -ge 45 ] && kill -0 "$LOGS_PID" 2>/dev/null; then
    echo "$(date +%T) the log stream wrote nothing for 45 s; stopping it" >&2
    kill "$LOGS_PID" 2>/dev/null || true
    wait "$LOGS_PID" 2>/dev/null || true
    RAW_GREW=$SECONDS
  fi
  if ! kill -0 "$LOGS_PID" 2>/dev/null; then
    # The follower can end while the session goes on (seen: "terminated" mid-run): follow
    # again, unless the session itself ended. A `--tail` read first brings back what was logged
    # in between (lines already seen come again: drives run once, by number); the CLI refuses
    # `--tail` together with `-f` ("--tail cannot be combined with --follow", 0.2.232).
    if [ "$FOLLOWS" -lt 10 ] && ! "$RC" android get "$EMU" --json | node -e '
        const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
        process.exit(j.releasedAt ? 0 : 1);'; then
      FOLLOWS=$((FOLLOWS + 1))
      echo "$(date +%T) the log stream ended; following again ($FOLLOWS)" >&2
      # One JSON document, written one entry per line as follow mode writes them.
      { "$RC" android logs "$EMU" --tail 1000 --json 2>&1 || true; } | node -e '
        const s = require("fs").readFileSync(0, "utf8");
        let j;
        try { j = JSON.parse(s); } catch { process.stdout.write(s); process.exit(0); }
        const list = Array.isArray(j) ? j
          : Object.values(j ?? {}).find((v) => Array.isArray(v)) ?? [j];
        for (const e of list) console.log(JSON.stringify(e));' >>"$RAW"
      "$RC" android logs "$EMU" -f --json >>"$RAW" 2>&1 &
      LOGS_PID=$!
      continue
    fi
    STREAM_ENDED=1
    break
  fi
  # The follower does not notice a session that ended (say an idle timeout): ask every 30 s.
  if [ $((SECONDS % 30)) -lt 5 ] && "$RC" android get "$EMU" --json | node -e '
      const j = JSON.parse(require("fs").readFileSync(0, "utf8"));
      process.exit(j.releasedAt ? 0 : 1);'; then
    echo "FAILED: the emulator session ended" >&2
    STREAM_ENDED=1
    break
  fi
  if quiet_too_long; then
    fail_fast "no test output for $QUIET_S s (the app is stuck, perhaps behind another app)"
  fi
  [ $((SECONDS - LAUNCHED)) -ge "$TIMEOUT_S" ] && break
  if [ "$SUITE" = ui ] && [ "$PRINTED" -eq 0 ] && [ $((SECONDS - LAUNCHED)) -ge 90 ]; then
    # The integration_test binding ran nothing without a test driver.
    echo "FAILED: no PidroidTest line within 90 s of the launch" >&2
    break
  fi
  sleep 2
done
kill "$LOGS_PID" 2>/dev/null || true
wait "$LOGS_PID" 2>/dev/null || true
echo "longest gap between test lines (drives excluded): $MAX_QUIET s (QUIET_S $QUIET_S)" >&2

if [ -n "$AFTER_TERMINATE" ]; then
  echo "== the exit record after terminate-app ==" >&2
  grep '^last exit:' "$LOG" | head -1 >&2 || echo "no last exit: line" >&2
fi
DONE="$(grep -o 'SELFTEST DONE passed=[0-9]* failed=[0-9]* expected=[0-9]*' "$LOG" | tail -1 || true)"
if [ -z "$DONE" ]; then
  if [ -n "$STREAM_ENDED" ]; then
    echo "FAILED: the log stream ended without SELFTEST DONE; its last lines:" >&2
    tail -n 20 "$RAW" >&2
    echo "the app's last log lines:" >&2
    grep -E 'Pidroid|pidroid|flutter|AndroidRuntime|FATAL|lowmemory|ActivityManager: (Kill|Process)' "$RAW" | tail -n 40 >&2 || true
  else
    echo "FAILED: no SELFTEST DONE within $TIMEOUT_S s of the launch" >&2
  fi
  exit 1
fi
if grep -q '^DRIVE-FAIL' "$DRIVE_LOG"; then
  echo "FAILED: a drive failed:" >&2
  grep '^DRIVE-FAIL' "$DRIVE_LOG" >&2
  exit 1
fi
if grep -q '^FAIL ' "$LOG" || ! echo "$DONE" | grep -q 'failed=0 '; then
  echo "FAILED: $DONE" >&2
  exit 1
fi
read -r PASSED FAILED EXPECTED < <(echo "$DONE" | sed 's/.*passed=\([0-9]*\) failed=\([0-9]*\) expected=\([0-9]*\)/\1 \2 \3/')
if [ $((PASSED + FAILED)) -ne "$EXPECTED" ]; then
  echo "FAILED: $DONE: passed + failed is not the expected $EXPECTED tests" >&2
  exit 1
fi
echo "$DONE" >&2
if [ "$SUITE" = ui ] && [ -z "${UI_SHARD_CHILD:-}" ]; then
  CARDS_OUT="${CARDS_OUT:-$ROOT/docs/perf/$(date -u +%F)-cards.md}"
  card_table "$LOG" "$(git -C "$ROOT" rev-parse --short HEAD)" >"$CARDS_OUT"
  echo "cards per test: $CARDS_OUT" >&2
fi
