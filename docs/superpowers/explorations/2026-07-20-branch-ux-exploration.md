# Branch UX Exploration

**Date:** 2026-07-20
**Status:** Exploration (no commitment)
**Scope:** What a session branch/fork navigation UX in PiDroid would require, given the `get_entries`/`get_tree` RPC plumbing added by the Pi 0.80.10 migration spec. Research only — no design approval, no implementation. The migration spec ships the *plumbing*; this doc scopes the *feature*.

## 1. Background

Pi sessions are trees, not linear logs: you can fork/branch from any point and the session persists a tree of entries. Pi 0.80.3 added `get_entries` / `get_tree` RPC so a client can read session entries and tree snapshots; Pi's TUI has a `/tree` navigator. PiDroid currently presents a **linear** transcript and does not expose branching, even though the underlying `SessionManager` supports it.

The migration spec adds `get_entries`/`get_tree` (+ client methods + wire types) but explicitly builds **no** branch UI. This exploration enumerates what the UI would take.

## 2. What the plumbing gives us

After the migration:
- `get_tree` → a snapshot of the session's tree structure (nodes, parent/child relationships, labels, per-branch activity).
- `get_entries` → the entries (messages/tool calls/etc.) for a given path/branch.

That is enough to *render* a tree and *read* any branch. It is **not** enough to *create* or *switch* branches — that needs fork/branch operations.

**Update (Task 13, migration):** the read plumbing predicted above now exists — `get_entries`/`get_tree` RPC commands, `GetEntriesResult`/`GetTreeResult` wire types (`src/pi-rpc/types.ts`), server handlers (`src/agent/pi-rpc-server.ts`), and `PiRpcClient.getEntries()`/`getTree()` (`src/pi-rpc/client.ts`) — still with no UI or branch navigation built on top.

## 3. Gaps to a real branch UX

### 3.1 Mutating operations (fork / branch / switch)
The migration adds read-only tree access. A branch UX needs:
- **Fork/branch** from a selected entry (create a new branch at a point in history). Confirm the upstream session/RPC API (`SessionManager` fork/branch, and whether an RPC command exists or must be added).
- **Switch** the active branch (which path future prompts extend). Determine how the active `AgentSession` re-points at a branch and whether that requires a session rebind on the RPC server.
- Interaction with PiDroid's **OPFS session storage** and the worker-boot prune sweep — forking must not corrupt the JSONL file layout (`home/user/.pi/agent/sessions/<safe-cwd>/…`) or leave orphaned files.

### 3.2 UI surface
- A **tree navigator** view (list or graph) showing branches, labels, and the current node — the mobile analog of `/tree`. Must be legible on a phone: likely an indented/collapsible list rather than a graph.
- Affordances to **fork here**, **switch to branch**, **label/rename** a branch, and jump the transcript to a node.
- Reflecting the active branch in the main `ChatView` (breadcrumb / indicator), since the linear transcript now shows one path through a tree.

### 3.3 State & cross-component concerns
- The transcript, footer (session stats), and tree view must stay consistent when the active branch changes — this is inherently a **cross-tab/cross-component** feature (a switch in the tree view changes the transcript), so it is a **journey-test** feature by policy.
- Branch switching must survive worker restart (foreground-service re-host) — the active branch is session state.
- Session-list interactions: how branches relate to PiDroid's existing session selector.

### 3.4 Events
- A tree-changed / active-branch-changed RPC event so all views update when the tree mutates (fork, label, switch) from anywhere.

## 4. Rough shape of the work (if pursued)

1. **RPC layer:** add fork/branch/switch/label commands + a tree-changed event (read side already done by the migration).
2. **Worker/session layer:** map those onto `SessionManager`/`AgentSession`, handle OPFS file implications and session rebind.
3. **UI:** a mobile tree navigator + fork/switch/label affordances + active-branch indicator in `ChatView`.
4. **Tests:** unit (session tree ops, OPFS integrity), Playwright (navigator interactions), Android (real OPFS + session rebind), and a **journey** test (fork in the navigator → prompt on the new branch → switch back → transcript reflects the right path → survives worker restart).

Rough size: **L–XL** (multi-day), dominated by the mutating-operation correctness (session/OPFS integrity, rebind) and the cross-component state consistency — not by the tree rendering itself.

## 5. Open questions to resolve before designing

- Does upstream expose fork/branch/switch over **RPC**, or only via `SessionManager` in-process (requiring PiDroid to add RPC commands)?
- How does an active-branch switch interact with the RPC server's session rebind and `applySessionGuards`?
- What does forking do to the on-disk JSONL layout, and does the boot prune sweep stay correct?
- Is a full tree graph warranted on mobile, or is a collapsible branch list sufficient for v1?

**Recommendation:** treat branch UX as a **separate future project** with its own brainstorming → spec → plan cycle. The migration's read-only plumbing is a low-cost enabler that makes a later prototype (render-only tree view) cheap to spike before committing to the mutating-operation work.
