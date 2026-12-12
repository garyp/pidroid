// The `skills` built-in (plan 2d Task 3; spec §7.7 L532, L539–541): the `skills` system-prompt section, listing the
// built-in skills (the boot value `builtinSkills`, always on) and the user's skills under `/files/skills` that Rust's review record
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
// What a user skill that is on lists comes from Rust alone: every render asks Rust (`skills_check`) about each skill
// directory, and for one that is on Rust returns its SKILL.md text from the very read its hash was computed over
// (`skillMd`). The listed name and description are parsed from that text (`skillFromText`), never from the built-in's
// own read, so the text listed is the text the user reviewed, however the files change around the request.
//
// The built-in's own discovery (names, descriptions, diagnostics, scripts counts) serves Settings, which also shows
// skills that are not on, and says which directories to ask Rust about. It is cached, and the cache is dropped by
// Durable's own `ExecutionEnv.watch` on `/files/skills` (pi-durable 1.8.0 `dist/env/index.d.ts` L61–96, L222; the
// pattern of upstream's own `testing/env-conformance.js` L259–265, which watches a skills tree), watched before each
// scan so no change is missed; a `failed` or `overflow` change drops it too. The watch is only a hint for when to look
// again: a directory added since the last scan is not asked about (not listed) until the next one. The record
// generation `skills_check` returns (plan 2d F8) is not used: there is no state cache for it to invalidate.
//
// Settings: after each scan, and at a request whose clash winners changed, the discovered index goes to Rust
// (`ui_skills`), with each name clash's winner among the skills that are on (`takenBy`, plan 2d F6). The scan runs
// at boot (`primeSkills`) and again whenever the watch reports a change, so Settings follows the files without a
// request (Task 2 review M9). A record change made in Settings (`skillsChanged`, called by Rust) pushes again at once,
// so a clash's new winner shows without a request. Skills found but not listed reach Settings as `problems`.
//
// `propose_skill` (plan 2d Task 6, owner answer 3): the agent drafts a skill under `/workspace/skill-drafts/<name>/`
// and proposes it; Rust (`skill_propose`, core/pidroid-core/src/skills.rs) snapshots the draft and stages it with the
// Inbox card, and only the user's Add there writes it. Built as `propose_extension` is (extension-install/index.ts): a
// pi-durable `defineTool` with `replay: "unsafe"` (a call cut off by a restart ends `interrupted` instead of proposing
// twice), declaring `read /fs/workspace/…` on the draft so Rust reads it under the call's lease. The draft is the Agent
// Skills layout pi-coding-agent 1.8.0 documents (`docs/skills.md` "Create a skill": `SKILL.md` with `name` and
// `description` frontmatter, plus `scripts/`, `references/`, `assets/`); the name is checked with upstream's
// `validateName` (`dist/core/skills.js` L61–75, ported in format.ts) before Rust checks it again. One difference: the
// frontmatter `name` must equal the folder name, which upstream only recommends (`docs/skills.md` L83).
//
// Extension skills (plan 2d Task 7, owner answers 1 and 11): an installed extension ships skills the Pi package way
// (`pi.skills`, or its `skills/` folder; Rust finds them in the pinned snapshot, core/pidroid-core/src/ext/skills.rs).
// Every render asks Rust which skill directories the active versions have (`skills_extension_dirs`) and loads each as
// one skill root at its real path, `/extensions/<extension>/<version>/<root>`, so the model reads the skill in place.
// They come after the user's skills (built-in > user > extension; between two extensions, the one whose name sorts
// first). No watch is needed: an installed version never changes, so each directory is read once
// (`extensionFound`), and Rust calls `skillsChanged` on install and activation.
//
// Core-only by design (plan 2d F15; the 2c Audit table): `yaml` (bundled), `VfsExecutionEnv`,
// `declareCapabilities`/`fsRequest`, and the host calls `skills_check` / `ui_skills` / `skill_propose` /
// `skills_extension_dirs`, which Rust answers only for `ext: "skills"`. The listing filter is UX,
// not a boundary (plan 2d "Security"): Rust's broker decides every read and write, and skill files grant nothing.
import { BACKGROUND_CONTEXT, type Context } from "@earendil-works/chord/context";
import { defineExtension, defineTool, section } from "@earendil-works/pi-durable";
import type { ExecutionEnv, FileChange, FileWatcher } from "@earendil-works/pi-durable/env";
import { obj, str } from "@earendil-works/pi-schema";
import { callOf, declareCapabilities, fsRequest } from "../../approvals.ts";
import { hostCall } from "../../host.ts";
import { DEFAULT_CWD, VfsExecutionEnv } from "../../vfs-env.ts";
import { MAX_DISCOVERED_SKILLS, discoverSkills } from "./discover.ts";
import { MAX_DESCRIPTION_LENGTH, type Skill, type SkillDiagnostic, skillFromText, validateName } from "./format.ts";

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

