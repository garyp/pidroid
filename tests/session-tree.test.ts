import { describe, it, expect } from "vitest";
import { buildSessionTree, type SessionTreeItem } from "../src/ui/SessionTree";
import type { SessionInfo } from "@earendil-works/pi-coding-agent";

function makeSession(id: string, parentPath?: string): SessionInfo {
  return {
    path: `/sessions/${id}.jsonl`,
    id,
    cwd: "/",
    name: id,
    parentSessionPath: parentPath,
    created: new Date("2024-01-01T00:00:00Z"),
    modified: new Date("2024-01-01T00:00:00Z"),
    messageCount: 0,
    firstMessage: "",
    allMessagesText: "",
  };
}

describe("buildSessionTree", () => {
  it("returns root nodes for sessions without a parent", () => {
    const sessions = [makeSession("a"), makeSession("b")];
    const tree = buildSessionTree(sessions);
    expect(tree).toHaveLength(2);
    expect(tree.map((n) => n.session.id)).toEqual(
      expect.arrayContaining(["a", "b"]),
    );
    expect(tree[0]!.children).toHaveLength(0);
  });

  it("nests children under their parent", () => {
    const sessions = [
      makeSession("root"),
      makeSession("child", "/sessions/root.jsonl"),
    ];
    const tree = buildSessionTree(sessions);
    expect(tree).toHaveLength(1);
    expect(tree[0]!.session.id).toBe("root");
    expect(tree[0]!.children).toHaveLength(1);
    expect(tree[0]!.children[0]!.session.id).toBe("child");
  });

  it("handles orphaned sessions (parent not in list) as roots", () => {
    const sessions = [makeSession("orphan", "/sessions/gone.jsonl")];
    const tree = buildSessionTree(sessions);
    expect(tree).toHaveLength(1);
    expect(tree[0]!.session.id).toBe("orphan");
  });

  it("handles multi-level nesting", () => {
    const sessions = [
      makeSession("a"),
      makeSession("b", "/sessions/a.jsonl"),
      makeSession("c", "/sessions/b.jsonl"),
    ];
    const tree = buildSessionTree(sessions);
    expect(tree).toHaveLength(1);
    expect(tree[0]!.children[0]!.children[0]!.session.id).toBe("c");
  });

  it("treats sessions with empty-string parentSessionPath as roots", () => {
    const sessions = [makeSession("x", "")];
    const tree = buildSessionTree(sessions);
    expect(tree).toHaveLength(1);
    expect(tree[0]!.session.id).toBe("x");
  });

  it("supports multiple children per parent", () => {
    const sessions = [
      makeSession("parent"),
      makeSession("child1", "/sessions/parent.jsonl"),
      makeSession("child2", "/sessions/parent.jsonl"),
    ];
    const tree = buildSessionTree(sessions);
    expect(tree).toHaveLength(1);
    expect(tree[0]!.children).toHaveLength(2);
    const childIds = tree[0]!.children.map((c) => c.session.id);
    expect(childIds).toEqual(expect.arrayContaining(["child1", "child2"]));
  });

  it("SessionTreeItem type alias is structurally identical to SessionTreeNode", () => {
    const sessions = [makeSession("typed")];
    const tree: SessionTreeItem[] = buildSessionTree(sessions);
    expect(tree[0]!.session.id).toBe("typed");
  });
});
