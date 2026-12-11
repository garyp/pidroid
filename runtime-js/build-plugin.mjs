// The `pidroid:*` modules (spec §7.2, §7.7): each built-in extension gets its own instance.
// `pidroid:<m>` imported from `<root>/<ext>/**` resolves to a virtual module, one per (module, extension), whose
// exports are `bind("<ext>")` of `src/pidroid/<m>.ts`. Importing one from anywhere else fails the build, naming the file.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { build } from "esbuild";
import { isExtension } from "./src/extension-shape.js";

/** The sources of the `pidroid:*` modules. */
const PIDROID_DIR = path.join(path.dirname(fileURLToPath(import.meta.url)), "src", "pidroid");

/** Each module's exports: the keys of what its `bind(ext)` returns (declared for `tsc` in src/pidroid/modules.d.ts). */
export const PIDROID_MODULES = {
  surface: ["ext", "update", "apply"],
  device: ["ext", "share", "notify", "open", "calendar"],
  html: ["ext", "toText"],
};

/** `^[a-z0-9-]{1,64}$`: the extension names (directory names under a root). */
const EXT_NAME = /^[a-z0-9-]{1,64}$/;

/** The extension `importer` belongs to: the first directory under one of `roots`, or `undefined`. */
function extensionOf(importer, roots) {
  if (!path.isAbsolute(importer)) return undefined;
  for (const root of roots) {
    const rel = path.relative(root, importer);
    if (rel === "" || rel.startsWith("..") || path.isAbsolute(rel)) continue;
    const parts = rel.split(path.sep);
    // A file directly in the root belongs to no extension.
    if (parts.length < 2) continue;
    return EXT_NAME.test(parts[0]) ? parts[0] : undefined;
  }
  return undefined;
}

/**
 * The esbuild plugin. `roots` are the directories whose subdirectories are built-in extensions (relative to the
 * working directory, or absolute); `build.mjs` passes `["src/builtins"]`.
 */
export function pidroidModules({ roots }) {
  const absRoots = roots.map(r => path.resolve(r));
  return {
    name: "pidroid-modules",
    setup(build) {
      build.onResolve({ filter: /^pidroid:/ }, args => {
        const module = args.path.slice("pidroid:".length);
        const where = args.importer || "(entry point)";
        if (!Object.hasOwn(PIDROID_MODULES, module)) {
          return { errors: [{ text: `unknown module ${args.path}, imported from ${where}` }] };
        }
        const ext = extensionOf(args.importer, absRoots);
        if (ext === undefined) {
          return {
            errors: [
              {
                text:
                  `${args.path} imported from ${where}: only a built-in extension ` +
                  `(a file under ${roots.map(r => `${r}/<ext>/`).join(" or ")}) may import pidroid:* modules`,
              },
            ],
          };
        }
        return { path: `${args.path}@${ext}`, namespace: "pidroid-virtual", pluginData: { ext, module } };
      });
      build.onLoad({ filter: /.*/, namespace: "pidroid-virtual" }, args => {
        const { ext, module } = args.pluginData;
        const source = path.join(PIDROID_DIR, `${module}.ts`);
        return {
          contents:
            `import { bind } from ${JSON.stringify(source)};\n` +
            `export const { ${PIDROID_MODULES[module].join(", ")} } = bind(${JSON.stringify(ext)});\n`,
          loader: "ts",
          resolveDir: PIDROID_DIR,
        };
      });
    },
  };
}

/**
 * The built-in tool extensions built exactly as an installed extension would be (plan 2c, owner answer 1): each may
 * import only the import map (`virtual` specs and `pidroid:*`) and its own files, so a copy of it installed through the
 * ordinary path works the same. The "core-only by design" built-ins (plan 2c Audit) are not listed.
 */
export const PUBLIC_BUILTINS = ["web-fetch"];

/**
 * Fails, naming each import, unless every module of the extension in `dir` imports only `virtualSpecs`, the
 * `pidroid:*` modules and files under `dir`, as the loader of installed extensions allows (`import type` is erased, so
 * it is not checked). Bundles `dir/index.ts` with esbuild for that; nothing is written.
 */
export async function checkPublicImports(dir, virtualSpecs) {
  const absDir = path.resolve(dir);
  const allowed = new Set([...virtualSpecs, ...Object.keys(PIDROID_MODULES).map(m => `pidroid:${m}`)]);
  const bad = [];
  await build({
    entryPoints: [path.join(absDir, "index.ts")],
    bundle: true,
    write: false,
    format: "esm",
    platform: "neutral",
    logLevel: "silent",
    plugins: [
      {
        name: "public-imports",
        setup(b) {
          b.onResolve({ filter: /.*/ }, async args => {
            if (args.kind === "entry-point") return undefined;
            const from = path.relative(absDir, args.importer);
            if (allowed.has(args.path)) return { path: args.path, external: true };
            if (args.path.startsWith(".")) {
              const target = path.resolve(args.resolveDir, args.path);
              const rel = path.relative(absDir, target);
              if (rel !== "" && !rel.startsWith("..") && !path.isAbsolute(rel)) return undefined;
            }
            bad.push(`${path.basename(absDir)}/${from} imports ${args.path}`);
            return { path: args.path, external: true };
          });
        },
      },
    ],
  });
  if (bad.length > 0) {
    throw new Error(`a built-in built as an installed extension imports outside the import map:\n${bad.join("\n")}`);
  }
}