/** A built-in skill as Rust hands it to `boot` (`BootConfig.builtinSkills`): its name and description. */
export type BuiltinSkillInfo = { name: string; description: string };

/** The built-in skills' files are installed by Rust under `/resources/skills/<name>/` (Phase 7 Task 8a). */
export const BUILTIN_SKILLS_DIR = "/resources/skills";

/** The built-in skills, from the boot value (`setBuiltinSkills`): what the build generated (`describeDerived().skills`). */
let BUILTINS: readonly Skill[] = [];

/** Sets the built-in skills from the boot value; call before the first scan or render. */
export function setBuiltinSkills(list: readonly BuiltinSkillInfo[]): void {
  BUILTINS = list.map(s => {
    const baseDir = `${BUILTIN_SKILLS_DIR}/${s.name}`;
    return {
      name: s.name,
      description: s.description,
      filePath: `${baseDir}/SKILL.md`,
      baseDir,
      disableModelInvocation: false,
      source: "builtin",
      dir: s.name,
    };
  });
}

/** The built-in skills as boot set them (`setBuiltinSkills`). */
export function builtinSkills(): readonly Skill[] {
  return BUILTINS;
}

const byName = (a: Skill, b: Skill): number => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);

/**
 * Upstream's first-wins pass (`loadSkills`, `skills.js` L321–358) over `skills` in precedence order (built-ins, then
 * user skills in discovery order, then extension skills by extension name and directory), with one divergence (controller ruling on Task 3,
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

/**
 * What `skills_check` says of one directory: its hash (`null` past a cap), its state code and, when it is on, its
 * SKILL.md text from the read that hash was computed over (`null` when Rust could not send it).
 */
type Checked = { dir: string; hash: string | null; state: string; skillMd?: string | null };

/**
 * What the built-in reads and calls, replaceable in tests only (`debugSkillsDeps`): the skills root, the environment
 * it is read through, `skills_check` and `ui_skills`.
 */
export type SkillsDeps = {
  root: string;
  env(): ExecutionEnv;
  check(dirs: readonly string[]): Promise<Checked[]>;
  ui(payload: unknown): Promise<unknown>;
  /** A built-in skill's `SKILL.md` text (under `/resources`, which the runtime cannot write), or `undefined`. */
  readBuiltin(path: string): Promise<string | undefined>;
  /** The skill directories of the active extension versions (`skills_extension_dirs`). */
  extensionDirs(): Promise<ExtensionDir[]>;
};

/** One skill directory of an active extension version, as Rust names it. */
export type ExtensionDir = { extension: string; version: string; dir: string };

/**
 * Dirs per `skills_check` call: Rust's limit is 256 (`MAX_CHECK_DIRS`), but one answer carries at most 16 MiB of
 * SKILL.md text (`MAX_CHECK_TEXT_BYTES`, 16 of the largest), so 16 a call always gets every text.
 */
const CHECK_CHUNK = 16;

