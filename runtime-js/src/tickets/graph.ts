// What the listings read out of a folder of tickets: a flat view of each ticket, the dependency graph, the dependency
// tree and the cycle search (docs/superpowers/references/tk-v0.3.2.md §3, §4, §6).
import { type Ticket, parseList } from "./format.ts";

/** The part of a ticket the listings use. */
export type View = {
  /** The `id:` line. A file without one is not listed, as in tk. */
  id: string;
  /** The file's name without `.md`. */
  name: string | undefined;
  status: string;
  title: string;
  /** Always set: a ticket without a priority line counts as `2`. */
  priority: string;
  type: string;
  assignee: string;
  tags: string[];
  deps: string[];
  links: string[];
  parent: string;
  created: string;
};

/**
 * tk reads `id`, `status`, `deps`, `assignee`, `priority` and `tags` as the text between the first and second `: `
 * of the line (awk `FS=": "`), so a value holding `: ` is cut there.
 */
function field2(t: Ticket, key: string): string {
  return (t.field(key) ?? "").split(": ")[0]!;
}

/** The ticket as the listings see it; undefined for a file with no `id:` line. */
export function viewOf(t: Ticket): View | undefined {
  const id = field2(t, "id");
  if (id === "") return undefined;
  return {
    id,
    name: t.name,
    status: field2(t, "status"),
    title: t.title ?? "",
    priority: field2(t, "priority") || "2",
    type: t.type ?? "",
    assignee: field2(t, "assignee"),
    tags: parseList(field2(t, "tags")),
    deps: parseList(field2(t, "deps")),
    links: parseList(field2(t, "links")),
    parent: field2(t, "parent"),
    created: t.created ?? "",
  };
}

/** The views by id; when two files claim one id the later file wins, as in tk. */
export function indexViews(tickets: readonly Ticket[]): Map<string, View> {
  const out = new Map<string, View>();
  for (const t of tickets) {
    const v = viewOf(t);
    if (v) out.set(v.id, v);
  }
  return out;
}

export function isActive(status: string): boolean {
  return status === "open" || status === "in_progress";
}

/** The deps that are not `closed`; a dep with no ticket counts as not closed. */
export function unclosedDeps(v: View, idx: ReadonlyMap<string, View>): string[] {
  return v.deps.filter(d => idx.get(d)?.status !== "closed");
}

export function byBytes(a: string, b: string): number {
  return a < b ? -1 : a > b ? 1 : 0;
}

