// The Node side of the build: calls to the `pidroid-bundle` CLI (core/bundle, Rolldown), the public-import check, and
// the test helpers that import the built-ins in Node (`checkBuiltins`, `collectToolViews`). The bundling itself, the
// `pidroid:*` modules, the Node shims, the codemode prelude plugin and the banned/required/prelude checks are Rust
// (build-config.json holds their data).
import { execFile } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";
import { extensionObjectOf } from "./src/extension-shape.js";
import { toolViewProblems } from "./src/tool-views-check.js";

const run = promisify(execFile);
const HERE = path.dirname(fileURLToPath(import.meta.url));

/** build-config.json: the data the Rust build and this file share. */
export const BUILD_CONFIG = JSON.parse(fs.readFileSync(path.join(HERE, "build-config.json"), "utf8"));
/** Each `pidroid:*` module's exports (declared for `tsc` in src/pidroid/modules.d.ts). */
export const PIDROID_MODULES = BUILD_CONFIG.pidroidModules;
/** The tree directories whose subdirectories are built-ins: the extensions, and the core modules. */
export const BUILTIN_ROOTS = ["src/builtins", "src/core"];
/** The built-ins built as an installed extension would be (`import`s only the import map). */
export const PUBLIC_BUILTINS = BUILD_CONFIG.publicBuiltins;

let binary;
/**
 * The `pidroid-bundle` binary, built (debug, feature `build`) on first use in this process: a debug build writes
 * the same bundles and compiles several times faster than a release one. `cargo build` is a no-op
 * when it is current; `PIDROID_BUNDLE_BIN` names a ready binary instead (CI, or a build already run).
 */
export async function bundlerBinary() {
  if (process.env.PIDROID_BUNDLE_BIN) return process.env.PIDROID_BUNDLE_BIN;
  binary ??= (async () => {
    const manifest = path.join(HERE, "..", "core", "Cargo.toml");
    const args = ["build", "-q", "-p", "pidroid-bundle", "--features", "build", "--manifest-path", manifest];
    try {
      await run("cargo", args, { maxBuffer: 1 << 26 });
    } catch (e) {
      throw new Error(`cargo ${args.join(" ")} failed:\n${e.stderr ?? e.message}`);
    }
    const { stdout } = await run("cargo", ["metadata", "--no-deps", "--format-version", "1", "--manifest-path", manifest], { maxBuffer: 1 << 26 });
    return path.join(JSON.parse(stdout).target_directory, "debug", "pidroid-bundle");
  })();
  return binary;
}

/** Runs the CLI with `args`; a failure throws an Error whose message is the CLI's own. */
export async function runBundler(args) {
  const bin = await bundlerBinary();
  try {
    await run(bin, args, { maxBuffer: 1 << 26 });
  } catch (e) {
    const text = String(e.stderr ?? e.message).trim().replace(/^pidroid-bundle: /, "");
    throw new Error(text);
  }
}

/**
 * A copy of `root`'s build inputs in a temp dir (`node_modules` and `dist` are links), with each directory under `overlay`
 * added as a built-in, `src/builtins/<name>/` (test fixtures: the real built-ins stay). The caller removes the directory.
 */
function treeWithOverlay(root, overlay) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-tree-"));
  for (const link of ["node_modules", "dist"]) fs.symlinkSync(path.resolve(root, link), path.join(dir, link), "dir");
  fs.copyFileSync(path.join(root, "build-config.json"), path.join(dir, "build-config.json"));
  fs.cpSync(path.join(root, "src"), path.join(dir, "src"), { recursive: true });
  fs.cpSync(overlay, path.join(dir, "src", "builtins"), { recursive: true });
  return dir;
}

/**
 * Bundles one ESM file with the CLI (`pidroid-bundle node`) and returns its path. The entry is `entry` (a tree path:
 * `src/...`) or `contents`, the text of a module at the tree root, so `"./src/x.ts"` in it is `src/x.ts`. `out`
 * defaults to a new temp file. With `agent`, built as the agent is (neutral, shims, checks, one
 * file; `nodeExternal` leaves `node:*` imports for Node to resolve when the result is imported; `unchecked` skips the
 * prelude and banned checks, for a bundle that holds the codemode sandbox on purpose); with `publicCheck`, `entry`'s imports are policed as an installed extension's. `builtins` is a directory
 * whose subdirectories are laid over `src/builtins` (the fixtures). Throws the CLI's message on failure.
 */
export async function bundleNode({ entry, contents, out, root = HERE, agent = false, nodeExternal = false, unchecked = false, publicCheck = false, overlay }) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-bundle-"));
  let tree;
  try {
    const args = ["node", root, entry ?? "bundle-entry.ts", out ?? path.join(tmp, "out.mjs")];
    if (overlay !== undefined) {
      tree = treeWithOverlay(root, overlay);
      args[1] = tree;
    }
    if (contents !== undefined) {
      const src = path.join(tmp, "entry.txt");
      fs.writeFileSync(src, contents);
      args.push("--source", src);
    }
    if (agent) args.push("--agent");
    if (nodeExternal) args.push("--node-external");
    if (unchecked) args.push("--no-checks");
    if (publicCheck) args.push("--public");
    await runBundler(args);
    if (out === undefined) {
      // The caller imports it later: leave it where it is, in a directory of its own.
      return args[3];
    }
    fs.rmSync(tmp, { recursive: true, force: true });
    return out;
  } catch (e) {
    fs.rmSync(tmp, { recursive: true, force: true });
    throw e;
  } finally {
    if (tree) fs.rmSync(tree, { recursive: true, force: true });
  }
}

