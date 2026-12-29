// What Rust needs to know about the build that only the built code can say: the built-ins
// and their tools, the names a bundle serves installed extensions (the import map), the built-in skills' files and the
// catalogs' digests. `describeDerived()` is pure: it calls no host function, so any runtime that loads the bundle can
// evaluate it (a build on the phone, a host prefill), and the result is the same for the same tree. Rust reads it once
// per build (`Derived::compute`, core/pidroid-core/src/jsbuild/derived.rs) and keeps it in the build's cache entry;
// an edit that adds a tool to a built-in, a package export or a skill file is therefore known to Rust without an APK.
// The tool views and the package versions are the tree's `package.json` files, read by Rust (`derive_static`).
import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, utf8ToBytes } from "@noble/hashes/utils.js";
import config from "../build-config.json";
import { extensionObjectOf } from "./extension-shape.js";
import type { BuiltinManifest } from "./core/install.ts";
import calendarPkg from "./builtins/calendar/package.json";
import devicePkg from "./builtins/device/package.json";
import gitPkg from "./builtins/git/package.json";
import githubPkg from "./builtins/github/package.json";
import pastConversationsPkg from "./builtins/past-conversations/package.json";
import ticketsPkg from "./builtins/tickets/package.json";
import tinfoilPkg from "./builtins/tinfoil/package.json";
import { testModules } from "./ext-test.ts";
import { virtualModules } from "./virtual-modules.ts";
import { A2ui } from "./core/a2ui/index.ts";
import { pidroidCatalogDocument } from "./core/a2ui/catalog.ts";
import { chartsDocument } from "./core/a2ui/charts.ts";
import { SKILL_DESCRIPTION, SKILL_NAME, skillFiles } from "./core/a2ui/skill.ts";
import { Approvals } from "./core/approvals/index.ts";
import { Attachments } from "./core/attachments/index.ts";
import calendar from "./builtins/calendar/index.ts";
import { Codemode } from "./core/codemode/index.ts";
import { ConversationMetaExtension } from "./core/conversation-meta/index.ts";
import device from "./builtins/device/index.ts";
import { Docs } from "./builtins/docs/index.ts";
import { ExtensionInstall } from "./core/extension-install/index.ts";
import { FsSearch } from "./builtins/fs-search/index.ts";
import { FsTools } from "./builtins/fs-tools/index.ts";
import git from "./builtins/git/index.ts";
import github from "./builtins/github/index.ts";
import { McpHttp } from "./core/mcp-http/index.ts";
import { PromptTemplates } from "./core/prompt-templates/index.ts";
import { RequestGrant } from "./core/request-grant/index.ts";
import { AskUser } from "./builtins/ask-user/index.ts";
import { Schedule } from "./core/schedule/index.ts";
import { Skills } from "./core/skills/index.ts";
import { SourceEdit } from "./core/source-edit/index.ts";
import { Stamp } from "./core/stamp/index.ts";
import statusLine from "./builtins/status-line/index.ts";
import tickets from "./builtins/tickets/index.ts";
import tinfoil from "./builtins/tinfoil/index.ts";
import { WorkingFolder } from "./core/working-folder/index.ts";
import { UserInstructions } from "./core/user-instructions/index.ts";
import { WebFetch } from "./builtins/web-fetch/index.ts";
import pastConversations from "./builtins/past-conversations/index.ts";

/**
 * The built-ins by directory name: the extensions (`src/builtins/<name>/`) and the core modules (`src/core/<name>/`),
 * each a plain extension or `definePiDroidExtension`'s, named as its directory. Rust checks that this lists every
 * directory.
 */
