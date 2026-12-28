// Prompt template discovery over Durable's `ExecutionEnv` (plan 2f Task 2): pi-coding-agent 1.8.0's
// `loadTemplatesFromDir` (`dist/core/prompt-templates.js` L151-186: the direct children of a directory that are files
// ending `.md`, each read by `loadTemplateFromFile`), reading through `listDir` and a binary reader instead of Node
// `fs` (QuickJS has none). A missing or unreadable root gives nothing, as upstream's `existsSync` / `catch` do.
//
// Differences from upstream:
// - symlinks are not followed (upstream L162-171 follows them): the VFS has none;
// - entries are read in name order, so the result (and "the first 200") does not depend on the file system's order;
// - a file whose name (without `.md`) is not a template name (`isTemplateName`), or over `MAX_TEMPLATE_BYTES`, is
//   skipped with a diagnostic; upstream reads any `.md` file whole;
// - at most `MAX_TEMPLATES` files are read (one diagnostic for the rest), and at most `MAX_TEMPLATE_DIAGNOSTICS`
//   diagnostics are returned: they bound what an agent-written directory costs on every list.
import type { Context } from "@earendil-works/chord/context";
import type { ExecutionEnv, FileInfo } from "@earendil-works/pi-durable/env";
import { type PromptTemplate, type TemplateDiagnostic, isTemplateName, templateFromText } from "./format.ts";

/** Templates read from one directory; the rest are not read. */
export const MAX_TEMPLATES = 200;
/** The largest template file read, in bytes. */
export const MAX_TEMPLATE_BYTES = 64 * 1024;
/** Diagnostics one discovery returns (Rust logs at most 32 a call: plan 2f Decision 11). */
export const MAX_TEMPLATE_DIAGNOSTICS = 32;

const byName = (a: FileInfo, b: FileInfo): number => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);

/** Why a template file was not read. */
export type ReadFailure = "missing" | "too_large" | "unreadable";

/**
 * Template file `path` as text, read through one binary reader: refused (`too_large`) when the opened file is over
 * `MAX_TEMPLATE_BYTES`, or when more bytes than that can be read from it (it grew after its size was taken), so no
 * more than `MAX_TEMPLATE_BYTES + 1` bytes are ever read. Decoded as `readTextFile` decodes (a byte-order mark kept).
 */
export async function readTemplateFile(
  env: ExecutionEnv,
  path: string,
  context: Context,
): Promise<{ ok: true; text: string } | { ok: false; why: ReadFailure }> {
  const opened = await env.openBinaryReader(path, { noFollow: true }, context);
  if (!opened.ok) {
    const code = opened.error.code;
    return { ok: false, why: code === "not_found" || code === "is_directory" ? "missing" : "unreadable" };
  }
  const reader = opened.value;
  try {
    const info = await reader.info(context);
    if (!info.ok) return { ok: false, why: "unreadable" };
    if (info.value.kind !== "file") return { ok: false, why: "missing" };
    if (info.value.size > MAX_TEMPLATE_BYTES) return { ok: false, why: "too_large" };
    const bytes = await reader.read(0, MAX_TEMPLATE_BYTES + 1, context);
    if (!bytes.ok) return { ok: false, why: "unreadable" };
    if (bytes.value.length > MAX_TEMPLATE_BYTES) return { ok: false, why: "too_large" };
    return { ok: true, text: new TextDecoder("utf-8", { ignoreBOM: true }).decode(bytes.value) };
  } finally {
    await reader.close(context);
  }
}

const BAD_NAME =
  'skipped: a prompt\'s file name, without ".md", must be 1-64 characters of A-Z, a-z, 0-9, ".", "_" and "-"';
const TOO_LARGE = `skipped: over ${MAX_TEMPLATE_BYTES} bytes`;
const TOO_MANY = `Too many prompts; only the first ${MAX_TEMPLATES} are read`;

/**
 * The templates directly under `root` (files ending `.md`, in name order) and the diagnostics reading them gave. A
 * bad name, a file over `MAX_TEMPLATE_BYTES` (by its listed size, before reading, and again as read) or an unreadable
 * file is skipped with a diagnostic; past `MAX_TEMPLATES` files read, the rest are not read (one diagnostic).
 */
export async function discoverTemplates(
  env: ExecutionEnv,
  root: string,
  context: Context,
): Promise<{ templates: PromptTemplate[]; diagnostics: TemplateDiagnostic[] }> {
  const templates: PromptTemplate[] = [];
  const diagnostics: TemplateDiagnostic[] = [];
  const note = (message: string, path: string): void => {
    if (diagnostics.length < MAX_TEMPLATE_DIAGNOSTICS) diagnostics.push({ message, path });
  };
  const base = root.length > 1 && root.endsWith("/") ? root.slice(0, -1) : root;
  const listed = await env.listDir(base, context);
  if (!listed.ok) return { templates, diagnostics };
  // L159-176: files ending `.md`, directly under the root.
  const files = listed.value.filter(e => e.kind === "file" && e.name.endsWith(".md")).sort(byName);
  let read = 0;
  for (const entry of files) {
    const filePath = base === "/" ? `/${entry.name}` : `${base}/${entry.name}`;
    if (!isTemplateName(entry.name.slice(0, -".md".length))) {
      note(BAD_NAME, filePath);
      continue;
    }
    if (entry.size > MAX_TEMPLATE_BYTES) {
      note(TOO_LARGE, filePath);
      continue;
    }
    if (read >= MAX_TEMPLATES) {
      // Past the diagnostics cap too: the one line that says templates are missing.
      diagnostics.push({ message: TOO_MANY, path: base });
      break;
    }
    read++;
    const text = await readTemplateFile(env, filePath, context);
    if (!text.ok) {
      // A file removed since the listing is simply gone; anything else is worth a line in the log.
      if (text.why !== "missing") note(text.why === "too_large" ? TOO_LARGE : "skipped: unreadable", filePath);
      continue;
    }
    const result = templateFromText(filePath, text.text);
    if (result.template) templates.push(result.template);
    for (const d of result.diagnostics) note(d.message, d.path);
  }
  return { templates, diagnostics };
}
