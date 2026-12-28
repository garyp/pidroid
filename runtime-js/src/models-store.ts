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

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/**
 * Whether `value` has the fields pi-ai's `AnyModel` requires, with their types (`dist/types.d.ts`), and objects where
 * the optional fields read for every listed model hold one. One model that lacks its `input` would make the model
 * picker throw for every provider.
 */
function isModel(value: unknown): boolean {
  if (!isObject(value)) return false;
  const { type, input, cost, headers, thinkingLevelMap, compat } = value;
  const chat = type === undefined || type === "chat";
  const numbers = chat ? ["contextWindow", "maxTokens"] : type === "classifier" ? ["contextWindow"] : [];
  return (
    ["id", "name", "api", "provider", "baseUrl"].every(key => typeof value[key] === "string") &&
    Array.isArray(input) &&
    input.every(kind => typeof kind === "string") &&
    isObject(cost) &&
    ["input", "output", "cacheRead", "cacheWrite"].every(key => typeof cost[key] === "number") &&
    numbers.every(key => typeof value[key] === "number") &&
    (!chat || typeof value.reasoning === "boolean") &&
    [headers, thinkingLevelMap, compat].every(field => field === undefined || isObject(field))
  );
}

/** `json` as an entry, or undefined when it is not one. */
function entryOf(json: string): ModelsStoreEntry | undefined {
  const entry: unknown = JSON.parse(json);
  if (!isObject(entry) || !Array.isArray(entry.models) || !entry.models.every(isModel)) return undefined;
  return entry as unknown as ModelsStoreEntry;
}

async function prepared(db: Database): Promise<Database> {
  try {
    await db.exec("CREATE TABLE IF NOT EXISTS models (provider TEXT PRIMARY KEY, entry TEXT NOT NULL)");
    return db;
  } catch (error) {
    await db.close().catch(() => {});
    throw error;
  }
}

/**
 * A store in the database `open` gives, opened on first use, and again on the next one if that failed; `close` closes
 * it.
 */
export function createModelsStore(open: () => Promise<Database>): { store: ModelsStore; close: () => Promise<void> } {
  let opened: Promise<Database> | undefined;
  const database = (): Promise<Database> => {
    if (opened === undefined) {
      const opening = open().then(prepared);
      opening.catch(() => {
        if (opened === opening) opened = undefined;
      });
      opened = opening;
    }
    return opened;
  };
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
