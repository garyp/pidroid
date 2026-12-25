// Resource paths in the runtime (Phase 6 design "Paths", B14): the helpers that mirror Rust's builders
// (`core/pidroid-core/src/broker/path.rs`), so declarations can name a request's path before any host call. Rust is
// the only boundary and refuses any path its builder would not write; both sides pass the shared vectors
// (`core/schema/tests/path-vectors.json`, `test/paths.test.mjs`). Each helper throws on input Rust would refuse.

/** The VFS mounts; an `fs` path lies in one of them. */
const MOUNTS = ["/files", "/inbox", "/workspace", "/extensions", "/shared", "/resources"];

/** The path of agent UI surfaces (`write /ui/surfaces`). */
export const SURFACES_PATH = "/ui/surfaces";

/** Control, format, surrogate and line/paragraph separator characters: what Rust's `card_unsafe` refuses. */
const CARD_UNSAFE = /[\p{Cc}\p{Cf}\p{Cs}\p{Zl}\p{Zp}]/u;
/** Rust's `is_identifier`: 1-128 characters of `[A-Za-z0-9._-]`. */
const IDENTIFIER = /^[A-Za-z0-9._-]{1,128}$/;
/** A dotted-decimal IPv4 host, as the URL parser writes every IPv4 literal. */
const IPV4 = /^\d+\.\d+\.\d+\.\d+$/;

function refuse(what: string): never {
  throw new Error(`invalid path: ${what}`);
}

function checkText(what: string, s: string): void {
  if (CARD_UNSAFE.test(s)) refuse(`${what} ${JSON.stringify(s)} contains a control or format character`);
}

/**
 * `/fs` + the normalized VFS path (`.` and `..` resolved, repeated `/` collapsed), or `undefined` outside every mount.
 * Throws on a relative path, a control or format character, or a `..` above `/`.
 */
export function fsPath(vfs: string): string | undefined {
  checkText("path", vfs);
  if (!vfs.startsWith("/")) refuse(`path ${JSON.stringify(vfs)} must be absolute`);
  const parts: string[] = [];
  for (const seg of vfs.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") {
      if (parts.pop() === undefined) refuse(`path ${JSON.stringify(vfs)} climbs above /`);
    } else parts.push(seg);
  }
  const normalized = `/${parts.join("/")}`;
  const mount = `/${parts[0] ?? ""}`;
  return MOUNTS.includes(mount) ? `/fs${normalized}` : undefined;
}

/** `fsPath` of a folder + `/`: what it holds, which taking it away writes (Rust `path::fs_contents`). Not of a mount. */
export function fsContentsPath(vfs: string): string | undefined {
  const folder = fsPath(vfs);
  return folder === undefined || MOUNTS.includes(folder.slice("/fs".length)) ? undefined : `${folder}/`;
}

/** `<scheme>[:<port>]` and the host segment of an `http(s)` URL (Rust `http_parts`). */
function httpParts(url: string): { scheme: string; host: string; pathname: string } {
  checkText("url", url);
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    refuse(`url ${JSON.stringify(url)} is not a URL`);
  }
  if (u.protocol !== "http:" && u.protocol !== "https:") refuse(`url ${JSON.stringify(url)} is not http(s)`);
  if (u.username !== "" || u.password !== "") refuse(`url ${JSON.stringify(url)} has credentials`);
  const name = u.hostname;
  let host: string;
  if (name.startsWith("[") || IPV4.test(name)) host = name;
  else {
    // A trailing-dot host is its own host, written unreversed; any other empty label is refused.
    const labels = name.endsWith(".") ? name.slice(0, -1) : name;
    if (labels === "" || labels.split(".").includes("")) refuse(`url ${JSON.stringify(url)} has an empty host label`);
    host = name.endsWith(".") ? name : name.split(".").reverse().join(".");
  }
  const scheme = u.protocol.slice(0, -1);
  return { scheme: u.port === "" ? scheme : `${scheme}:${u.port}`, host, pathname: u.pathname };
}

/** `/net/<scheme>[:<port>]/<reversed host>/<url path>`: the query and fragment are not part of it (B3, B39). */
export function netPath(url: string): string {
  const { scheme, host, pathname } = httpParts(url);
  return `/net/${scheme}/${host}${pathname}`;
}

/** The origin path of `url`: `/net/<scheme>[:<port>]/<reversed host>/`. */
export function netOriginPath(url: string): string {
  const { scheme, host } = httpParts(url);
  return `/net/${scheme}/${host}/`;
}

function identifier(what: string, s: string): string {
  if (!IDENTIFIER.test(s) || s === "." || s === "..") refuse(`${what} ${JSON.stringify(s)} must be 1-128 characters of [A-Za-z0-9._-]`);
  return s;
}

/** `/mcp/<server>/<tool>`. */
export function mcpPath(server: string, tool: string): string {
  return `/mcp/${identifier("server", server)}/${identifier("tool", tool)}`;
}

/** `/schedules/<conversationId>`: a conversation id is a positive decimal safe integer, written as `String(n)` writes it. */
export function schedulePath(conversationId: string): string {
  if (!/^[1-9][0-9]*$/.test(conversationId) || !Number.isSafeInteger(Number(conversationId))) {
    refuse(`conversation id ${JSON.stringify(conversationId)} must be a positive decimal safe integer`);
  }
  return `/schedules/${conversationId}`;
}

/** `/model/<provider>`. */
export function modelPath(provider: string): string {
  return `/model/${identifier("provider", provider)}`;
}