const DEFAULT_DEPS: SkillsDeps = {
  root: USER_SKILLS,
  // The VFS, naming no tool call.
  env: () => new VfsExecutionEnv(DEFAULT_CWD),
  check: async dirs => (await hostCall<{ skills: Checked[] }>("skills_check", { ext: SKILLS_EXT, dirs })).skills,
  ui: payload => hostCall("ui_skills", payload),
  readBuiltin: async path => {
    const read = await new VfsExecutionEnv(DEFAULT_CWD).readTextFile(path, BACKGROUND_CONTEXT);
    return read.ok ? read.value : undefined;
  },
  extensionDirs: async () =>
    (await hostCall<{ dirs: ExtensionDir[] }>("skills_extension_dirs", { ext: SKILLS_EXT })).dirs,
};
let deps: SkillsDeps = DEFAULT_DEPS;

/**
 * One scan of `/files/skills`, for Settings and for which directories to ask Rust about: `dirs`, the directories one
 * level down that Rust can name, by name (at most `MAX_DISCOVERED_SKILLS`); the skills found in them (one level deep),
 * their diagnostics, each directory's scripts count, and the skills found that are not listed, with why (`unlisted`,
 * plan 2d Task 5: nested deeper, or in a folder Rust cannot name). Its text is never listed (`effective`).
 */
type Discovered = {
  dirs: string[];
  skills: Skill[];
  diagnostics: SkillDiagnostic[];
  scripts: Map<string, number>;
  unlisted: { skill: Skill; why: string }[];
};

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

/** One extension skill directory, read once (an installed version never changes): its skill, if it is one, its
 * diagnostics and its scripts count. */
type ExtensionFound = ExtensionDir & { skill?: Skill; diagnostics: SkillDiagnostic[]; scripts: number };

/** Extension skill directories read so far, by directory. */
const extensionCache = new Map<string, ExtensionFound>();

/**
 * The active extension versions' skill directories now (asked of Rust at every render, so a version turned on or off
 * shows at once), by extension name, then directory, each read once. A failed call gives none: closed.
 */
async function extensionFound(): Promise<ExtensionFound[]> {
  let dirs: ExtensionDir[];
  try {
    dirs = await deps.extensionDirs();
  } catch {
    return [];
  }
  const sorted = [...dirs].sort((a, b) =>
    a.extension !== b.extension ? (a.extension < b.extension ? -1 : 1) : a.dir < b.dir ? -1 : a.dir > b.dir ? 1 : 0,
  );
  const out: ExtensionFound[] = [];
  for (const d of sorted) {
    let found = extensionCache.get(d.dir);
    if (found === undefined) {
      const env = deps.env();
      const read = await discoverSkills(env, d.dir, BACKGROUND_CONTEXT, "extension", d.extension);
      const skill = read.skills.find(s => s.baseDir === d.dir);
      found = { ...d, diagnostics: read.diagnostics, scripts: await countScripts(env, `${d.dir}/scripts`) };
      if (skill !== undefined) found.skill = skill;
      // Only a read that found the skill is kept: a failed one is tried again.
      if (skill !== undefined) extensionCache.set(d.dir, found);
    }
    out.push(found);
  }
  return out;
}

/** `skills_check` for `dirs`, `CHECK_CHUNK` at a time: each dir's answer (a dir that is gone has none). A failed call
 * answers nothing for its dirs, so their skills are not on (closed). */
async function check(dirs: readonly string[]): Promise<Map<string, Checked>> {
  const out = new Map<string, Checked>();
  for (let i = 0; i < dirs.length; i += CHECK_CHUNK) {
    try {
      for (const c of await deps.check(dirs.slice(i, i + CHECK_CHUNK))) out.set(c.dir, c);
    } catch {
      // Closed: none of these is on.
    }
  }
  return out;
}

/** Rust's states of the user skill directories and of the extension ones, each asked in chunks of their own (a stale
 * extension directory, refused, never closes a user skill). */
