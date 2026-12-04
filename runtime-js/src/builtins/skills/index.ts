// The `skills` built-in (plan 2d Task 3; spec §7.7 L532, L539–541): the `skills` system-prompt section, listing the
// built-in skills (`dist/skills.json`, always on) and the user's skills under `/files/skills` that Rust's review record
// reports on (owner answer 2). The model reads a listed skill's files with the ordinary `read` tool.
//
// Upstream: pi-coding-agent 1.8.0 (latest, `npm view`, 2026-12-04). The section text is `formatSkillsForPrompt` for a
// `read` tool (`dist/core/skills.js` L283–308) with its `escapeXml` (L309–316), moved here from the `docs` built-in
// unchanged; name clashes follow `loadSkills`' first-wins pass (L321–358). Discovery is the Task 1 port
// (`discover.ts`), run over PiDroid's `VfsExecutionEnv`.
//
// Differences from upstream (plan 2d "Where PiDroid differs from Pi"; `test/skills.test.mjs` checks the section
// against upstream's recorded text):
// - no leading "\n\n": Durable tags the section (`<skills>\n…\n</skills>`), so the text starts at its first line;
// - descriptions are cut at 1024 characters (`MAX_DESCRIPTION_LENGTH`), which upstream only warns about;
// - only reviewed user skills that are on are listed, at most `MAX_LISTED_SKILLS`, built-ins first, then by name;
// - only skills that are on compete for a name (`resolveIndex`): an unreviewed or turned-off skill never hides one;
// - user skills are `/files/skills/<dir>/SKILL.md`, one level deep (plan 2d F5); deeper ones are not listed;
// - re-rendered per request from a cached discovery (Durable re-renders sections before each request and resends
//   only what changed: pi-durable README "System Prompt"), not loaded once at startup.
//
// The cache holds only the discovery (names, descriptions, paths), each skill's text bound to the hash Rust gave its
// directory both before and after the text was read (`scan`). It is dropped by Durable's own `ExecutionEnv.watch` on
// `/files/skills` (pi-durable 1.7.0 `dist/env/index.d.ts` L61–96, L211; the pattern of upstream's own
// `testing/env-conformance.js` L259–265, which watches a skills tree), watched before each scan so no change is
// missed; a `failed` or `overflow` change drops it too. Which user skills are on is never cached: every render asks
// Rust (`skills_check`), and lists a user skill only when Rust reports it on under the very hash its text is bound to.
// A skill on under another hash (a change the watch has not reported yet, or a change and a change back) drops the
// cache and rescans before the section is rendered. So the watch only saves work; it is not what keeps unreviewed
// text out. The record generation `skills_check` returns (plan 2d F8) is not used: there is no state cache for it to
// invalidate.
//
// Settings: after each scan, and at a request whose clash winners changed, the discovered index goes to Rust
// (`ui_skills`), with each name clash's winner among the skills that are on (`takenBy`, plan 2d F6). The scan runs
// at boot (`primeSkills`) and again whenever the watch reports a change, so Settings follows the files without a
// request (Task 2 review M9). A record change that moves a clash's winner reaches Settings at the next scan or request.
//
// Core-only by design (plan 2d F15; the 2c Audit table): `yaml` (bundled), `VfsExecutionEnv`, `dist/skills.json` and
// the host calls `skills_check` / `ui_skills`, which Rust answers only for `ext: "skills"`. The listing filter is UX,
// not a boundary (plan 2d "Security"): Rust's broker decides every read and write, and skill files grant nothing.
import { BACKGROUND_CONTEXT, type Context } from "@earendil-works/chord/context";
import { defineExtension, section } from "@earendil-works/pi-durable";
import type { ExecutionEnv, FileChange, FileWatcher } from "@earendil-works/pi-durable/env";
import skillsJson from "../../../dist/skills.json";
import { hostCall } from "../../host.ts";
import { DEFAULT_CWD, VfsExecutionEnv } from "../../vfs-env.ts";
import { discoverSkills } from "./discover.ts";
import { MAX_DESCRIPTION_LENGTH, type Skill, type SkillDiagnostic } from "./format.ts";