const NUMERIC = /^[ \t\n]*[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?[ \t\n]*$/;

/** awk's `<`: two numeric-looking strings compare as numbers (so `10` is after `9`), anything else as strings. */
export function awkCompare(a: string, b: string): number {
  if (NUMERIC.test(a) && NUMERIC.test(b)) return Math.sign(Number(a) - Number(b));
  return byBytes(a, b);
}

/** The ids on a dependency path from `from` to `to` (both included), following `deps`; undefined when none. */
export function depPath(idx: ReadonlyMap<string, View>, from: string, to: string): string[] | undefined {
  const seen = new Set<string>();
  const walk = (id: string, path: string[]): string[] | undefined => {
    if (id === to) return [...path, id];
    if (seen.has(id)) return undefined;
    seen.add(id);
    for (const d of idx.get(id)?.deps ?? []) {
      const found = walk(d, [...path, id]);
      if (found) return found;
    }
    return undefined;
  };
  return walk(from, []);
}

/** Tickets that list `target` in their deps and are not closed, in byte order of id. */
export function blockingOf(idx: ReadonlyMap<string, View>, target: string): View[] {
  return [...idx.values()].filter(v => v.status !== "closed" && v.deps.includes(target)).sort((a, b) => byBytes(a.id, b.id));
}

/** Tickets whose `parent:` is `target`, in byte order of id. */
export function childrenOf(idx: ReadonlyMap<string, View>, target: string): View[] {
  return [...idx.values()].filter(v => v.parent === target).sort((a, b) => byBytes(a.id, b.id));
}

export type TreeRow = {
  id: string;
  status: string;
  title: string;
  /** 0 for the root. */
  depth: number;
  /** The drawing characters before the id (`""` for the root). */
  lead: string;
};

/**
 * `dep tree` (§4). A node is printed once, at the deepest depth where it appears, unless `full`. Children go by the
 * depth of their deepest descendant, then by id; the last one gets `└── `. A dep with no ticket is skipped and a node
 * already on the path from the root is not entered again. This follows tk's algorithm step by step.
 */
export function depTree(idx: ReadonlyMap<string, View>, root: string, full: boolean): TreeRow[] {
  const onPath = (path: string, id: string): boolean => path.includes(`:${id}:`);

  // The deepest depth at which each node can be reached without repeating a node on the path.
  const maxDepth = new Map<string, number>();
  const walk: { id: string; depth: number; path: string }[] = [{ id: root, depth: 0, path: ":" }];
  while (walk.length > 0) {
    const { id, depth, path } = walk.pop()!;
    const v = idx.get(id);
    if (!v || onPath(path, id)) continue;
    if (!maxDepth.has(id) || depth > maxDepth.get(id)!) maxDepth.set(id, depth);
    for (let i = v.deps.length - 1; i >= 0; i--) walk.push({ id: v.deps[i]!, depth: depth + 1, path: `${path}${id}:` });
  }

  // The depth of the deepest descendant of each node.
  const subtree = new Map<string, number>();
  const post: { id: string; path: string; phase: number }[] = [{ id: root, path: ":", phase: 0 }];
  while (post.length > 0) {
    const f = post[post.length - 1]!;
    const v = idx.get(f.id);
    if (!v || onPath(f.path, f.id)) { post.pop(); continue; }
    if (f.phase === 0) {
      f.phase = 1;
      for (let i = v.deps.length - 1; i >= 0; i--) {
        const c = v.deps[i]!;
        if (!subtree.has(c)) post.push({ id: c, path: `${f.path}${f.id}:`, phase: 0 });
      }
    } else {
      let deepest = maxDepth.get(f.id) ?? 0;
      for (const c of v.deps) if ((subtree.get(c) ?? -1) > deepest) deepest = subtree.get(c)!;
      subtree.set(f.id, deepest);
      post.pop();
    }
  }

  const printed = new Set<string>([root]);
  const rootView = idx.get(root)!;
  const rows: TreeRow[] = [{ id: root, status: rootView.status, title: rootView.title, depth: 0, lead: "" }];
  type Item = { id: string; depth: number; prefix: string; connector: string; path: string };
  const pending: Item[] = [];

  const pushChildren = (id: string, depth: number, prefix: string, path: string): void => {
    const kids = (idx.get(id)?.deps ?? []).filter(c =>
      (full || !printed.has(c)) && maxDepth.has(c) && (full || depth + 1 === maxDepth.get(c)) && !onPath(path, c));
    kids.sort((a, b) => ((subtree.get(a) ?? 0) - (subtree.get(b) ?? 0)) || byBytes(a, b));
    for (let i = kids.length - 1; i >= 0; i--) {
      pending.push({ id: kids[i]!, depth: depth + 1, prefix, connector: i === kids.length - 1 ? "└── " : "├── ", path });
    }
  };

  pushChildren(root, 0, "", `:${root}:`);
  while (pending.length > 0) {
    const { id, depth, prefix, connector, path } = pending.pop()!;
    const v = idx.get(id);
    if (!v) continue;
    if (!full && printed.has(id)) continue;
    if (onPath(path, id)) continue;
    if (!full && depth !== maxDepth.get(id)) continue;
    rows.push({ id, status: v.status, title: v.title, depth, lead: `${prefix}${connector}` });
    if (!full) printed.add(id);
    pushChildren(id, depth, prefix + (connector === "└── " ? "    " : "│   "), `${path}${id}:`);
  }
  return rows;
}

export type Cycle = {
  /** The ids as the search met them: from where the path closed on itself, back to that id. */
  path: string[];
  /** The ids of the cycle, rotated to start at the smallest. */
  members: string[];
};

/**
 * `dep cycle` (§4): the cycles among tickets that are not `closed`, found by a depth-first search from each id in byte
 * order. Every closing edge found gives one cycle, and the same cycle is reported once. A node that was searched
 * without finding a cycle is never searched again, so nothing is reported that is not a real cycle.
 */
export function findCycles(idx: ReadonlyMap<string, View>): Cycle[] {
  const live = new Map([...idx].filter(([, v]) => v.status !== "closed"));
  const state = new Map<string, 1 | 2>();
  const seen = new Set<string>();
  const cycles: Cycle[] = [];
  const path: string[] = [];

  const visit = (id: string): void => {
    state.set(id, 1);
    path.push(id);
    for (const c of live.get(id)!.deps) {
      if (!live.has(c)) continue;
      const s = state.get(c);
      if (s === 1) {
        const loop = path.slice(path.indexOf(c));
        let min = 0;
        for (let i = 1; i < loop.length; i++) if (loop[i]! < loop[min]!) min = i;
        const members = [...loop.slice(min), ...loop.slice(0, min)];
        const key = members.join(",");
        if (!seen.has(key)) {
          seen.add(key);
          cycles.push({ path: [...loop, c], members });
        }
      } else if (s === undefined) {
        visit(c);
      }
    }
    path.pop();
    state.set(id, 2);
  };

  for (const id of [...live.keys()].sort(byBytes)) if (!state.has(id)) visit(id);
  return cycles;
}
