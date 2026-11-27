// SqliteDatabase over the Rust sql_* host functions (core/pidroid-core/src/storage).
// Rust owns the file, the locked-down connection and value encoding; this module owns ordering:
// a transaction holds an internal queue lock, and every other database call waits for it.
import type { SqliteDatabase, SqliteExecutor, SqliteValue } from "@earendil-works/chord/sqlite";
import { hostCall } from "./host.ts";

type Handle = number;

/** Runs operations one at a time, in call order. */
class SerialQueue {
  private tail: Promise<unknown> = Promise.resolve();

  run<T>(operation: () => Promise<T>): Promise<T> {
    const result = this.tail.then(operation);
    this.tail = result.then(
      () => {},
      () => {},
    );
    return result;
  }
}

/** Issues SQL on `handle`; `check` runs before each call (a no-op for the database itself). */
class HostExecutor implements SqliteExecutor {
  constructor(
    protected readonly handle: Handle,
    private readonly check: () => void = () => {},
  ) {}

  async exec(sql: string): Promise<void> {
    this.check();
    await hostCall("sql_exec", { handle: this.handle, sql });
  }

  async run(sql: string, ...params: SqliteValue[]): Promise<void> {
    this.check();
    await hostCall("sql_run", { handle: this.handle, sql, params });
  }

  async runCounted(sql: string, ...params: SqliteValue[]): Promise<number> {
    this.check();
    const { changes } = await hostCall<{ changes: number }>("sql_run_counted", { handle: this.handle, sql, params });
    return changes;
  }

  async get<T extends object>(sql: string, ...params: SqliteValue[]): Promise<T | undefined> {
    this.check();
    const { row } = await hostCall<{ row: T | null }>("sql_get", { handle: this.handle, sql, params });
    return row ?? undefined;
  }

  async all<T extends object>(sql: string, ...params: SqliteValue[]): Promise<T[]> {
    this.check();
    const { rows } = await hostCall<{ rows: T[] }>("sql_all", { handle: this.handle, sql, params });
    return rows;
  }
}

class HostSqliteDatabase implements SqliteDatabase {
  private readonly queue = new SerialQueue();
  private readonly direct: HostExecutor;
  private closed = false;

  constructor(private readonly handle: Handle) {
    this.direct = new HostExecutor(handle, () => this.checkOpen());
  }

  private checkOpen(): void {
    if (this.closed) throw new Error("SQLite database is closed");
  }

  exec(sql: string): Promise<void> {
    return this.queue.run(() => this.direct.exec(sql));
  }

  run(sql: string, ...params: SqliteValue[]): Promise<void> {
    return this.queue.run(() => this.direct.run(sql, ...params));
  }

  runCounted(sql: string, ...params: SqliteValue[]): Promise<number> {
    return this.queue.run(() => this.direct.runCounted(sql, ...params));
  }

  get<T extends object>(sql: string, ...params: SqliteValue[]): Promise<T | undefined> {
    return this.queue.run(() => this.direct.get<T>(sql, ...params));
  }

  all<T extends object>(sql: string, ...params: SqliteValue[]): Promise<T[]> {
    return this.queue.run(() => this.direct.all<T>(sql, ...params));
  }

  transaction<T>(callback: (transaction: SqliteExecutor) => Promise<T>): Promise<T> {
    return this.queue.run(async () => {
      this.checkOpen();
      await hostCall("sql_begin", { handle: this.handle });
      const scope = { active: true };
      const tx = new HostExecutor(this.handle, () => {
        if (!scope.active) throw new Error("SQLite transaction handle is no longer active");
      });
      // As chord's Node adapter: a failed COMMIT is rolled back like a failed callback.
      try {
        const result = await callback(tx);
        scope.active = false;
        await hostCall("sql_commit", { handle: this.handle });
        return result;
      } catch (error) {
        scope.active = false;
        try {
          await hostCall("sql_rollback", { handle: this.handle });
        } catch (rollbackError) {
          throw new AggregateError([error, rollbackError], "SQLite transaction failed and rollback failed");
        }
        throw error;
      }
    });
  }

  close(): Promise<void> {
    return this.queue.run(async () => {
      if (this.closed) return;
      this.closed = true;
      await hostCall("sql_close", { handle: this.handle });
    });
  }
}

/**
 * Which database `sql_open` opens: `name` (`^[a-z0-9_-]{1,64}\.db$`) in the host's database directory, or the
 * `pidroid:db` database of `namespace` (`^[a-z0-9_-]{1,64}$`), which Rust checks against `db:<namespace>` for
 * extension `ext` and tool call `call`.
 */
export type OpenTarget = { name: string } | { namespace: string; ext: string; call?: string };

export async function hostSqliteDatabase(target: OpenTarget): Promise<SqliteDatabase> {
  const { handle } = await hostCall<{ handle: Handle }>("sql_open", target);
  return new HostSqliteDatabase(handle);
}