/** Where the user's skills live: `/files/skills/<dir>/SKILL.md`. */
export const USER_SKILLS = "/files/skills";
/** Skills listed in the prompt at most: built-ins first, then by name. */
export const MAX_LISTED_SKILLS = 100;
/** The caller name Rust's skill host functions require. */
const SKILLS_EXT = "skills";
/** `ui_skills` caps (Rust's `MAX_UI_SKILLS_BYTES`, `MAX_DIAGNOSTICS`, `MAX_DIAGNOSTIC_CHARS`). */
const MAX_UI_BYTES = 512 * 1024;
const MAX_UI_DIAGNOSTICS = 32;
const MAX_DIAGNOSTIC_CHARS = 300;
/** A skill directory's limits (Rust's `SKILL_RULES`), which bound the scripts count's walk. */
const MAX_SKILL_FILES = 256;
const MAX_SKILL_DEPTH_SEGMENTS = 8;
/** A directory name Rust accepts as `/files/skills/<dir>` (`is_segment`). */
const SEGMENT = /^[A-Za-z0-9._-]{1,64}$/;

/** pi-coding-agent's `escapeXml` (`dist/core/skills.js` L309–316): `& < > " '`. */
function escapeXml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&apos;");
}

/** `s` cut to at most `max` characters (code points, never half a surrogate pair). */
function cutChars(s: string, max: number): string {
  if (s.length <= max) return s;
  return Array.from(s).slice(0, max).join("");
}

/**
 * The `skills` section's text for `skills`, or `undefined` (no section) when none is visible. Upstream's
 * `formatSkillsForPrompt` (`skills.js` L283–308), `read` variant: skills with `disableModelInvocation` are left out
 * (L284), and each `location` is the skill's `filePath`. Two differences: no leading "\n\n" (the section is tagged) and
 * descriptions cut at 1024 characters.
 */
export function skillsSection(skills: readonly Skill[]): string | undefined {
  const visible = skills.filter(s => !s.disableModelInvocation);
  if (visible.length === 0) return undefined;
  const lines = [
    "The following skills provide specialized instructions for specific tasks.",
    "Use the read tool to load a skill's file when the task matches its description.",
    "Resolve relative paths against the skill's directory (parent of SKILL.md). Use absolute paths in tool calls.",
    "",
    "<available_skills>",
  ];
  for (const skill of visible) {
    lines.push("  <skill>");
    lines.push(`    <name>${escapeXml(skill.name)}</name>`);
    lines.push(`    <description>${escapeXml(cutChars(skill.description, MAX_DESCRIPTION_LENGTH))}</description>`);
    lines.push(`    <location>${escapeXml(skill.filePath)}</location>`);
    lines.push("  </skill>");
  }
  lines.push("</available_skills>");
  return lines.join("\n");
}

/** The built-in skills, generated at build time into `/resources/skills/<name>/` (`dist/skills.json`). */
const BUILTINS: readonly Skill[] = (skillsJson as { name: string; description: string; location: string }[]).map(s => {
  const baseDir = s.location.slice(0, s.location.lastIndexOf("/"));
  return {
    name: s.name,
    description: s.description,
    filePath: s.location,
    baseDir,
    disableModelInvocation: false,
    source: "builtin",
    dir: baseDir.slice(baseDir.lastIndexOf("/") + 1),
  };
});

const byName = (a: Skill, b: Skill): number => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);

/**
 * Upstream's first-wins pass (`loadSkills`, `skills.js` L321–358) over `skills` in precedence order (built-ins, then
 * user skills in discovery order; Task 7 adds extension skills last), with one divergence (controller ruling on Task 3,
 * plan 2d "Where PiDroid differs from Pi"): only skills that are on (`isOn`: built-ins, and user skills Rust's record
 * reports reviewed and on) compete. Upstream has no review, so every loaded skill competes there; here an unreviewed
 * or turned-off skill never hides an on one, and shows its own state in Settings, not "Name taken". Among on skills
 * the first of each name wins, and every later one is `takenBy` it. `on` is the winners, `disableModelInvocation`
 * skills included, for the composer's picker (Task 4); `listed` is what the prompt lists: `on` without those, built-ins
 * first, then by name, at most `MAX_LISTED_SKILLS`.
 */
export function resolveIndex(
  skills: readonly Skill[],
  isOn: (skill: Skill) => boolean,
): { listed: Skill[]; on: Skill[]; takenBy: Map<Skill, Skill> } {
  const winners = new Map<string, Skill>();
  const takenBy = new Map<Skill, Skill>();
  for (const skill of skills) {
    if (!isOn(skill)) continue;
    const winner = winners.get(skill.name);
    if (winner === undefined) winners.set(skill.name, skill);
    else takenBy.set(skill, winner);
  }
  const on = skills.filter(s => isOn(s) && !takenBy.has(s));
  const visible = on.filter(s => !s.disableModelInvocation);
  const listed = [...visible.filter(s => s.source === "builtin"), ...visible.filter(s => s.source !== "builtin").sort(byName)];
  return { listed: listed.slice(0, MAX_LISTED_SKILLS), on, takenBy };
}

