// A stand-in for github.com and api.github.com, for device checks that need no account: git smart HTTP (the runtime
// tests' fixture over `git http-backend`) and the few pull request calls the `git` and `github` tools make. A debug build sends
// its GitHub traffic here after `pidroid-debug://github-mock?port=N` (see `tunnel.mjs`).
//
//   node scripts/emulator/mock-github.mjs [port] [token] [owner/repo] [checkout]
//
// Serves `https://github.com/<owner>/<repo>` (default `mock/pidroid-check`), on 127.0.0.1 only: a repository with a
// README, or, with `checkout`, a copy of that git work tree with `main` at its `HEAD`. Port 0 picks a free one. Every request but a fetch of the git refs and
// objects must carry `token` (default `dummy-token`), so a check also proves the app put the saved token on the wire.
// Logs one line per request, one for each cut off, and the refs after every push. `GET /_state` (no token) answers the refs and pull
// requests.
import http from "node:http";
import { startGitServer } from "../../runtime-js/test/fixtures/git-server.mjs";

const port = Number(process.argv[2] ?? 8765);
const token = process.argv[3] ?? "dummy-token";
const [OWNER, REPO] = (process.argv[4] ?? "mock/pidroid-check").split("/");
const from = process.argv[5];

const git = await startGitServer({ repos: [REPO], from });
const pulls = [];

const signedIn = authorization =>
  authorization === `Bearer ${token}` ||
  authorization === `Basic ${Buffer.from(`x-access-token:${token}`).toString("base64")}`;

const state = async () => ({ refs: Object.fromEntries(await git.refs(REPO)), pulls });

function answer(res, status, json) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(json));
}

function body(req) {
  return new Promise((resolve, reject) => {
    let text = "";
    req.setEncoding("utf8");
    req.on("data", chunk => (text += chunk));
    req.on("end", () => resolve(text === "" ? {} : JSON.parse(text)));
    req.on("error", reject);
  });
}

async function api(req, res, url) {
  const [, number] = url.pathname.match(new RegExp(`^/repos/${OWNER}/${REPO}/pulls(?:/(\\d+))?$`)) ?? [null, null];
  if (!url.pathname.startsWith(`/repos/${OWNER}/${REPO}/pulls`)) return answer(res, 404, { message: "Not Found" });
  if (req.method === "GET") {
    const head = url.searchParams.get("head");
    const base = url.searchParams.get("base");
    return answer(res, 200, pulls.filter(p => `${OWNER}:${p.head}` === head && (base === null || p.base === base)));
  }
  const fields = await body(req);
  if (req.method === "POST" && number === undefined) {
    if (pulls.some(p => p.head === fields.head && p.base === fields.base)) {
      return answer(res, 422, { message: "A pull request already exists" });
    }
    const n = pulls.length + 1;
    pulls.push({ number: n, ...fields, html_url: `https://github.com/${OWNER}/${REPO}/pull/${n}` });
    return answer(res, 201, pulls[n - 1]);
  }
  const pull = pulls[Number(number) - 1];
  if (req.method !== "PATCH" || pull === undefined) return answer(res, 404, { message: "Not Found" });
  if (fields.title !== undefined) pull.title = fields.title;
  if (fields.body !== undefined) pull.body = fields.body;
  return answer(res, 200, pull);
}

/** Passes a git request on to the fixture, under `/<repo>.git`. */
function smartHttp(req, res, url) {
  const path = url.pathname.replace(new RegExp(`^/${OWNER}/${REPO}(\\.git)?/`), `/${REPO}.git/`);
  const push = url.pathname.endsWith("/git-receive-pack");
  const up = http.request(`${git.url}${path}${url.search}`, { method: req.method, headers: req.headers }, from => {
    res.writeHead(from.statusCode, from.headers);
    from.pipe(res);
    if (push) from.on("end", async () => console.log("REFS", JSON.stringify((await state()).refs)));
  });
  up.on("error", () => res.destroy());
  req.pipe(up);
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url, "http://localhost");
  const ok = signedIn(req.headers.authorization);
  console.log(req.method, req.url, ok ? "token" : req.headers.authorization ? "WRONG-TOKEN" : "no-token");
  // A request or answer cut off on the way, as by the tunnel.
  res.on("close", () => {
    if (!res.writableFinished) console.log("ABORTED", req.method, req.url, req.complete ? "answer" : "request");
  });
  if (url.pathname === "/_state") return void state().then(s => answer(res, 200, s));
  const fetching =
    url.pathname.endsWith("/git-upload-pack") ||
    (url.pathname.endsWith("/info/refs") && url.search === "?service=git-upload-pack");
  if (!ok && !fetching) {
    res.writeHead(401, { "www-authenticate": 'Basic realm="mock"' });
    return void res.end();
  }
  if (url.pathname.startsWith("/repos/")) return void api(req, res, url).catch(e => answer(res, 400, { message: String(e) }));
  smartHttp(req, res, url);
});
// An idle connection is left for the app to close: it keeps one for 90 s and does not resend a push on a connection
// that closes under it, and through the tunnel a close arrives late enough to cross the next request.
server.keepAliveTimeout = 120_000;
// Removes the fixture's temporary repositories.
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, () => git.close().then(() => process.exit()));
server.listen(port, "127.0.0.1", () =>
  console.log(`mock GitHub on http://127.0.0.1:${server.address().port}/${OWNER}/${REPO}`));