export const BUILTINS: Record<string, unknown> = {
  a2ui: A2ui,
  approvals: Approvals,
  "ask-user": AskUser,
  attachments: Attachments,
  calendar: calendar,
  codemode: Codemode,
  "conversation-meta": ConversationMetaExtension,
  device: device,
  docs: Docs,
  "extension-install": ExtensionInstall,
  "fs-search": FsSearch,
  "fs-tools": FsTools,
  git: git,
  github: github,
  "mcp-http": McpHttp,
  "prompt-templates": PromptTemplates,
  "request-grant": RequestGrant,
  schedule: Schedule,
  skills: Skills,
  "source-edit": SourceEdit,
  stamp: Stamp,
  "status-line": statusLine,
  tickets: tickets,
  tinfoil: tinfoil,
  "user-instructions": UserInstructions,
  "web-fetch": WebFetch,
  "past-conversations": pastConversations,
  "working-folder": WorkingFolder,
};

/**
 * The `package.json` of each built-in that cannot be installed without it (`installBuiltin`): one with computed
 * permissions (`pidroid.declares`) or providers (`pidroid.providers`).
 */
export const BUILTIN_PACKAGES: Record<string, BuiltinManifest> = {
  calendar: calendarPkg,
  device: devicePkg,
  git: gitPkg,
  github: githubPkg,
  "past-conversations": pastConversationsPkg,
  tickets: ticketsPkg,
  tinfoil: tinfoilPkg,
};

export type DerivedDescription = {
  /** Each built-in's name and its tools' names. */
  builtins: Record<string, string[]>;
  /** The export names an installed extension may import, by spec (`virtual`: the bundle's packages; `test`: only its tests; `pidroid`: `pidroid:<module>`). */
  importMap: { virtual: Record<string, string[]>; test: Record<string, string[]>; pidroid: Record<string, string[]> };
  /** The built-in skills with their files (`SKILL.md` and the rest), which Rust installs under `/resources/skills/<name>/`. */
  skills: { name: string; description: string; files: Record<string, string> }[];
  /** SHA-256 (hex) of each A2UI catalog's canonical JSON (keys sorted, no white space): the catalogs the app draws. */
  catalogs: { basic: string; charts: string };
};

const IDENTIFIER = /^[A-Za-z_$][A-Za-z0-9_$]*$/;

/** The names a module namespace exports that an extension can bind: identifiers but `default`, sorted. */
function exportNames(ns: object): string[] {
  return Object.keys(ns)
    .filter(n => n !== "default" && IDENTIFIER.test(n))
    .sort();
}

/** `value` as JSON with every object's keys sorted and no white space: the same text for the same data, whoever wrote the file. */
export function canonicalJson(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(",")}]`;
  if (value !== null && typeof value === "object") {
    const o = value as Record<string, unknown>;
    return `{${Object.keys(o)
      .sort()
      .map(k => `${JSON.stringify(k)}:${canonicalJson(o[k])}`)
      .join(",")}}`;
  }
  return JSON.stringify(value);
}

function digest(value: unknown): string {
  return bytesToHex(sha256(utf8ToBytes(canonicalJson(value))));
}

/** See the file's comment. Throws when a built-in is not the extension its directory names. */
export function describeDerived(): DerivedDescription {
  const builtins: Record<string, string[]> = {};
  for (const [dir, value] of Object.entries(BUILTINS)) {
    const ext = extensionObjectOf({ default: value })?.extension;
    if (ext === undefined || ext.name !== dir) {
      throw new Error(`built-in ${dir}: index.ts must export one extension named "${dir}"`);
    }
    builtins[dir] = (ext.tools ?? []).map(t => t.name);
  }
  const virtual: Record<string, string[]> = {};
  for (const [spec, ns] of Object.entries(virtualModules)) virtual[spec] = exportNames(ns);
  const test: Record<string, string[]> = {};
  for (const [spec, ns] of Object.entries(testModules)) test[spec] = exportNames(ns);
  const pidroid: Record<string, string[]> = {};
  for (const [name, keys] of Object.entries(config.pidroidModules as Record<string, string[]>)) pidroid[name] = [...keys];
  return {
    builtins,
    importMap: { virtual, test, pidroid },
    skills: [{ name: SKILL_NAME, description: SKILL_DESCRIPTION, files: skillFiles() }],
    catalogs: { basic: digest(pidroidCatalogDocument()), charts: digest(chartsDocument()) },
  };
}
