/* Generated from core/schema/capabilities.schema.json by `npm run gen:types`. Do not edit. */

/**
 * What a request does at its path: read looks, write changes data read can see back, call triggers an action. The set is closed; no verb implies another.
 */
export type Verb = "read" | "write" | "call";

/**
 * A request: what one use of a resource does (verb) and where (path), with the use's own arguments (Phase 6 design "Requests"). Rust owns the path grammar and refuses any path its builders would not write.
 */
export interface Request {
  verb: Verb;
  /**
   * A canonical resource path: /fs/<VFS path>, /net/<scheme>[:<port>]/<reversed host>/<url path>, /mcp/<server>/<tool>, /model/<provider>, /ui/surfaces, /schedules/<conversationId> or /device/<source>; /ext for a permission an extension names with no resource.
   */
  path: string;
  /**
   * The use's own arguments, per root: none for fs, model and ui; {method, url} for a net page request (none for an origin path), with always_ask: true and, on a call, named: {key, title, rows, covers?} for a permission an extension names (always_ask and named alone on /ext); the tool call's arguments for mcp; the source's declared arguments, op included, for device; label, when, and optionally at (the raw local time, YYYY-MM-DDTHH:MM), zone, message, prompt, start and report for schedules.
   */
  args?: {
    [k: string]: unknown;
  };
}
