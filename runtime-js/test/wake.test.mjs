// src/wake.ts: whether the Harness waits only on the user (plan 2c Task 7, owner answer 2: "No, fully pause"), and the
// wake reported to Rust for it.
import test from "node:test";
import assert from "node:assert/strict";
import { bundleNode } from "../build-plugin.mjs";
import { pathToFileURL } from "node:url";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const dir = fs.mkdtempSync(path.join(os.tmpdir(), "wake-"));
const out = path.join(dir, "wake.mjs");
await bundleNode({ entry: "src/wake.ts", out });
const { alarmAt, dueConversations, isWaitingOnUser, holdsUnsafeCall, reportedWake, parkSettled, GRACE_MS, PARK_SETTLE_MS, WAKE_RECHECK_MS } =
  await import(pathToFileURL(out).href);

const NOW = 1_000_000;

/** One `Harness.inspect()` task: a `TaskInspection` with the record fields the rule reads. */
function task(id, kind, state, { owner, checkpoint } = {}) {
  const status = state.kind === "pending" || state.kind === "blocked" ? "pending" : state.kind;
  return {
    record: {
      id,
      kind,
      conversationId: 2,
      ...(owner === undefined ? {} : { owner }),
      state: { status, ...(checkpoint === undefined ? {} : { checkpoint }) },
    },
    state,
  };
}
const running = { kind: "running" };
const sleeping = (until) => ({ kind: "sleeping", ...(until === undefined ? {} : { until }) });
const waitingOn = (...on) => ({ kind: "waiting", on });
const inspection = (...tasks) => ({ scheduling: "running", tasks, submissions: [] });
const safe = { phase: "execute", arguments: {}, replay: "safe" };
const unsafe = { phase: "execute", arguments: {}, replay: "unsafe" };

// The turn: a generation (5) waiting on the codemode call (10) it issued.
const generation = task(5, "pi.generation", waitingOn(10));
const codemode = (state = running) => task(10, "pi.tool", state, { owner: 5, checkpoint: safe });
const nestedCall = (id, state, owner = 10, checkpoint = safe) => task(id, "pi.tool", state, { owner, checkpoint });
const none = new Set();

test("waiting_on_user_cases", () => {
  // Codemode running, its nested call parked at the gate (sleeping, no deadline): waits on the user.
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, sleeping())), none, NOW), true);
  // The nested call running (its request in flight): working.
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, running)), none, NOW), false);
  // A tool whose host call waits on a card (Rust's `blocked` set): waits on the user.
  assert.equal(isWaitingOnUser(inspection(generation, codemode()), new Set(["10"]), NOW), true);
  // The same nested call running, but blocked on its card: waits.
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, running)), new Set(["11"]), NOW), true);
  // A generation running beside a parked call (another conversation's turn streams): working.
  const streaming = task(20, "pi.generation", running);
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, sleeping()), streaming), none, NOW), false);
  // A pending task (the next scheduling pass runs it): working.
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, sleeping()), task(30, "pi.tool", { kind: "pending", migrates: false })), none, NOW), false);
  // A sleep due in 60 s (inside the grace window, so the process stays up for it): working.
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, sleeping(NOW + 60_000))), none, NOW), false);
  // A sleep past the grace window does not hold it up.
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, sleeping(NOW + GRACE_MS + 1))), none, NOW), true);
  // A tool waiting on a nested task that sleeps (a nested call of a nested call, parked at its gate): waits.
  const inner = nestedCall(12, sleeping(), 11);
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, running), inner), none, NOW), true);
  // ... but not once that inner call runs.
  assert.equal(isWaitingOnUser(inspection(generation, codemode(), nestedCall(11, running), nestedCall(12, running, 11)), none, NOW), false);
  // No tasks: idle, not waiting on anyone.
  assert.equal(isWaitingOnUser(inspection(), none, NOW), false);
  // A running tool with no nested call and no card (a script spinning, a fetch in flight): working, never vacuous.
  assert.equal(isWaitingOnUser(inspection(generation, codemode()), none, NOW), false);
  // A running task that is not a tool or an extension run (a compaction, a hook task): working, even blocked.
  assert.equal(isWaitingOnUser(inspection(task(40, "pi.compaction", running)), new Set(["40"]), NOW), false);
  // A top-level call parked at its gate (sleeping, the generation waiting on it): waits.
  assert.equal(isWaitingOnUser(inspection(generation, codemode(sleeping())), none, NOW), true);
});

