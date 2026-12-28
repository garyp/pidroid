// The `github` built-in: one tool for what is done through GitHub's own API, not through git: finding, opening and
// updating a pull request. It takes the repository and branches as arguments, reads no folder and pushes nothing. Each call is one
// request, declared up front, so it shows at most one card.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { type Context } from "@earendil-works/chord/context";
import type { JsonValue } from "@earendil-works/chord/json";
import { arr, bool, int, lit, obj, opt, str, union, type Static } from "@earendil-works/pi-schema";
import { netRequest, type Declarations } from "pidroid:permissions";
import { API, Refused, send } from "./api.ts";
import { definePiDroidExtension } from "pidroid:extension";

const OPEN = "openPullRequest";
const UPDATE = "updatePullRequest";
const FIND = "findPullRequest";
/** The arguments each operation takes besides `op` and `repository`. */
const TAKES: Record<string, readonly string[]> = {
  [OPEN]: ["head", "base", "title", "body"],
  [UPDATE]: ["number", "title", "body"],
  [FIND]: ["head", "base"],
};

/** A call that can be made: its one request, and the account of it a card shows. */
interface Plan {
  method: "GET" | "POST" | "PATCH";
  url: string;
  body?: Record<string, string>;
  says: string;
}

/**
 * `owner/name`, in the characters GitHub allows. A part of only dots is refused: an address holding one is rewritten
 * before it is sent, so the card could name another repository than the request reaches.
 */
function isRepository(v: unknown): v is string {
  if (typeof v !== "string") return false;
  const parts = v.split("/");
  return parts.length === 2 && parts.every(p => /^[A-Za-z0-9_.-]+$/.test(p) && !/^\.+$/.test(p));
}

const isText = (v: unknown): v is string => typeof v === "string" && v.trim() !== "";

/** Whether `v` can name a branch on a card: no spaces or control characters, and short enough that the card shows it. */
const isBranch = (v: unknown): v is string => typeof v === "string" && /^[^\s\x00-\x1f\x7f]{1,200}$/.test(v);

/** What `args` ask for, or why they are refused. */
function plan(args: Record<string, unknown>): Plan | string {
  const { op, head, base, number, title, body } = args;
  // As a remote's address ends it: the API's path does not take the suffix.
  const repository = typeof args.repository === "string" ? args.repository.replace(/\.git$/, "") : args.repository;
  const takes = typeof op === "string" && Object.hasOwn(TAKES, op) ? TAKES[op] : undefined;
  if (takes === undefined) return `op is ${OPEN}, ${UPDATE} or ${FIND}.`;
  const extra = Object.keys(args).find(k => k !== "op" && k !== "repository" && args[k] !== undefined && !takes.includes(k));
  if (extra !== undefined) return `${op} does not take ${extra}.`;
  if (!isRepository(repository)) return "repository is owner/name, as in https://github.com/<owner>/<name>.";
  if (title !== undefined && !isText(title)) return "A title must be text.";
  if (body !== undefined && typeof body !== "string") return "A body must be text.";
  const text = { ...(title === undefined ? {} : { title: title.trim() }), ...(body === undefined ? {} : { body }) };
  const pulls = `${API}/repos/${repository}/pulls`;
  if (op === OPEN) {
    if (!isBranch(head)) return `${OPEN} needs head, the branch with the changes, already pushed.`;
    if (!isBranch(base)) return `${OPEN} needs base, the branch to merge into (usually the default branch).`;
    if (title === undefined) return `${OPEN} needs a title.`;
    return {
      method: "POST",
      url: pulls,
      body: { ...text, head, base },
      says: `Open a pull request on ${repository} from ${head} into ${base}`,
    };
  }
  if (op === FIND) {
    if (!isBranch(head)) return `${FIND} needs head, the pull request's branch.`;
    if (base !== undefined && !isBranch(base)) return "base is a branch name.";
    // GitHub filters by head only as owner:branch.
    const from = head.includes(":") ? head : `${repository.slice(0, repository.indexOf("/"))}:${head}`;
    const query = new URLSearchParams({ head: from, ...(base === undefined ? {} : { base }), state: "open" });
    const into = base === undefined ? "" : ` into ${base}`;
    return { method: "GET", url: `${pulls}?${query}`, says: `Look up the open pull request on ${repository} from ${head}${into}` };
  }
  if (!Number.isSafeInteger(number) || (number as number) <= 0) return `${UPDATE} needs number, the pull request's number.`;
  if (title === undefined && body === undefined) return `${UPDATE} needs a title or a body.`;
  return { method: "PATCH", url: `${pulls}/${number}`, body: text, says: `Update pull request #${number} of ${repository}` };
}