/**
 * Fails unless every built-in under `root` agrees on its name: the directory name, its `package.json` `name`, and the
 * `name` of the one extension its `index.ts` exports. Bundles the built-ins for Node and imports them to read the
 * last; their module code must run without the host (it does: tools are only defined at load). Resolves with each
 * built-in's tool names, `{ "<name>": ["<tool>", …] }`, for `dist/builtins.json`.
 */
export async function checkBuiltins(root) {
  const absRoot = path.resolve(root);
  const dirs = fs
    .readdirSync(absRoot, { withFileTypes: true })
    .filter(d => d.isDirectory())
    .map(d => d.name)
    .sort();
  const errors = [];
  const tools = {};
  for (const dir of dirs) {
    const pkgPath = path.join(absRoot, dir, "package.json");
    const pkg = fs.existsSync(pkgPath) ? JSON.parse(fs.readFileSync(pkgPath, "utf8")) : undefined;
    if (pkg?.name !== dir) errors.push(`built-in ${dir}: package.json name is ${JSON.stringify(pkg?.name)}, not "${dir}"`);
    if (typeof pkg?.version !== "string") errors.push(`built-in ${dir}: package.json has no version`);
  }
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-builtins-"));
  try {
    const out = path.join(tmp, "builtins.mjs");
    await build({
      stdin: {
        contents: dirs.map((d, i) => `export * as m${i} from ${JSON.stringify(path.join(absRoot, d, "index.ts"))};\n`).join(""),
        resolveDir: absRoot,
        sourcefile: "builtins-check.ts",
        loader: "ts",
      },
      outfile: out,
      bundle: true,
      format: "esm",
      platform: "node",
      // A package's `node` export may be CommonJS that requires Node built-ins (`yaml` 2.9.1, which the `skills`
      // built-in imports, `dist/index.js` requires `process`); an ESM bundle needs a `require` for that. The agent
      // bundle is unaffected: it is built for `neutral` and takes `yaml`'s ESM `default` export (`browser/index.js`).
      banner: { js: 'import { createRequire as __pidroidCreateRequire } from "node:module"; const require = __pidroidCreateRequire(import.meta.url);' },
      logLevel: "silent",
      plugins: [pidroidModules({ roots: [absRoot] })],
    });
    const m = await import(pathToFileURL(out).href);
    dirs.forEach((dir, i) => {
      const exts = Object.values(m[`m${i}`]).filter(isExtension);
      const names = exts.map(e => e.name);
      if (names.length !== 1 || names[0] !== dir) {
        errors.push(`built-in ${dir}: index.ts must export one extension named "${dir}", found ${JSON.stringify(names)}`);
      } else {
        tools[dir] = (exts[0].tools ?? []).map(t => t.name);
      }
    });
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
  if (errors.length > 0) throw new Error(`built-in names disagree:\n${errors.join("\n")}`);
  return tools;
}

/**
 * The tool views the built-ins under `root` declare (spec §7.6: `pidroid.toolViews` in each `package.json`), as
 * `{ "<ext>@<ver>": { "<tool>": view } }`, for `dist/tool-views.json`. A view with `components` is checked as a
 * renderer holding `catalog` would check a surface made of them (`validatePayload` from `@a2ui/agent`, passed in by the
 * caller, which bundles it); the first that fails throws, naming its extension and tool. Rust checks the rest of each
 * view (icon, summary placeholders, shape and size) in a test.
 */
export function collectToolViews(root, catalog, validatePayload) {
  const absRoot = path.resolve(root);
  const out = {};
  const dirs = fs.readdirSync(absRoot, { withFileTypes: true }).filter(d => d.isDirectory()).map(d => d.name).sort();
  for (const dir of dirs) {
    const pkgPath = path.join(absRoot, dir, "package.json");
    if (!fs.existsSync(pkgPath)) continue;
    const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
    const views = pkg.pidroid?.toolViews;
    if (views === undefined) continue;
    const key = `${pkg.name}@${pkg.version}`;
    for (const [tool, view] of Object.entries(views)) {
      if (view.components === undefined) continue;
      try {
        validatePayload(
          [catalog],
          [{ version: "1.0", createSurface: { surfaceId: "tool-view", catalogId: catalog.id, components: view.components } }],
        );
      } catch (e) {
        throw new Error(`${key} tool ${tool}: invalid view components: ${e.message}`);
      }
    }
    out[key] = views;
  }
  return out;
}
