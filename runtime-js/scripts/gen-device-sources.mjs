// Generates src/generated/device-sources.ts, the typed device wrappers (Phase 6 design "Typed JS wrappers"; Phase 6b
// P2, P3), from the release declarations (core/schema/device-sources.json; never the test source) and their result
// schemas (core/schema/device/). `npm run gen:types` runs it after gen-types.mjs; test/generated.test.mjs pins it.
// Usage: node scripts/gen-device-sources.mjs [<output path>]
//
// Per op it emits an args type from the declared kinds, the result type (json-schema-to-typescript, named by each
// schema's `title`), the result schema with every `$ref` inlined, and the tool schema `{oneOf: [result, {error}]}`
// whose error branch is core/schema/device/error.json (preflight H8). Durable compiles a tool's structuredOutputSchema
// with pi-schema's `compile(schema, {formats, unresolvedRefs: "reject"})` (pi-durable 1.8.0 dist/harness/tool.js
// `structuredOutputError`), so the inlined schemas keep no `$ref`, `$id`, `$schema` or `$defs` (preflight H19).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { compile } from "json-schema-to-typescript";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const schemaRoot = path.join(root, "../core/schema");
const deviceDir = path.join(schemaRoot, "device");
const out = process.argv[2] ?? path.join(root, "src/generated/device-sources.ts");

const BANNER = "/* Generated from core/schema/device-sources.json by `npm run gen:types`. Do not edit. */";

/** The TypeScript type of each argument kind (core/schema/device-sources.schema.json `ArgKind`). */
const KIND_TYPES = {
  when: () => "string",
  text: () => "string",
  uri: () => "string",
  vfsFile: () => "string",
  id: () => "string",
  conversationId: () => "string",
  tap: () => "{ taskId: string; key: string }",
  items: () => "string[]",
  int: () => "number",
  bool: () => "boolean",
  enum: arg => arg.values.map(v => JSON.stringify(v)).join(" | "),
};

// The JSON Schema 2020-12 keywords whose values are schemas: a map of them, one, or a list of them.
const SCHEMA_MAPS = new Set(["properties", "patternProperties", "dependentSchemas"]);
const SCHEMA_ONE = new Set([
  "items",
  "additionalProperties",
  "propertyNames",
  "not",
  "if",
  "then",
  "else",
  "contains",
  "unevaluatedProperties",
  "unevaluatedItems",
]);
const SCHEMA_LISTS = new Set(["allOf", "anyOf", "oneOf", "prefixItems"]);
/** Keywords an inlined schema drops: what they name is inlined, or they are comments. */
const DROPPED = new Set(["$schema", "$id", "$defs", "definitions", "$comment"]);
/** Keywords the inliner does not resolve; a schema using one cannot be generated. */
const REFUSED = new Set(["$dynamicRef", "$dynamicAnchor", "$anchor", "$recursiveRef", "$recursiveAnchor"]);

const files = new Map();

/** The schema file `rel` (relative to core/schema/device/), parsed once. */
function load(rel) {
  if (!files.has(rel)) files.set(rel, JSON.parse(fs.readFileSync(path.join(deviceDir, rel), "utf8")));
  return files.get(rel);
}

/** The value at JSON Pointer fragment `frag` ("" or "/$defs/X") of `doc`. */
function pointer(doc, frag, where) {
  let v = doc;
  for (const token of frag.split("/").slice(1)) {
    const key = token.replace(/~1/g, "/").replace(/~0/g, "~");
    if (v === null || typeof v !== "object" || !Object.hasOwn(v, key)) throw new Error(`${where}: nothing at #${frag}`);
    v = v[key];
  }
  return v;
}

/**
 * `node`, a schema in file `rel`, with every `$ref` replaced by the schema it names (itself inlined) and the dropped
 * keywords removed. `stack` holds the references being inlined, so a recursive one fails instead of looping.
 */
