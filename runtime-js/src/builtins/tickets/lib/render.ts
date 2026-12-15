// The text tk prints for each listing (docs/superpowers/references/tk-v0.3.2.md §3, §4). Each function returns what
// the command writes to stdout, including the final newline; an empty listing is the empty string.
import type { Cycle, TreeRow, View } from "./graph.ts";

/** awk's `%-8s`. */
const id8 = (id: string): string => id.padEnd(8);

const lines = (rows: readonly string[]): string => rows.map(r => `${r}\n`).join("");

/** `ls`: `<id> [<status>] - <title>`, then ` <- [<deps>]` when there are deps. */
export function listText(rows: readonly View[]): string {
  return lines(rows.map(r => `${id8(r.id)} [${r.status}] - ${r.title}${r.deps.length > 0 ? ` <- [${r.deps.join(", ")}]` : ""}`));
}

/** `ready`: `<id> [P<priority>][<status>] - <title>`. */
export function readyText(rows: readonly View[]): string {
  return lines(rows.map(r => `${id8(r.id)} [P${r.priority}][${r.status}] - ${r.title}`));
}

/** `blocked`: the ready row plus ` <- [<the deps that are not closed>]`. */
export function blockedText(rows: readonly (View & { blockedBy: string[] })[]): string {
  return lines(rows.map(r => `${id8(r.id)} [P${r.priority}][${r.status}] - ${r.title} <- [${r.blockedBy.join(", ")}]`));
}

/** `closed`: `<id> [<status>] - <title>`. */
export function closedText(rows: readonly View[]): string {
  return lines(rows.map(r => `${id8(r.id)} [${r.status}] - ${r.title}`));
}

/** `dep tree`: `<id> [<status>] <title>` under the drawing characters. */
export function treeText(rows: readonly TreeRow[]): string {
  return lines(rows.map(r => `${r.lead}${r.id} [${r.status}] ${r.title}`));
}

/** `dep cycle`: each cycle with its members, a blank line between cycles. */
export function cyclesText(cycles: readonly Cycle[], idx: ReadonlyMap<string, View>): string {
  if (cycles.length === 0) return "No dependency cycles found\n";
  const out: string[] = [];
  cycles.forEach((c, n) => {
    if (n > 0) out.push("");
    out.push(`Cycle ${n + 1}: ${c.path.join(" -> ")}`);
    for (const id of c.members) out.push(`  ${id8(id)} [${idx.get(id)!.status}] ${idx.get(id)!.title}`);
  });
  return lines(out);
}

/** One `show` row: `- <id> [<status>] <title>`; a ticket that does not exist has an empty status and title. */
export function showRow(id: string, v: (Pick<View, "status" | "title"> & { malformed?: boolean }) | undefined): string {
  if (v?.malformed) return `- ${id} (malformed: .tickets/${id}.md)`;
  return `- ${id} [${v?.status ?? ""}] ${v?.title ?? ""}`;
}

/** One line per skipped file, as the listings append them. */
export function skippedLines(skipped: readonly { name: string; reason: string }[]): string[] {
  return skipped.map(s => `Skipped .tickets/${s.name}.md: ${s.reason}`);
}