async function checkAll(found: Discovered, extensions: readonly ExtensionFound[]): Promise<Map<string, Checked>> {
  const out = await check(found.dirs);
  for (const [dir, c] of await check(extensions.map(e => e.dir))) out.set(dir, c);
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

/** The diagnostic for a root with more skill folders than are read (`discover.ts`'s text). */
const TOO_MANY = `Too many skills; only the first ${MAX_DISCOVERED_SKILLS} are read`;

/**
 * Reads the skills root: the directories one level down that Rust can name (the first `MAX_DISCOVERED_SKILLS` by name,
 * so one scan asks Rust about at most that many: Task 3 review), and the skills in them.
 */
async function scan(): Promise<Discovered> {
  const env = deps.env();
  const root = deps.root;
  const top = await env.listDir(root, BACKGROUND_CONTEXT);
  const names = top.ok ? top.value.filter(e => e.kind === "directory" && nameable(e.name)).map(e => e.name) : [];
  const dirs = names
    .sort()
    .slice(0, MAX_DISCOVERED_SKILLS)
    .map(n => `${root}/${n}`);
  const found = await discoverSkills(env, root, BACKGROUND_CONTEXT, "user");
  const diagnostics = [...found.diagnostics];
  if (names.length > MAX_DISCOVERED_SKILLS && !diagnostics.some(d => d.message === TOO_MANY)) {
    diagnostics.push({ type: "warning", message: TOO_MANY, path: root });
  }
  const skills: Skill[] = [];
  const unlisted: { skill: Skill; why: string }[] = [];
  for (const s of found.skills) {
    if (s.dir.includes("/")) unlisted.push({ skill: s, why: `not listed: a skill must be ${root}/<folder>/SKILL.md` });
    else if (!nameable(s.dir))
      unlisted.push({
        skill: s,
        why: 'not listed: its folder name must be 1-64 characters of A-Z, a-z, 0-9, ".", "_" and "-"',
      });
    else if (dirs.includes(s.baseDir)) skills.push(s);
  }
  const scripts = new Map<string, number>();
  for (const dir of dirs) scripts.set(dir, await countScripts(env, `${dir}/scripts`));
  return { dirs, skills, diagnostics, scripts, unlisted };
}

/** The discovered user skills: the cache, or a scan (pushed to Settings once done). */
function discovered(): Promise<Discovered> {
  if (cache !== undefined) return Promise.resolve(cache);
  if (scanning === undefined) {
    const run = async (): Promise<Discovered> => {
      await ensureWatch().catch(() => {});
      const started = epoch;
      const found = await scan();
      // A scan that overlapped a change is used once and not kept.
      if (started === epoch && watcher !== undefined) cache = found;
      const extensions = await extensionFound();
      await push(found, await checkAll(found, extensions), extensions, true);
      return found;
    };
    scanning = run().finally(() => {
      scanning = undefined;
    });
  }
  return scanning;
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
 * The skills as they stand now, in precedence order (built-ins, then user skills by directory name), and which are on.
 * A user skill is on only when Rust reports its directory on and sent the SKILL.md text it hashed, and that text parses
 * to a skill: the skill is then parsed from Rust's text (`skillFromText`, as discovery does), not taken from the
 * discovery. Every other directory keeps its discovered skill, if any, which is not on.
 */
function effective(
  found: Discovered,
  states: ReadonlyMap<string, Checked>,
  extensions: readonly ExtensionFound[],
): { all: Skill[]; on: Set<Skill>; text: Map<Skill, string> } {
  const on = new Set<Skill>(BUILTINS);
  const text = new Map<Skill, string>();
  const user: Skill[] = [];
  for (const dir of found.dirs) {
    const now = states.get(dir);
    const name = dir.slice(dir.lastIndexOf("/") + 1);
    if (now?.state === "on" && typeof now.skillMd === "string") {
      const parsed = skillFromText(`${dir}/SKILL.md`, now.skillMd, "user", undefined, name).skill;
      if (parsed != null) {
        user.push(parsed);
        on.add(parsed);
        text.set(parsed, now.skillMd);
        continue;
      }
    }
    const seen = found.skills.find(s => s.baseDir === dir);
    if (seen !== undefined) user.push(seen);
  }
  // Extension skills, after the user's: the same rule, the text from Rust's read of the installed files.
  const ext: Skill[] = [];
  for (const e of extensions) {
    const now = states.get(e.dir);
    if (now?.state === "on" && typeof now.skillMd === "string") {
      const parsed = skillFromText(`${e.dir}/SKILL.md`, now.skillMd, "extension", e.extension).skill;
      if (parsed != null) {
        ext.push(parsed);
        on.add(parsed);
        text.set(parsed, now.skillMd);
        continue;
      }
    }
    if (e.skill !== undefined) ext.push(e.skill);
  }
  return { all: [...BUILTINS, ...user, ...ext], on, text };
}

/** Settings' rows for `found`, given Rust's states: built-ins, then user skills; each clash's loser names its winner. */
function rows(
  found: Discovered,
  states: ReadonlyMap<string, Checked>,
  extensions: readonly ExtensionFound[],
  compact: boolean,
): Row[] {
  const { all, on } = effective(found, states, extensions);
  const { takenBy } = resolveIndex(all, s => on.has(s));
  const extDiagnostics = extensions.flatMap(e => e.diagnostics);
  const extScripts = new Map(extensions.map(e => [e.dir, e.scripts]));
  return all.map(s => {
    const winner = takenBy.get(s);
    return {
      name: s.name,
      description: cutChars(s.description, compact ? 128 : MAX_DESCRIPTION_LENGTH),
      dir: s.baseDir,
      source: s.source,
      diagnostics: compact
        ? []
        : [...found.diagnostics, ...extDiagnostics]
            .filter(d => d.path === s.filePath)
            .slice(0, MAX_UI_DIAGNOSTICS)
            .map(d => cutChars(d.message, MAX_DIAGNOSTIC_CHARS)),
      scripts: found.scripts.get(s.baseDir) ?? extScripts.get(s.baseDir) ?? 0,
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

/**
 * What Settings shows of the skills it does not list (Task 3 review: they were invisible), each `<path>: <why>`:
 * diagnostics on no listed row (a missing description, an unreadable or malformed SKILL.md, the discovery cap), then
 * the skills found but not listed (`Discovered.unlisted`). At most `MAX_UI_DIAGNOSTICS`, as Rust keeps.
 */
function problems(found: Discovered, rowPaths: ReadonlySet<string>): string[] {
  const out = [
    ...found.diagnostics.filter(d => !rowPaths.has(d.path)).map(d => `${d.path}: ${d.message}`),
    ...found.unlisted.map(u => `${u.skill.filePath}: ${u.why}`),
  ];
  return out.slice(0, MAX_UI_DIAGNOSTICS).map(p => cutChars(p, MAX_DIAGNOSTIC_CHARS));
}

const utf8Length = (s: string): number => new TextEncoder().encode(s).length;

/**
 * Pushes Settings' rows for `found` to Rust. `always` (after every scan) pushes even unchanged rows: Rust merges each
 * push with the record and the files' current hashes, so a push after a file change shows `Changed since review`.
 * Otherwise (each request) it pushes only when the rows changed, which a record change can do, since which skills are
 * on decides each clash's winner.
 */
async function push(
  found: Discovered,
  states: ReadonlyMap<string, Checked>,
  extensions: readonly ExtensionFound[],
  always: boolean,
): Promise<void> {
  const full = rows(found, states, extensions, false);
  const shown = problems(found, new Set(effective(found, states, extensions).all.map(s => s.filePath)));
  let json = JSON.stringify({ ext: SKILLS_EXT, skills: full, problems: shown });
  // Within Rust's cap: shorter descriptions and no diagnostics or problems, if need be.
  if (utf8Length(json) > MAX_UI_BYTES)
    json = JSON.stringify({ ext: SKILLS_EXT, skills: rows(found, states, extensions, true), problems: [] });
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
 * Built-ins first, then the user skills Rust reports on now, parsed from the SKILL.md text Rust hashed (`effective`); a
 * name clash is first-wins (built-ins win, owner answer 8; extension skills come after user skills, owner answer
 * 1). See `resolveIndex`.
 */
export async function skillIndex(_context: Context): Promise<{ listed: Skill[]; on: Skill[] }> {
  const found = await discovered();
  const extensions = await extensionFound();
  const states = await checkAll(found, extensions);
  // Settings follows a record change that moves a clash's winner from the next request on.
  await push(found, states, extensions, false);
  const { all, on } = effective(found, states, extensions);
  const index = resolveIndex(all, s => on.has(s));
  return { listed: index.listed, on: index.on };
}

/**
 * Skill `name` for explicit invocation from the composer (Task 4), with its `SKILL.md` text, checked now: it must be
 * on (`skillIndex`'s `on`, the winner of its name). A user skill's text is the one Rust sent with its `on` state
 * (`skillMd`: the bytes it hashed and reports on, never the built-in's own read; controller ruling on Task 4); a
 * built-in's is read from `/resources`, which the runtime cannot write. Anything else throws
 * `NotFound: no skill named <name> is on`.
 */
export async function skillInvocation(name: string, _context: Context): Promise<{ skill: Skill; raw: string }> {
  const found = await discovered();
  const extensions = await extensionFound();
  const states = await checkAll(found, extensions);
  const { all, on, text } = effective(found, states, extensions);
  const skill = resolveIndex(all, s => on.has(s)).on.find(s => s.name === name);
  const raw =
    skill === undefined ? undefined : skill.source === "builtin" ? await deps.readBuiltin(skill.filePath) : text.get(skill);
  if (skill === undefined || raw === undefined) throw new Error(`NotFound: no skill named ${name} is on`);
  return { skill, raw };
}

/**
 * Rust's Settings → Skills changed the review record (an approval, on or off, a delete; `Agent::skills_changed`): scans
 * again, asks Rust for the states now and pushes Settings' rows, so a name clash whose winner moved shows without waiting
 * for a request (Task 3 review). The scan is not taken from the cache: an import or a delete changed the files too, and
 * the watch may not report it (an import's folder appears by renaming a hidden one, which the watch excludes).
 */
export async function skillsChanged(): Promise<void> {
  if (stopped) return;
  // A scan already running may have read the folder before the change: wait it out, then scan anew (any scan started
  // from here on sees the change).
  epoch++;
  cache = undefined;
  extensionCache.clear();
  await scanning?.catch(() => undefined);
  const found = await discovered();
  const extensions = await extensionFound();
  await push(found, await checkAll(found, extensions), extensions, true);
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
  extensionCache.clear();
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

/** Where the agent drafts skill `<name>` for `propose_skill` (Rust's `SKILL_DRAFTS`). */
export const SKILL_DRAFTS = "/workspace/skill-drafts";

// Rust reads the draft under the call's lease: `read /fs/workspace/…` on its directory. A name that is not a skill name
// declares nothing; the call then fails on the name before any host call.
declareCapabilities("propose_skill", args =>
  typeof args.name === "string" && validateName(args.name).length === 0 ? fsRequest("read", `${SKILL_DRAFTS}/${args.name}`) : [],
);

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

const proposeTool = defineTool({
  name: "propose_skill",
  description:
    "Propose adding or updating a skill the user can review. Draft the skill under /workspace/skill-drafts/<name>/ " +
    "(SKILL.md with name and description frontmatter, plus any references/ and assets/), then call this. The user " +
    "reviews it in the Inbox; it is listed once added.",
  parameters: obj({
    name: str({ description: `The skill's name: its folder under ${SKILL_DRAFTS} and the name in its SKILL.md.` }),
  }),
  replay: "unsafe",
  execute: async (args, _api, context: Context) => {
    const problems = validateName(args.name);
    if (problems.length > 0) return failure(`invalid: ${problems.join("; ")}`);
    const call = callOf(context);
    try {
      await hostCall("skill_propose", { ext: SKILLS_EXT, ...(call === undefined ? {} : { call }), name: args.name });
    } catch (e) {
      return failure(e instanceof Error ? e.message : String(e));
    }
    return { output: [{ type: "text", text: `Proposed skill ${args.name}; the user reviews it in the Inbox.` }] };
  },
});

export const Skills = defineExtension({ name: "skills", tools: [proposeTool], sections: [section("skills", render)] });