function inline(node, rel, stack = []) {
  if (typeof node === "boolean") return node;
  if (node === null || typeof node !== "object" || Array.isArray(node)) throw new Error(`${rel}: not a schema: ${JSON.stringify(node)}`);
  let out = {};
  if (node.$ref !== undefined) {
    const [file, frag = ""] = node.$ref.split("#");
    const target = file === "" ? rel : path.posix.normalize(path.posix.join(path.posix.dirname(rel), file));
    const key = `${target}#${frag}`;
    if (stack.includes(key)) throw new Error(`${rel}: $ref ${node.$ref} is recursive and cannot be inlined`);
    const resolved = inline(pointer(load(target), frag, `${rel} $ref ${node.$ref}`), target, [...stack, key]);
    out = typeof resolved === "boolean" ? { allOf: [resolved] } : { ...resolved };
  }
  for (const [k, v] of Object.entries(node)) {
    if (k === "$ref" || DROPPED.has(k)) continue;
    if (REFUSED.has(k)) throw new Error(`${rel}: ${k} is not supported by the inliner`);
    if (Object.hasOwn(out, k)) throw new Error(`${rel}: $ref ${node.$ref} and its sibling ${k} cannot be merged`);
    if (SCHEMA_MAPS.has(k)) out[k] = Object.fromEntries(Object.entries(v).map(([p, s]) => [p, inline(s, rel, stack)]));
    else if (SCHEMA_ONE.has(k)) out[k] = inline(v, rel, stack);
    else if (SCHEMA_LISTS.has(k)) out[k] = v.map(s => inline(s, rel, stack));
    else out[k] = v;
  }
  return out;
}

/** `s` with its first letter upper case. */
const pascal = s => s.charAt(0).toUpperCase() + s.slice(1);

/** `text` as a JSDoc comment indented by `indent`. */
function doc(text, indent = "") {
  return `${indent}/** ${text.replace(/\*\//g, "*\\/")} */\n`;
}

/** `value` as TypeScript source, indented by `indent` after its first line. */
function literal(value, indent) {
  return JSON.stringify(value, null, 2).replace(/\n/g, `\n${indent}`);
}

const { sources } = JSON.parse(fs.readFileSync(path.join(schemaRoot, "device-sources.json"), "utf8"));

// The result schemas, by file, in first-use order: each one's TS type is its `title`.
const results = new Map();
for (const source of sources) {
  for (const op of Object.values(source.ops)) {
    if (op.result.kind !== "json") throw new Error(`${source.path}: result kind ${op.result.kind} cannot be generated`);
    const file = op.result.schema;
    if (results.has(file)) continue;
    const title = load(file).title;
    if (typeof title !== "string" || !/^[A-Z][A-Za-z0-9]*$/.test(title)) {
      throw new Error(`core/schema/device/${file} needs a PascalCase title: it names the result type`);
    }
    results.set(file, title);
  }
}
const errorSchema = inline(load("error.json"), "error.json");

const types = await compile(
  {
    title: "DeviceResult",
    description: "The value of any device op (the result schemas under core/schema/device/).",
    anyOf: [...results.keys()].map(file => ({ $ref: file })),
  },
  "DeviceResult",
  { bannerComment: "", cwd: deviceDir },
);

let ts = `${BANNER}\n`;
ts += 'import type { Context } from "@earendil-works/chord/context";\n';
ts += 'import type { JsonObject } from "@earendil-works/pi-ai";\n';
ts += 'import { deviceRequest, type Request } from "../approvals.ts";\n\n';
ts += types.trimEnd() + "\n\n";

/** Each op's lines: its args type, and the wrapper line `bindSources` returns. */
const argTypes = [];
const sourceLines = [];
for (const source of sources) {
  const name = source.path.split("/").pop();
  const ops = Object.entries(source.ops);
  const single = ops.length === 1;
  const opLines = [];
  for (const [opName, op] of ops) {
    const fn = single ? name : `${name}.${opName}`;
    const argsType = single ? `${pascal(name)}Args` : `${pascal(name)}${pascal(opName)}Args`;
    let body = "";
    for (const [arg, kind] of Object.entries(op.args)) {
      const type = KIND_TYPES[kind.kind];
      if (type === undefined) throw new Error(`${source.path} ${opName}: argument kind ${kind.kind} has no TypeScript type`);
      body += doc(`Declared as \`${JSON.stringify(kind)}\`.`, "  ");
      body += `  ${arg}${kind.required === true ? "" : "?"}: ${type(kind)};\n`;
    }
    const rules = (op.rules ?? []).map(r => JSON.stringify(r)).join(", ");
    argTypes.push(
      doc(`The arguments of \`${fn}\` (\`${op.verb} ${source.path}\`, op \`${opName}\`)${rules ? `; rules ${rules}` : ""}.`) +
        `export type ${argsType} = {\n${body}};\n`,
    );
    const resultType = results.get(op.result.schema);
    const line =
      doc(`\`${op.verb} ${source.path}\` op \`${opName}\` ("${op.card.line}"), resolving with a \`${resultType}\`.`, single ? "    " : "      ") +
      `${single ? "    " + name : "      " + opName}: op<${argsType}, ${resultType}>(invoke, ${JSON.stringify(op.verb)}, ${JSON.stringify(source.path)}, ${JSON.stringify(opName)}, ${JSON.stringify(resultType)}${op.result.list ? `, ${JSON.stringify(op.result.list.pointer)}` : ""}),\n`;
    opLines.push(line);
  }
  sourceLines.push(single ? opLines[0] : `${doc(`The ops of ${source.path} (${source.title}).`, "    ")}    ${name}: {\n${opLines.join("")}    },\n`);
}

