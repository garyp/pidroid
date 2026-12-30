// What a command that the user stopped has done so far, and how the call's result says it. Durable writes the result of a
// stopped call itself ("Tool git was aborted"), so the words are kept here until the hook in index.ts adds them to it.
import type { ExecutionEnv } from "@earendil-works/pi-durable/env";

/** The commands that change the files first and move the branch last. */
export const MOVES_LAST = new Set(["checkout", "pull", "fastForward", "merge", "cherryPick", "abortMerge"]);

/** The calls of an `ExecutionEnv` that change files, each with which of its arguments is the path. */
const CHANGES = new Map([["writeFile", 0], ["appendFile", 0], ["truncateFile", 0], ["remove", 0], ["renameFile", 1], ["moveFile", 1], ["openFile", 0]]);

/** Notes what is changed in one work tree and its branches. */
export class Changes {
  /** `maybe`: a change was begun, and the stop came before it said how it ended. */
  private files: "none" | "maybe" | "some" = "none";
  private branch = false;
  /** Whether the files being written are those of a merge with conflicts. */
  conflicts = false;

  /** `env`, whose changes to files in `dir` and to the branches in `gitdir` are noted. */
  watch(env: ExecutionEnv, dir: string, gitdir: string): ExecutionEnv {
    const inTree = (path: string): boolean => path.startsWith(`${dir}/`) && !path.startsWith(`${gitdir}/`) && !path.startsWith(`${dir}/.git/`);
    return new Proxy(env, {
      get: (_, name) => {
        const member = Reflect.get(env, name, env) as unknown;
        if (typeof member !== "function") return member;
        const at = CHANGES.get(String(name));
        if (at === undefined) return member.bind(env);
        return async (...args: unknown[]) => {
          const path = String(args[at]);
          const opens = name === "openFile";
          const tree = inTree(path) && !(opens && args[1] === "r");
          if (path === `${gitdir}/HEAD` || path.startsWith(`${gitdir}/refs/heads/`)) this.branch = true;
          if (tree && this.files === "none") this.files = "maybe";
          const result = await member.apply(env, args);
          // What a handle writes may not be there before it closes.
          if (tree && !opens && result.ok) this.files = "some";
          return result;
        };
      },
    });
  }

  /** What the result of the command says when it was stopped. */
  get said(): string {
    const { files } = this;
    if (this.branch) {
      return `Stopped. The branch may have moved already${files === "none" ? "" : ", and files were changed"}. Check log and status before running it again.`;
    }
    if (files === "none") return "Stopped. The branch has not moved, and no files were changed.";
    const undo = this.conflicts ? " To undo it instead, run it again and then abortMerge." : "";
    return `Stopped. The branch has not moved, but some files ${files === "some" ? "were already changed" : "may already have been changed"}. Run it again to finish, or check status.${undo}`;
  }
}
