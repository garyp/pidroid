// pi-ai's `ModelsStore` over a database of its own: each provider's model list as last fetched, so a fresh runtime has
// the list before (or without) the network. pi-ai reads an entry at the start of a refresh and writes it at the end
// (`createModels({ modelsStore })`, pi-ai 1.12.0 README "Custom Providers", `dist/models-store.d.ts`).
//
// It is a cache. A failure here is logged and reads as no entry, because pi-ai would fail the refresh for it. The
// entries outlive an app update, so a field a provider adds to its models later must be optional.
import type { ModelsStore, ModelsStoreEntry } from "@earendil-works/pi-ai";
import type { SqliteDatabase } from "@earendil-works/chord/sqlite";

/** The database's name in the host's database directory. */
export const MODELS_DB = "models.db";

type Database = Pick<SqliteDatabase, "exec" | "run" | "get" | "close">;

/** `json` as an entry, or undefined when it is not one. */
function entryOf(json: string): ModelsStoreEntry | undefined {
  const entry = JSON.parse(json) as ModelsStoreEntry | null;
  if (!Array.isArray(entry?.models)) return undefined;
  const valid = entry.models.every(model => typeof model?.id === "string" && typeof model.provider === "string");
  return valid ? entry : undefined;
}

/** A store in the database `open` gives, opened on first use; `close` closes it. */
export function createModelsStore(open: () => Promise<Database>): { store: ModelsStore; close: () => Promise<void> } {
  let opened: Promise<Database> | undefined;
  const database = (): Promise<Database> =>
    (opened ??= open().then(async db => {
      await db.exec("CREATE TABLE IF NOT EXISTS models (provider TEXT PRIMARY KEY, entry TEXT NOT NULL)");
      return db;
    }));
  const attempt = async <T>(what: string, operation: (db: Database) => Promise<T>): Promise<T | undefined> => {
    try {
      return await operation(await database());
    } catch (error) {
      console.error(`pidroid: ${what} failed: ${error instanceof Error ? error.message : String(error)}`);
      return undefined;
    }
  };
  return {
    store: {
      read: id =>
        attempt(`reading the stored models of ${id}`, async db => {
          const row = await db.get<{ entry: string }>("SELECT entry FROM models WHERE provider = ?", id);
          return row === undefined ? undefined : entryOf(row.entry);
        }),
      write: (id, entry) =>
        attempt(`storing the models of ${id}`, db =>
          db.run("INSERT INTO models (provider, entry) VALUES (?, ?) ON CONFLICT (provider) DO UPDATE SET entry = excluded.entry", id, JSON.stringify(entry)),
        ),
      delete: id => attempt(`deleting the stored models of ${id}`, db => db.run("DELETE FROM models WHERE provider = ?", id)),
    },
    close: async () => {
      await (await opened?.catch(() => undefined))?.close();
    },
  };
}