test("ext_run_tasks_hold_or_release_the_agent", () => {
  // An extension run (`pidroid.ext-run`, src/runs) that runs its handler is work: the agent stays up, even
  // beside a call parked on the user.
  const run = (state) => task(50, "pidroid.ext-run", state);
  assert.equal(isWaitingOnUser(inspection(run(running)), none, NOW), false);
  assert.equal(isWaitingOnUser(inspection(generation, codemode(sleeping()), run(running)), none, NOW), false);
  // A run parked on a signal alone (a dialog waiting for its answer: sleeping, no deadline) waits on the user.
  assert.equal(isWaitingOnUser(inspection(run(sleeping())), none, NOW), true);
  assert.equal(isWaitingOnUser(inspection(generation, codemode(sleeping()), run(sleeping())), none, NOW), true);
  // A running run whose host call waits on an approval card (Rust's `blocked` set) waits on the user too: a close
  // turns it `pending`, and its phase reruns from the top once the agent reopens for the answer.
  const blocked = new Set(["50"]);
  assert.equal(isWaitingOnUser(inspection(run(running)), blocked, NOW), true);
  assert.equal(isWaitingOnUser(inspection(generation, codemode(sleeping()), run(running)), blocked, NOW), true);
  // ... but not beside work, nor when another task's call is the one waiting.
  assert.equal(isWaitingOnUser(inspection(task(20, "pi.generation", running), run(running)), blocked, NOW), false);
  assert.equal(isWaitingOnUser(inspection(run(running)), new Set(["10"]), NOW), false);
  // It is not a tool call, so it never counts as one that a close would interrupt.
  assert.equal(holdsUnsafeCall(inspection(run(running))), false);
});

test("holds_unsafe_call", () => {
  // Closing turns every running call `pending`; a replay-unsafe one then ends `interrupted` (pi-durable
  // `dist/harness/tool.js` L134–169), so PiDroid never suspends while one runs (owner answer 6).
  assert.equal(holdsUnsafeCall(inspection(generation, codemode(), nestedCall(11, sleeping()))), false);
  assert.equal(holdsUnsafeCall(inspection(generation, codemode(), nestedCall(11, running, 10, unsafe))), true);
  // A parked unsafe call runs no code at a restart (README L426): fine.
  assert.equal(holdsUnsafeCall(inspection(generation, codemode(), nestedCall(11, sleeping(), 10, unsafe))), false);
  // A call before its execute phase (`call`, at its gate) runs no tool code on recovery: fine.
  assert.equal(holdsUnsafeCall(inspection(task(10, "pi.tool", running, { owner: 5, checkpoint: { phase: "call" } }))), false);
  // A running call with no checkpoint read: unknown, so unsafe.
  assert.equal(holdsUnsafeCall(inspection(task(10, "pi.tool", running, { owner: 5 }))), true);
});

test("reported_wake", () => {
  assert.deepEqual(reportedWake({ active: true, at: 5 }, true), { active: false, at: 5 });
  assert.deepEqual(reportedWake({ active: true }, true), { active: false, at: undefined });
  const wake = { active: true, at: 5 };
  assert.equal(reportedWake(wake, false), wake);
  assert.equal(WAKE_RECHECK_MS, 15_000);
  assert.equal(GRACE_MS, 120_000);
});