/** What `skills_check` says of one directory: its hash (`null` past a cap) and its state code. */
type Checked = { hash: string | null; state: string };

/**
 * What the built-in reads and calls, replaceable in tests only (`debugSkillsDeps`): the skills root, the environment
 * it is read through, `skills_check` and `ui_skills`.
 */
export type SkillsDeps = {
  root: string;
  env(): ExecutionEnv;
  check(dirs: readonly string[]): Promise<{ dir: string; hash: string | null; state: string }[]>;
  ui(payload: unknown): Promise<unknown>;
};

/** `skills_check` takes at most this many dirs per call (Rust's `MAX_CHECK_DIRS`). */
const MAX_CHECK_DIRS = 256;

const DEFAULT_DEPS: SkillsDeps = {
  root: USER_SKILLS,
  // The VFS, naming no tool call.
  env: () => new VfsExecutionEnv(DEFAULT_CWD),
  check: async dirs => (await hostCall<{ skills: { dir: string; hash: string | null; state: string }[] }>("skills_check", { ext: SKILLS_EXT, dirs })).skills,
  ui: payload => hostCall("ui_skills", payload),
};
let deps: SkillsDeps = DEFAULT_DEPS;

/**
 * One scan of `/files/skills`: the user skills (one level deep), their diagnostics and scripts counts, and the hash
 * each one's text is bound to. `skills` holds every skill found (for Settings); `hashes` only those whose text was
 * read between two `skills_check` calls that gave the same hash (Important 1 of the Task 3 review). Only those can be
 * listed, and only while Rust reports that same hash on. `complete` says every skill found got a hash.
 */
type Discovered = { skills: Skill[]; diagnostics: SkillDiagnostic[]; scripts: Map<Skill, number>; hashes: Map<Skill, string>; complete: boolean };

/** The last scan, while the watch vouches for it. */
let cache: Discovered | undefined;
/** The scan in progress, which concurrent renders share. */
let scanning: Promise<Discovered> | undefined;
/** Moves on every reported change; a scan that saw it move is not cached. */
let epoch = 0;
/** The watch on `/files/skills`, once one is running. */
let watcher: FileWatcher | undefined;
/** Set by `stopSkills`: nothing starts after it. */
let stopped = false;
/** The `ui_skills` push Rust last accepted. */
let lastPushed: string | undefined;

/** `skills_check` for `dirs`, in calls of at most 256: each dir's answer (a dir that is gone has none). A failed call
 * answers nothing for its dirs, so their skills are not on (closed). */
async function check(dirs: readonly string[]): Promise<Map<string, Checked>> {
  const out = new Map<string, Checked>();
  for (let i = 0; i < dirs.length; i += MAX_CHECK_DIRS) {
    try {
      for (const c of await deps.check(dirs.slice(i, i + MAX_CHECK_DIRS))) out.set(c.dir, { hash: c.hash, state: c.state });
    } catch {
      // Closed: none of these is on.
    }
  }
  return out;
}

/** Drops the cache and scans again in the background, so Settings follows the files without a request. */
function changed(change: FileChange, from: FileWatcher | undefined): void {
  epoch++;
  cache = undefined;
  // A failed watch reports nothing more: the next scan starts a new one.
  if (change.kind === "failed" && watcher === from) watcher = undefined;
  refresh();
}

/** Starts the watch unless one runs (watch first, then load: no change made during the scan is missed). */
async function ensureWatch(): Promise<void> {
  if (watcher !== undefined || stopped) return;
  let started: FileWatcher | undefined;
  const res = await deps.env().watch(
    [{ path: deps.root, recursive: true, exclude: { hidden: true, names: ["node_modules"] } }],
    change => changed(change, started),
    BACKGROUND_CONTEXT,
  );
  // Without a watch (for example past the VFS's watch budget) nothing is cached: every request scans.
  if (!res.ok) return;
  started = res.value;
  if (stopped) {
    await started.stop(BACKGROUND_CONTEXT).catch(() => {});
    return;
  }
  watcher = started;
}