export const permissions: Declarations = {
  github: {
    untrustedContent: true,
    requests: args => {
      const made = plan(args);
      return typeof made === "string" ? [] : [netRequest(made.method, made.url)];
    },
    says: args => {
      const made = plan(args);
      return typeof made === "string" ? undefined : made.says;
    },
  },
};

function failure(text: string) {
  return { output: [{ type: "text" as const, text }], isError: true };
}

const pullRequest = () => obj({ url: str(), number: int(), title: str() });

/** What a script gets, by `mode`: the pull request opened or updated, or those found. */
const output = union([
  obj({ mode: lit("pullRequest"), pullRequest: pullRequest() }),
  obj({
    mode: lit("openPullRequests"),
    openPullRequests: arr(pullRequest()),
    truncated: bool({ description: "GitHub has more than these; this tool cannot page them." }),
  }),
]);

const tool = defineTool({
  name: "github",
  subject: ({ op, repository }) => ({ op, repository }),
  description:
    "Work with pull requests on github.com through GitHub's API, signed in with the user's GitHub token (Settings → " +
    `Secrets). \`op: "${OPEN}"\` opens one: \`repository\` (owner/name), \`head\` (the branch with the changes, pushed ` +
    "first with the `git` tool), `base` (the branch to merge into), `title` and an optional `body`. " +
    `\`op: "${UPDATE}"\` changes the title or body of one: \`repository\`, \`number\` and \`title\` and/or \`body\`. ` +
    `\`op: "${FIND}"\` gets the number of the open one for a branch: \`repository\`, \`head\` and an optional \`base\`.`,
  parameters: obj({
    op: str({ description: `${OPEN}, ${UPDATE} or ${FIND}.` }),
    repository: str({ description: "owner/name" }),
    head: opt(str({ description: "The branch with the changes (owner:branch from a fork)." })),
    base: opt(str({ description: "The branch to merge into." })),
    number: opt(int({ description: "The pull request's number." })),
    title: opt(str()),
    body: opt(str()),
  }),
  structuredOutputSchema: output,
  deferred: true,
  replay: "unsafe",
  execute: async (input, _api, context: Context) => {
    const made = plan(input as Record<string, unknown>);
    if (typeof made === "string") return failure(made);
    try {
      const { json, nextPage } = await send(context, made.method, made.url, made.body);
      const named = (pr: any) => ({ url: String(pr.html_url), number: pr.number as number, title: String(pr.title) });
      const structuredOutput: Static<typeof output> =
        made.method === "GET"
          ? { mode: "openPullRequests", openPullRequests: (Array.isArray(json) ? json : []).map(named), truncated: nextPage }
          : { mode: "pullRequest", pullRequest: named(json) };
      // The text holds the pull requests alone.
      const shown: { [key: string]: JsonValue } =
        structuredOutput.mode === "pullRequest"
          ? { pullRequest: structuredOutput.pullRequest }
          : { openPullRequests: structuredOutput.openPullRequests };
      return { output: [{ type: "text" as const, text: JSON.stringify(shown) }], structuredOutput, details: shown };
    } catch (e) {
      if (!(e instanceof Refused) || context.abortSignal?.aborted) throw e;
      // GitHub refuses a second pull request for a branch with a validation error that does not name the first.
      const hint =
        e.status === 422 && made.method === "POST"
          ? ` Check that head is pushed. If the branch already has an open pull request, get its number with op: "${FIND}" and change it with op: "${UPDATE}".`
          : "";
      return failure(`${e.message}${hint}`);
    }
  },
});

export const GitHub = defineExtension({ name: "github", tools: [tool] });

export default definePiDroidExtension({ ...GitHub, permissions });
