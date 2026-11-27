// `pidroid:db` (spec §7.7): an extension's own SQLite database, `<data>/db/ext/<ext>.db`, over the Rust `sql_*` host
// functions. Rust checks `db:<ext>` (default allow) when the database is opened, and only then: a grant revoked later
// does not close a database already open (`db:` is advisory, spec §7.3). Each built-in imports its own instance
// (build-plugin.mjs), bound to its extension name, which is also its namespace.
import type { Context } from "@earendil-works/chord/context";
import type { SqliteDatabase } from "@earendil-works/chord/sqlite";
import { callOf } from "../approvals.ts";
import { hostSqliteDatabase } from "../storage.ts";

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /** Opens the extension's database; inside a tool call, pass its `context` so Rust names the call (ruling O9). */
  open(context?: Context): Promise<SqliteDatabase>;
} {
  return {
    ext,
    open: context => {
      const call = context === undefined ? undefined : callOf(context);
      return hostSqliteDatabase({ namespace: ext, ext, ...(call === undefined ? {} : { call }) });
    },
  };
}