ts += argTypes.join("\n") + "\n";
ts += `/** A JSON Schema with nothing left to resolve: no \`$ref\`, \`$id\`, \`$schema\` or \`$defs\`. */
export type JsonSchema = { readonly [k: string]: unknown };

/**
 * Sends one op to the host: \`device_read\` for \`read\`, \`device_call\` for \`call\` (src/pidroid/device.ts binds it to
 * an extension). Resolves with the value Rust checked against the op's result schema; rejects with a \`DeviceError\`.
 */
export type DeviceInvoke = (
  verb: "read" | "call",
  path: string,
  op: string,
  args: JsonObject,
  context?: Context,
) => Promise<unknown>;

/**
 * One op of a device source. Call it with the op's arguments and, inside a tool call, the call's \`context\`, so the
 * user's answer on that call's card covers it. It resolves with the typed value and rejects with a typed
 * \`DeviceError\`; it checks nothing and writes no text.
 */
export type DeviceOp<A, R> = {
  (args: A, context?: Context): Promise<R>;
  /** The op's request, for \`declareCapabilities\`: \`{verb, path, args: {op, ...args}}\`, keys sorted. */
  request(args: A): Request;
  /** The op's result schema, every \`$ref\` inlined. */
  readonly schema: JsonSchema;
  /** A tool's \`structuredOutputSchema\`: \`{oneOf: [schema, {error: DeviceErrorData}]}\`. */
  readonly toolSchema: JsonSchema;
  /** A list op's JSON Pointer to the result's list array (the declaration's \`result.list.pointer\`); else absent. */
  readonly listPointer?: string;
};

/**
 * \`value\` and everything in it frozen. The schemas are shared by every extension's binding, so none may change
 * what another's tool results are checked against.
 */
function deepFreeze<T>(value: T): T {
  if (value !== null && typeof value === "object" && !Object.isFrozen(value)) {
    for (const v of Object.values(value)) deepFreeze(v);
    Object.freeze(value);
  }
  return value;
}

/** \`DeviceErrorData\` (core/schema/device/error.json): the eight codes of a typed device error. */
export const DEVICE_ERROR_SCHEMA: JsonSchema = deepFreeze(${literal(errorSchema, "")});

/** Each result schema, every \`$ref\` inlined, by its type's name. */
const SCHEMAS: { readonly [type: string]: JsonSchema } = deepFreeze({
${[...results].map(([file, title]) => `  ${title}: ${literal(inline(load(file), file), "  ")},\n`).join("")}});

/** Each result's tool schema: the result, or \`{error}\`. Built once, so Durable compiles each once. */
const TOOL_SCHEMAS: { readonly [type: string]: JsonSchema } = deepFreeze(
  Object.fromEntries(
    Object.entries(SCHEMAS).map(([type, schema]) => [
      type,
      {
        oneOf: [schema, { type: "object", properties: { error: DEVICE_ERROR_SCHEMA }, required: ["error"] }],
      },
    ]),
  ),
);

/** The op \`name\` of source \`path\`, sent through \`invoke\`, with its builder, its schemas and its list pointer. */
function op<A extends object, R>(
  invoke: DeviceInvoke,
  verb: "read" | "call",
  path: string,
  name: string,
  result: string,
  listPointer?: string,
): DeviceOp<A, R> {
  const run = (args: A, context?: Context) => invoke(verb, path, name, args as JsonObject, context) as Promise<R>;
  return Object.assign(run, {
    request: (args: A) => deviceRequest(verb, path, name, args as JsonObject),
    schema: SCHEMAS[result],
    toolSchema: TOOL_SCHEMAS[result],
    ...(listPointer === undefined ? {} : { listPointer }),
  });
}

/**
 * The wrappers of every release source, sent through \`invoke\`: a source with one op is that op, named by its path's
 * last segment; a source with several is an object of its ops (P3).
 */
export function bindSources(invoke: DeviceInvoke) {
  return {
${sourceLines.join("")}  };
}
`;

fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, ts);
