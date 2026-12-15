// Ticket ids and partial-id resolution, as tk v0.3.2 (docs/superpowers/references/tk-v0.3.2.md §2).

// The runtime and Node both provide `crypto.getRandomValues`.
declare const crypto: { getRandomValues<T extends Uint8Array>(a: T): T };

/** An error whose message is a tk error line, `Error: ...`. */
export class TicketError extends Error {}

/**
 * The prefix for new ids. When the folder already has tickets and every id has the same prefix (the text before its
 * last `-`), that prefix. Otherwise tk's rule on the name of the repo folder: the first character of each word of the
 * name (words split at `-`, `_` and spaces), or, when that gives fewer than 2 characters, its first 3 characters.
 */
export function prefixFor(dirName: string, ids: readonly string[]): string {
  const prefixes = new Set(ids.map(id => id.slice(0, Math.max(id.lastIndexOf("-"), 0))));
  if (prefixes.size === 1) {
    const [p] = prefixes;
    if (p) return p;
  }
  const initials = dirName.replace(/[-_]/g, " ").split(/\s+/).filter(Boolean).map(w => Array.from(w)[0]!).join("");
  return Array.from(initials).length >= 2 ? initials : Array.from(dirName).slice(0, 3).join("");
}

const ALPHABET = "0123456789abcdefghijklmnopqrstuvwxyz";
// Bytes at or above this would make the first characters of the alphabet more likely.
const UNBIASED = 256 - (256 % ALPHABET.length);

/** `<prefix>-<4 characters of [0-9a-z]>` not in `taken`; draws again on a collision. */
export function newId(
  prefix: string,
  taken: ReadonlySet<string>,
  random: (a: Uint8Array) => Uint8Array = a => crypto.getRandomValues(a),
): string {
  for (let attempt = 0; attempt < 1000; attempt++) {
    let suffix = "";
    while (suffix.length < 4) {
      for (const b of random(new Uint8Array(8))) {
        if (b < UNBIASED && suffix.length < 4) suffix += ALPHABET[b % ALPHABET.length];
      }
    }
    const id = `${prefix}-${suffix}`;
    if (!taken.has(id)) return id;
  }
  throw new TicketError(`Error: no free ticket id with prefix '${prefix}'`);
}

/**
 * tk's `ticket_path`: the query, trimmed, names a ticket exactly, or else is a substring of exactly one id.
 * An exact match wins even when it is a substring of other ids. Unlike tk, `*`, `?` and `[` match themselves.
 */
export function resolve(ids: readonly string[], query: string): string {
  const q = query.trim();
  if (ids.includes(q)) return q;
  const found = ids.filter(id => id.includes(q));
  if (found.length === 1) return found[0]!;
  if (found.length > 1) throw new TicketError(`Error: ambiguous ID '${q}' matches multiple tickets`);
  throw new TicketError(`Error: ticket '${q}' not found`);
}