test("park_settled", () => {
  // The gate's `ask` returns before the park commits: the call is still running until `parkAtGate` stores it.
  assert.equal(parkSettled(inspection(generation, codemode(), nestedCall(11, running)), "11"), false);
  assert.equal(parkSettled(inspection(generation, codemode(), nestedCall(11, sleeping())), "11"), true);
  // Gone already (a deny that ended it, or a close): nothing left to wait for.
  assert.equal(parkSettled(inspection(generation, codemode()), "11"), true);
  // The look-ups are short and end well inside the 15 s backstop.
  assert.ok(PARK_SETTLE_MS.length > 0 && PARK_SETTLE_MS.reduce((a, b) => a + b, 0) < WAKE_RECHECK_MS);
});

test("alarm_at_is_the_earliest_schedule_sleep", () => {
  const schedule = (id, until) => task(id, "pidroid.schedule", sleeping(until));
  assert.equal(
    alarmAt(inspection(schedule(1, 9_000), schedule(2, 5_000), task(3, "pi.tool", sleeping(1_000)))),
    5_000,
  );
  assert.equal(alarmAt(inspection(task(3, "pi.tool", sleeping(1_000)))), null);
  assert.equal(alarmAt(inspection(task(4, "pidroid.schedule", running), schedule(5, undefined))), null);
  assert.equal(alarmAt(inspection()), null);
});

test("a held schedule is a must-fire time only when its hold ends", () => {
  const held = task(1, "pidroid.schedule", sleeping(9_000), { checkpoint: { phase: "deliver", held: 2 } });
  held.record.input = { dueAt: 5_000 };
  assert.equal(alarmAt(inspection(held)), 5_000 + 24 * 3_600_000);
  assert.equal(alarmAt(inspection(held, task(2, "pidroid.schedule", sleeping(20_000)))), 20_000);
});

test("due_conversations_are_those_with_work_that_runs_soon", () => {
  const of = (conversationId, t) => ({ ...t, record: { ...t.record, conversationId } });
  const atGate = id => {
    const t = task(id, "pi.tool", { kind: "pending", migrates: false });
    return { ...t, record: { ...t.record, state: { status: "sleeping", checkpoint: { phase: "call" }, signals: [] } } };
  };
  const found = dueConversations(
    inspection(
      of(2, task(1, "pi.generation", { kind: "pending", migrates: false })),
      of(3, task(2, "pidroid.schedule", sleeping(NOW - 5))),
      of(4, task(3, "pidroid.schedule", sleeping(NOW + GRACE_MS))),
      of(5, task(4, "pidroid.schedule", sleeping(NOW + GRACE_MS + 1))),
      // A turn parked on a card or a question goes on once it is answered, and the answer waits for the model.
      of(6, task(5, "pi.generation", waitingOn(6))),
      of(6, task(6, "pi.tool", sleeping(), { owner: 5 })),
      of(7, task(7, "pi.generation", waitingOn(8, 9))),
      of(7, task(8, "pi.tool", sleeping(), { owner: 7 })),
      of(7, task(9, "pi.tool", { kind: "pending", migrates: false }, { owner: 7 })),
      of(8, task(10, "pi.generation", sleeping(NOW + GRACE_MS))),
      of(9, task(11, "pi.generation", sleeping(NOW + GRACE_MS + 1))),
      // Schedules and extension runs wait for the model themselves, where they send their message.
      of(10, task(12, "pidroid.schedule", { kind: "pending", migrates: false })),
      of(11, task(13, "pidroid.ext-run", { kind: "pending", migrates: false })),
      of(2, task(14, "pi.tool", running)),
      // As `inspect()` shows a call parked at its gate when the Harness has just opened.
      of(12, atGate(15)),
    ),
    NOW,
  );
  assert.deepEqual([...found], [2, 7, 8]);
  // Its answer, about to be delivered, makes it go on; an extension run's answer does not reach a model by itself.
  const parked = inspection(of(1, atGate(1)), of(2, task(2, "pi.tool", sleeping())), of(3, atGate(3)), of(4, task(4, "pidroid.ext-run", sleeping())));
  assert.deepEqual([...dueConversations(parked, NOW, new Set(["1", "2", "4", "9"]))], [1, 2]);
});
