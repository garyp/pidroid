// What a code-mode script gets from `ticket_list` and `ticket_show`, and the caps that keep it well under the 4 MiB
// limit on a reply into the script's VM. Ticket files are whatever a repository holds, so every string and list from
// them is bounded here. `truncated`: entries of a list were left out and cannot be paged. `cut`: a string was
// shortened.
import { arr, bool, int, lit, obj, opt, str, union, type Static } from "@earendil-works/pi-schema";
import { STATED_PRIORITY, type View } from "./lib/graph.ts";

/** Entries of a top-level list. */
const MAX_ROWS = 500;
/** Entries of a list inside a row (tags, deps, a cycle's ids). */
const MAX_ITEMS = 100;
/** Characters of a string inside a row. */
const MAX_STRING = 1000;
/** Bytes of JSON the rows of one value take together, and, apart from them, its body or file text. */
const MAX_BYTES = 512 * 1024;

const flag = (description: string) => bool({ description });
const rowFlags = () => ({
  cut: opt(flag("A string of this entry was shortened.")),
  truncated: opt(flag("A list of this entry was capped.")),
});
const listTruncated = () =>
  flag("Entries were left out, by `limit` or a cap (the closed view also reads only the most recently changed files); they cannot be paged.");

const view = () =>
  obj({
    id: str(),
    name: opt(str({ description: "The ticket file's name without .md." })),
    status: str(),
    title: str(),
    priority: opt(int({ description: "Absent when the file states no integer priority." })),
    type: str(),
    assignee: str(),
    tags: arr(str()),
    deps: arr(str()),
    links: arr(str()),
    parent: str(),
    created: str(),
    blockedBy: opt(arr(str(), { description: "The blocked view: the deps that are not closed." })),
    ...rowFlags(),
  });
const cycle = () => obj({ path: arr(str()), members: arr(str()), ...rowFlags() });
const related = () => obj({ id: str(), status: str(), title: str(), malformed: opt(bool()), ...rowFlags() });
const treeRow = () => obj({ id: str(), status: str(), title: str(), depth: int(), lead: str(), ...rowFlags() });
const skippedFile = () => obj({ file: str(), reason: str(), ...rowFlags() });

export const listOutput = union([
  obj({ mode: lit("tickets"), tickets: arr(view()), skipped: arr(skippedFile()), truncated: listTruncated() }),
  obj({ mode: lit("cycles"), cycles: arr(cycle()), skipped: arr(skippedFile()), truncated: listTruncated() }),
]);

export const showOutput = union([
  obj({
    mode: lit("ticket"),
    ticket: view(),
    blockers: arr(related()),
    blocking: arr(related()),
    children: arr(related()),
    linked: arr(related()),
    text: str({ description: "The file and the sections, as a direct call reads them." }),
    cut: flag("`text` was shortened."),
    truncated: flag("One of the four lists was capped."),
  }),
  obj({ mode: lit("tree"), tree: arr(treeRow()), skipped: arr(skippedFile()), truncated: listTruncated() }),
  obj({ mode: lit("body"), body: str(), cut: flag("`body` was shortened: do not write it back.") }),
]);

export type ListOutput = Static<typeof listOutput>;
export type ShowOutput = Static<typeof showOutput>;

/** At most `max` UTF-16 units of `s`, not splitting a character. */
function prefix(s: string, max: number): string {
  if (s.length <= max) return s;
  const last = s.charCodeAt(max - 1);
  return s.slice(0, last >= 0xd800 && last <= 0xdbff ? max - 1 : max);
}

const jsonBytes = (value: unknown): number => new TextEncoder().encode(JSON.stringify(value)).length;

/** `s`, or as much of its start as takes `MAX_BYTES` of JSON. */
export function boundedText(s: string): { text: string; cut: boolean } {
  let text = prefix(s, MAX_BYTES);
  for (let size = jsonBytes(text); size > MAX_BYTES; size = jsonBytes(text)) {
    text = prefix(text, Math.floor((text.length * MAX_BYTES) / size));
  }
  return { text, cut: text.length < s.length };
}

type Row = Record<string, unknown>;

/** A copy of `row` with its strings and lists capped, flagged when that left something out. */
export function boundedRow<T>(row: object): T {
  let cut = false;
  let truncated = false;
  const short = (s: string): string => {
    const kept = prefix(s, MAX_STRING);
    if (kept !== s) cut = true;
    return kept;
  };
  const out: Row = {};
  for (const [key, v] of Object.entries(row)) {
    if (v === undefined) continue;
    if (typeof v === "string") out[key] = short(v);
    else if (Array.isArray(v)) {
      if (v.length > MAX_ITEMS) truncated = true;
      out[key] = v.slice(0, MAX_ITEMS).map(short);
    } else out[key] = v;
  }
  return { ...out, ...(cut ? { cut } : {}), ...(truncated ? { truncated } : {}) } as T;
}

/** A ticket's row as a script gets it: `priority` is the number the file states, if it states an integer. */
export function scriptView({ priority: _, ...view }: View): object {
  const stated = view[STATED_PRIORITY];
  const n = stated !== undefined && /^[+-]?\d+$/.test(stated) ? Number(stated) : undefined;
  // `|| 0` turns -0, which JSON does not keep, into 0.
  return Number.isSafeInteger(n) ? { ...view, priority: n! || 0 } : view;
}

/** Caps the lists of one value, which share its byte budget with `held`, a row the value holds outside them. */
export function rowBudget(held?: object) {
  // Negative when `held` alone is larger than the budget: the lists are then empty.
  let room = MAX_BYTES - (held === undefined ? 0 : jsonBytes(held));
  const budget = {
    /** Some list lost entries. */
    truncated: false,
    take<T>(rows: readonly object[]): T[] {
      const out: T[] = [];
      for (const row of rows) {
        const next = out.length < MAX_ROWS ? boundedRow<T>(row) : undefined;
        const size = next === undefined ? 0 : jsonBytes(next) + 1;
        if (next === undefined || size > room) {
          budget.truncated = true;
          break;
        }
        room -= size;
        out.push(next);
      }
      return out;
    },
  };
  return budget;
}