/** `bundleNode`, then imports the result. */
export async function bundleAndImport(options) {
  const file = await bundleNode(options);
  return import(pathToFileURL(file).href);
}

/**
 * Fails, naming each import, unless every module of the extension in `dir` (a tree path, `src/builtins/<name>`)
 * imports only the import map (build-config.json `virtualSpecs`, the `pidroid:*` modules) and files under `dir`, as
 * the loader of installed extensions allows (`import type` is erased, so it is not checked). The Rust build does the
 * check (`pidroid-bundle node --public`); nothing is kept.
 */
export async function checkPublicImports(dir) {
  const abs = path.resolve(dir);
  const inTree = path.relative(path.join(HERE, "src"), abs);
  const out = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-public-")), "out.mjs");
  let overlay;
  try {
    if (!inTree.startsWith("..") && !path.isAbsolute(inTree)) {
      await runBundler(["node", HERE, `src/${inTree.split(path.sep).join("/")}/index.ts`, out, "--public"]);
    } else {
      // A directory outside the tree (a copy of a built-in): laid over src/builtins, as the extension it would be.
      overlay = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-overlay-"));
      fs.cpSync(abs, path.join(overlay, path.basename(abs)), { recursive: true });
      await bundleNode({ entry: `src/builtins/${path.basename(abs)}/index.ts`, out, overlay, publicCheck: true });
    }
  } finally {
    fs.rmSync(path.dirname(out), { recursive: true, force: true });
    if (overlay) fs.rmSync(overlay, { recursive: true, force: true });
  }
}

/**
 * What a built-in still imports from outside its folder, types included, as paths from `src/`, by file under
 * `src/builtins`. A built-in stands alone (owner decision 35), so the list only shrinks: an entry goes when its import
 * does, and nothing is added.
 */
export const OUTSIDE_IMPORTS = {
  "calendar/index.ts": ["approvals.ts", "device-tool.ts"],
  "device/index.ts": ["approvals.ts", "device-tool.ts", "vfs-env.ts"],
  "tickets/index.ts": ["approvals.ts"],
};