/** Files under `dir` whose names do not end `.js`: scripts PiDroid cannot run (plan 2d Copy, "Scripts note"). */
async function countScripts(env: ExecutionEnv, dir: string): Promise<number> {
  let count = 0;
  let seen = 0;
  async function walk(d: string, depth: number): Promise<void> {
    const listed = await env.listDir(d, BACKGROUND_CONTEXT);
    if (!listed.ok) return;
    for (const entry of listed.value) {
      if (++seen > MAX_SKILL_FILES) return;
      if (entry.kind === "file" && !entry.name.endsWith(".js")) count++;
      else if (entry.kind === "directory" && depth < MAX_SKILL_DEPTH_SEGMENTS) await walk(`${d}/${entry.name}`, depth + 1);
    }
  }
  await walk(dir, 2);
  return count;
}

/** Whether `name` is a directory name Rust accepts as `<root>/<dir>` (`is_segment`). */
const nameable = (name: string): boolean => SEGMENT.test(name) && name !== "." && name !== "..";

/**
 * Reads the skills root: the skills one level deep, in directories Rust can name, each skill's text bound to a hash.
 * Rust hashes every candidate directory before the read and every skill directory after it; a skill's text is kept for
 * listing only when both hashes are the same, and that hash is stored with it. A write during the read changes the
 * second hash, so its text is never bound to a hash it was not read under.
 */
async function scan(): Promise<Discovered> {
  const env = deps.env();
  const root = deps.root;
  const top = await env.listDir(root, BACKGROUND_CONTEXT);
  const candidates = top.ok ? top.value.filter(e => e.kind === "directory" && nameable(e.name)).map(e => `${root}/${e.name}`) : [];
  const before = await check(candidates);
  const found = await discoverSkills(env, root, BACKGROUND_CONTEXT, "user");
  const skills = found.skills.filter(s => !s.dir.includes("/") && nameable(s.dir));
  const after = await check(skills.map(s => s.baseDir));
  const hashes = new Map<Skill, string>();
  for (const s of skills) {
    const h = before.get(s.baseDir)?.hash;
    if (typeof h === "string" && after.get(s.baseDir)?.hash === h) hashes.set(s, h);
  }
  const scripts = new Map<Skill, number>();
  for (const s of skills) scripts.set(s, await countScripts(env, `${s.baseDir}/scripts`));
  return { skills, diagnostics: found.diagnostics, scripts, hashes, complete: hashes.size === skills.length };
}

/** The discovered user skills: the cache, or a scan (pushed to Settings once done). */
function discovered(): Promise<Discovered> {
  if (cache !== undefined) return Promise.resolve(cache);
  if (scanning === undefined) {
    const run = async (): Promise<Discovered> => {
      await ensureWatch().catch(() => {});
      const started = epoch;
      const found = await scan();
      // A scan that overlapped a change, or bound some text to no hash, is used once and not kept.
      if (started === epoch && watcher !== undefined && found.complete) cache = found;
      await push(found, await check(found.skills.map(s => s.baseDir)), true);
      return found;
    };
    scanning = run().finally(() => {
      scanning = undefined;
    });
  }
  return scanning;
}

/** Drops the cache and scans afresh, after any scan already running (which may predate a change). */
async function rescan(): Promise<Discovered> {
  await scanning?.catch(() => undefined);
  epoch++;
  cache = undefined;
  return discovered();
}

/** Scans in the background (a change while scanning starts the next one). */
function refresh(): void {
  if (stopped) return;
  void (scanning ?? Promise.resolve())
    .catch(() => undefined)
    .then(() => (cache === undefined && !stopped ? discovered() : undefined))
    .catch(() => {});
}

/** One `ui_skills` row. */
type Row = {
  name: string;
  description: string;
  dir: string;
  source: Skill["source"];
  diagnostics: string[];
  scripts: number;
  takenBy: { source: Skill["source"]; name?: string; extension?: string } | null;
};

/**
 * Whether `skill` is on: a built-in, or a user skill Rust reports on now, whose text was read under the very hash Rust
 * reports (so the text listed is the text the user reviewed).
 */
const isOnIn =
  (found: Discovered, states: ReadonlyMap<string, Checked>) =>
  (skill: Skill): boolean => {
    if (skill.source === "builtin") return true;
    const now = states.get(skill.baseDir);
    return now?.state === "on" && typeof now.hash === "string" && found.hashes.get(skill) === now.hash;
  };

/** Whether a user skill Rust reports on has text bound to another hash (or none): the cache is stale for it. */
const stale = (found: Discovered, states: ReadonlyMap<string, Checked>): boolean =>
  found.skills.some(s => {
    const now = states.get(s.baseDir);
    return now?.state === "on" && found.hashes.get(s) !== now.hash;
  });

