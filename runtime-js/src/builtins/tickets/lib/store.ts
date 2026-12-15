// A folder of ticket files, over a small file-system interface so the same code runs in the agent and in tests.
import { newId, prefixFor, resolve } from "./ids.ts";
import { parseTicket, type Ticket } from "./format.ts";

export type TicketFs = {
  /** File names (not paths) in `dir`; empty when it does not exist. */
  list(dir: string): Promise<string[]>;
  /** The file's text, or undefined when it does not exist. */
  read(path: string): Promise<string | undefined>;
  write(path: string, text: string): Promise<void>;
  /** Modification time in milliseconds, or undefined when the file does not exist. */
  mtime(path: string): Promise<number | undefined>;
  /** Creates `dir` and its parents; fine when it exists. */
  mkdir(dir: string): Promise<void>;
};

/** A ticket file that listings leave out. `reason` is `malformed frontmatter: <why>`. */
export type Skipped = { name: string; reason: string };

/** Why the ticket's frontmatter cannot be read, or undefined when it can. */
export function malformation(t: Ticket): string | undefined {
  try {
    t.data();
    return undefined;
  } catch (e) {
    if (!(e instanceof Error)) throw e;
    return e.message.split("\n")[0]!.replace(/^Error: \S+\.md: /, "");
  }
}

const PLAIN_NAME = /^[A-Za-z0-9_-]+$/;

/** The tickets of a repo folder `dir`, stored as `<dir>/.tickets/<id>.md`. */
export class TicketStore {
  readonly fs: TicketFs;
  readonly dir: string;
  readonly ticketsDir: string;

  constructor(fs: TicketFs, dir: string) {
    this.fs = fs;
    this.dir = dir.replace(/\/+$/, "") || "/";
    this.ticketsDir = `${this.dir === "/" ? "" : this.dir}/.tickets`;
  }

  path(name: string): string {
    return `${this.ticketsDir}/${name}.md`;
  }

  /** The names (ids) of the ticket files, in byte order. */
  async names(): Promise<string[]> {
    const files = await this.fs.list(this.ticketsDir);
    return files.filter(f => f.endsWith(".md")).map(f => f.slice(0, -3)).sort(byBytes);
  }

  /** Every ticket whose frontmatter is valid YAML, in byte order of id, and the files left out with the reason. */
  async scan(): Promise<{ tickets: Ticket[]; skipped: Skipped[] }> {
    const tickets: Ticket[] = [];
    const skipped: Skipped[] = [];
    for (const name of await this.names()) {
      const text = await this.fs.read(this.path(name));
      if (text === undefined) continue;
      const t = parseTicket(text, name);
      const reason = malformation(t);
      if (reason === undefined) tickets.push(t);
      else skipped.push({ name, reason });
    }
    return { tickets, skipped };
  }

  /** Every ticket with valid frontmatter, in byte order of id. */
  async all(): Promise<Ticket[]> {
    return (await this.scan()).tickets;
  }

  /** The ticket `query` names exactly or by a unique substring; throws tk's errors otherwise. */
  async get(query: string): Promise<Ticket> {
    const name = resolve(await this.names(), query);
    const text = await this.fs.read(this.path(name));
    if (text === undefined) throw new Error(`Error: ticket '${name}' not found`);
    const t = parseTicket(text, name);
    t.data(); // throws the error naming the file when its frontmatter is malformed
    return t;
  }

  /** Writes the ticket to `<name or id>.md`, creating the folder. */
  async save(t: Ticket): Promise<void> {
    const name = t.name ?? t.id;
    if (!name) throw new Error("Error: ticket has no id");
    // A name read from the folder is already a file name; an id comes from the file's text and must not reach
    // outside `.tickets`.
    if (t.name !== undefined ? /[/\\]/.test(name) : !PLAIN_NAME.test(name)) {
      throw new Error(`Error: invalid ticket id '${name}': use letters, digits, '-' and '_'`);
    }
    await this.fs.mkdir(this.ticketsDir);
    await this.fs.write(this.path(name), t.text());
  }

  /** A new id not used by any file here, with the folder's prefix (`prefixFor`) unless `prefix` is given. */
  async newId(prefix?: string): Promise<string> {
    const names = await this.names();
    const base = this.dir.split("/").filter(Boolean).pop() ?? "";
    return newId(prefix ?? prefixFor(base, names), new Set(names));
  }
}

function byBytes(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}