/** Every module specifier and reference directive in `source`, the text of `file`, type positions included. */
function specifiers(ts, file, source) {
  const parsed = ts.createSourceFile(file, source, ts.ScriptTarget.Latest);
  // A reference path is relative to the file even when it does not start with ".".
  const found = [
    ...parsed.referencedFiles.map(f => (/^(\.|\/|file:)/.test(f.fileName) ? f.fileName : `./${f.fileName}`)),
    ...parsed.typeReferenceDirectives.map(f => f.fileName),
  ];
  const add = node => {
    if (node && ts.isStringLiteralLike(node)) found.push(node.text);
  };
  const visit = node => {
    if (ts.isImportDeclaration(node) || ts.isExportDeclaration(node)) add(node.moduleSpecifier);
    else if (ts.isExternalModuleReference(node)) add(node.expression);
    else if (ts.isImportTypeNode(node) && ts.isLiteralTypeNode(node.argument)) add(node.argument.literal);
    else if (ts.isModuleDeclaration(node)) add(node.name);
    else if (ts.isCallExpression(node)) {
      const callee = node.expression;
      if (callee.kind === ts.SyntaxKind.ImportKeyword || (ts.isIdentifier(callee) && callee.text === "require")) add(node.arguments[0]);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed);
  return found;
}

/**
 * Fails, naming each, unless the sources under `dir` (`src/builtins`) import only packages, `pidroid:*` modules and
 * files of their own built-in's folder, apart from `allowed`, and unless everything in `allowed` is still imported.
 * Type imports count, which is why this reads the sources: the bundler erases them before `checkPublicImports` sees
 * the module graph.
 */
export async function checkBuiltinImports(dir = path.join(HERE, "src/builtins"), allowed = OUTSIDE_IMPORTS) {
  const { default: ts } = await import("typescript");
  const found = new Set();
  for (const file of fs.readdirSync(dir, { recursive: true }).filter(f => /\.[cm]?[jt]sx?$/.test(f))) {
    const at = file.split(path.sep).join("/");
    const own = `src/builtins/${at.split("/")[0]}/`;
    for (const spec of specifiers(ts, at, fs.readFileSync(path.join(dir, file), "utf8"))) {
      if (!/^(\.|\/|file:)/.test(spec)) continue;
      const relative = spec.startsWith(".");
      const target = relative ? path.posix.join("src/builtins", path.posix.dirname(at), spec) : spec;
      // `..` from a subfolder names the folder itself: its index.
      if (relative && `${target}/`.startsWith(own)) continue;
      found.add(`${at} ${relative ? path.posix.relative("src", target) : target}`);
    }
  }
  const listed = new Set(Object.entries(allowed).flatMap(([file, targets]) => targets.map(t => `${file} ${t}`)));
  const errors = [
    ...[...found].filter(f => !listed.has(f)).map(f => f.replace(" ", " imports ")),
    ...[...listed].filter(f => !found.has(f)).map(f => `${f.replace(" ", " no longer imports ")}: remove it from OUTSIDE_IMPORTS`),
  ];
  if (errors.length > 0) {
    throw new Error(`a built-in imports only its own folder, packages and pidroid:* modules:\n${errors.sort().join("\n")}`);
  }
}

/** The built-in directories under `roots` (a directory, or several), sorted by name. */
function builtinDirs(roots) {
  return [roots]
    .flat()
    .flatMap(root =>
      fs
        .readdirSync(path.resolve(root), { withFileTypes: true })
        .filter(d => d.isDirectory())
        .map(d => ({ name: d.name, root: path.resolve(root) })),
    )
    .sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
}

/**
 * Fails unless every built-in under `roots` agrees on its name: the directory name, its `package.json` `name`, and the
 * `name` of the extension its `index.ts` exports (`extensionObjectOf`). Bundles the built-ins for Node (the CLI) and imports them to
 * read the last; their module code must run without the host (it does: tools are only defined at load). Resolves
 * with each built-in's tool names, `{ "<name>": ["<tool>", …] }`. The build does not call it
 * (`describeDerived().builtins` is that list, computed at boot): tests use it as the reference. `roots` is
 * `BUILTIN_ROOTS`, or one other directory laid out as `src/builtins` is (the tests' fixtures).
 */
export async function checkBuiltins(roots = BUILTIN_ROOTS) {
  const found = builtinDirs(roots);
  const dirs = found.map(d => d.name);
  const errors = [];
  const tools = {};
  for (const { name: dir, root } of found) {
    const pkgPath = path.join(root, dir, "package.json");
    const pkg = fs.existsSync(pkgPath) ? JSON.parse(fs.readFileSync(pkgPath, "utf8")) : undefined;
    if (pkg?.name !== dir) errors.push(`built-in ${dir}: package.json name is ${JSON.stringify(pkg?.name)}, not "${dir}"`);
    if (typeof pkg?.version !== "string") errors.push(`built-in ${dir}: package.json has no version`);
  }
  // A directory that is not one of the tree's is laid over src/builtins.
  const inTree = root => BUILTIN_ROOTS.map(r => path.join(HERE, r)).includes(root);
  const overlay = found.find(d => !inTree(d.root))?.root;
  const modulePath = d => (inTree(d.root) ? path.relative(HERE, d.root).split(path.sep).join("/") : "src/builtins");
  const contents = found.map((d, i) => `export * as m${i} from "./${modulePath(d)}/${d.name}/index.ts";\n`).join("");
  const file = await bundleNode({ contents, overlay });
  try {
    const m = await import(pathToFileURL(file).href);
    dirs.forEach((dir, i) => {
      let ext;
      try {
        ext = extensionObjectOf(m[`m${i}`])?.extension;
      } catch (e) {
        errors.push(`built-in ${dir}: ${e.message}`);
        return;
      }
      if (ext?.name !== dir) {
        errors.push(`built-in ${dir}: index.ts must export one extension named "${dir}", found ${JSON.stringify(ext?.name)}`);
      } else {
        tools[dir] = (ext.tools ?? []).map(t => t.name);
      }
    });
  } finally {
    fs.rmSync(path.dirname(file), { recursive: true, force: true });
  }
  if (errors.length > 0) throw new Error(`built-in names disagree:\n${errors.join("\n")}`);
  return tools;
}

/**
 * The tool views the built-ins under `roots` (a directory, or several) declare (spec §7.6: `pidroid.toolViews` in each `package.json`), as
 * `{ "<ext>@<ver>": { "<tool>": view } }`. A test helper: Rust derives the views at boot, and the catalog check runs
 * in the smoke step (`src/smoke.ts`, the same `toolViewProblems`). A view with `components` is checked as a
 * renderer holding `catalog` would check a surface made of them (`validatePayload` from `@a2ui/agent`, passed in by the
 * caller, which bundles it); the first that fails throws, naming its extension and tool. Rust checks the rest of each
 * view (icon, summary placeholders, shape and size) in a test.
 */
export function collectToolViews(roots, catalog, validatePayload) {
  const out = {};
  for (const { name: dir, root } of builtinDirs(roots)) {
    const pkgPath = path.join(root, dir, "package.json");
    if (!fs.existsSync(pkgPath)) continue;
    const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
    const views = pkg.pidroid?.toolViews;
    if (views === undefined) continue;
    const key = `${pkg.name}@${pkg.version}`;
    // The smoke suite's check (src/tool-views-check.js), so the two cannot drift.
    const problems = toolViewProblems({ [key]: views }, catalog, validatePayload);
    if (problems.length > 0) throw new Error(problems[0]);
    out[key] = views;
  }
  return out;
}