/** Settings' rows for `found`, given Rust's states: built-ins, then user skills; each clash's loser names its winner. */
function rows(found: Discovered, states: ReadonlyMap<string, Checked>, compact: boolean): Row[] {
  const all = [...BUILTINS, ...found.skills];
  const { takenBy } = resolveIndex(all, isOnIn(found, states));
  return all.map(s => {
    const winner = takenBy.get(s);
    return {
      name: s.name,
      description: cutChars(s.description, compact ? 128 : MAX_DESCRIPTION_LENGTH),
      dir: s.baseDir,
      source: s.source,
      diagnostics: compact
        ? []
        : found.diagnostics
            .filter(d => d.path === s.filePath)
            .slice(0, MAX_UI_DIAGNOSTICS)
            .map(d => cutChars(d.message, MAX_DIAGNOSTIC_CHARS)),
      scripts: found.scripts.get(s) ?? 0,
      takenBy:
        winner === undefined
          ? null
          : winner.source === "user"
            ? { source: "user", name: winner.name }
            : winner.source === "extension"
              ? { source: "extension", extension: winner.extension }
              : { source: "builtin" },
    };
  });
}

const utf8Length = (s: string): number => new TextEncoder().encode(s).length;

/**
 * Pushes Settings' rows for `found` to Rust. `always` (after every scan) pushes even unchanged rows: Rust merges each
 * push with the record and the files' current hashes, so a push after a file change shows `Changed since review`.
 * Otherwise (each request) it pushes only when the rows changed, which a record change can do, since which skills are
 * on decides each clash's winner.
 */
async function push(found: Discovered, states: ReadonlyMap<string, Checked>, always: boolean): Promise<void> {
  let json = JSON.stringify({ ext: SKILLS_EXT, skills: rows(found, states, false) });
  // Within Rust's cap: shorter descriptions and no diagnostics, if need be.
  if (utf8Length(json) > MAX_UI_BYTES) json = JSON.stringify({ ext: SKILLS_EXT, skills: rows(found, states, true) });
  if (!always && json === lastPushed) return;
  try {
    await deps.ui(JSON.parse(json));
    lastPushed = json;
  } catch {
    // A refused push changes nothing in Rust; the next one tries again.
    lastPushed = undefined;
  }
}

/**
 * The skills index: `on` (every skill that is on, for the composer's picker) and `listed` (what the prompt lists).
 * Built-ins first, then user skills Rust reports on now with the hash their text was read under; a name clash is
 * first-wins (built-ins win, owner answer 8; Task 7 adds extension skills after user skills, owner answer 1). See
 * `resolveIndex`. When Rust reports a skill on under a hash its cached text is not bound to (the files changed and the
 * watch has not said so yet, or changed back: ABA), the cache is dropped and the root scanned again, once; a skill
 * still unbound after that is not on.
 */
export async function skillIndex(_context: Context): Promise<{ listed: Skill[]; on: Skill[] }> {
  let found = await discovered();
  let states = await check(found.skills.map(s => s.baseDir));
  if (stale(found, states)) {
    found = await rescan();
    states = await check(found.skills.map(s => s.baseDir));
  }
  // Settings follows a record change that moves a clash's winner from the next request on.
  await push(found, states, false);
  const { listed, on } = resolveIndex([...BUILTINS, ...found.skills], isOnIn(found, states));
  return { listed, on };
}

/** The section, for every request. */
async function render(_input: unknown, context: Context): Promise<string | undefined> {
  return skillsSection((await skillIndex(context)).listed);
}

/** Scans once at boot, so Settings lists the skills before the first request (Task 2 review M9). */
export function primeSkills(): void {
  stopped = false;
  refresh();
}

/** Stops the watch as the runtime closes; nothing scans after it. */
export async function stopSkills(): Promise<void> {
  stopped = true;
  const w = watcher;
  watcher = undefined;
  cache = undefined;
  lastPushed = undefined;
  if (w !== undefined) await w.stop(BACKGROUND_CONTEXT).catch(() => {});
}

/**
 * Test-only: replaces what the built-in reads and calls (`deps` over `DEFAULT_DEPS`; none restores the defaults), after
 * stopping any watch and clearing the cache, so a Node test can force a race deterministically.
 */
export async function debugSkillsDeps(partial?: Partial<SkillsDeps>): Promise<void> {
  await stopSkills();
  await scanning?.catch(() => undefined);
  deps = partial === undefined ? DEFAULT_DEPS : { ...DEFAULT_DEPS, ...partial };
  epoch++;
  stopped = false;
}

export const Skills = defineExtension({ name: "skills", sections: [section("skills", render)] });
