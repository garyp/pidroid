// A loopback git smart-HTTP server for tests: `git http-backend` (CGI) over bare repositories in a temp directory.
// Each repository is seeded with one commit on `main`, and accepts pushes (`http.receivepack`).
import http from "node:http";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawn, execFileSync } from "node:child_process";

const BACKEND = path.join(execFileSync("git", ["--exec-path"], { encoding: "utf8" }).trim(), "git-http-backend");
const GIT_ENV = {
  GIT_AUTHOR_NAME: "Fixture", GIT_AUTHOR_EMAIL: "fixture@example.com",
  GIT_COMMITTER_NAME: "Fixture", GIT_COMMITTER_EMAIL: "fixture@example.com",
};

function git(cwd, ...args) {
  return execFileSync("git", args, { cwd, env: { ...process.env, ...GIT_ENV }, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
}

/**
 * Starts the server. `repos` names the bare repositories to create, served at `<url>/<name>.git`. `seed(dir)`, if given,
 * may add more files to each repository's working tree before the seed commit.
 * `finish(dir)`, if given, may then change each bare repository. With `from`, a git directory or work
 * tree, each repository is a copy of its checked-out branch instead, with `main` at that repository's `HEAD`.
 * `answer(req, res)`, if given, gets each request first, and handles it when it gives `true`.
 * Returns `{ url, requests, refs(repo), close() }`; `requests` records `{ method, url, headers }` for every request.
 */
export async function startGitServer({ repos, seed, from, finish, answer }) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "git-server-"));
  for (const name of repos) {
    const bare = path.join(root, `${name}.git`);
    if (from === undefined) git(root, "init", "--bare", "--initial-branch=main", bare);
    else git(root, "clone", "--bare", "--single-branch", "--no-tags", from, bare);
    git(bare, "config", "http.receivepack", "true");
    if (from !== undefined) {
      git(bare, "update-ref", "refs/heads/main", git(from, "rev-parse", "HEAD").trim());
      git(bare, "symbolic-ref", "HEAD", "refs/heads/main");
      continue;
    }
    const work = path.join(root, `${name}-seed`);
    git(root, "clone", bare, work);
    git(work, "checkout", "-b", "main");
    fs.writeFileSync(path.join(work, "README.md"), `# ${name}\n`);
    seed?.(work);
    git(work, "add", "-A");
    git(work, "commit", "-m", "seed");
    git(work, "push", "origin", "main");
    fs.rmSync(work, { recursive: true, force: true });
    finish?.(bare);
  }

  const requests = [];
  const server = http.createServer((req, res) => {
    requests.push({ method: req.method, url: req.url, headers: { ...req.headers } });
    if (answer?.(req, res)) return;
    const u = new URL(req.url, "http://localhost");
    const env = {
      PATH: process.env.PATH,
      HOME: root,
      ...GIT_ENV,
      GIT_PROJECT_ROOT: root,
      GIT_HTTP_EXPORT_ALL: "1",
      REQUEST_METHOD: req.method,
      PATH_INFO: u.pathname,
      QUERY_STRING: u.search.slice(1),
      CONTENT_TYPE: req.headers["content-type"] ?? "",
      REMOTE_ADDR: "127.0.0.1",
      GIT_HTTP_MAX_REQUEST_BUFFER: "100M",
    };
    if (req.headers["content-length"]) env.CONTENT_LENGTH = req.headers["content-length"];
    if (req.headers["content-encoding"]) env.HTTP_CONTENT_ENCODING = req.headers["content-encoding"];
    if (req.headers["git-protocol"]) env.GIT_PROTOCOL = req.headers["git-protocol"];
    const cgi = spawn(BACKEND, [], { env });
    req.pipe(cgi.stdin).on("error", () => {});
    cgi.stdin.on("error", () => {});
    // A client that goes in the middle of its body would leave the backend waiting for the rest.
    req.on("close", () => {
      if (!req.complete) cgi.kill();
    });
    let buf = Buffer.alloc(0);
    let headersDone = false;
    cgi.stdout.on("data", chunk => {
      if (headersDone) { res.write(chunk); return; }
      buf = Buffer.concat([buf, chunk]);
      const end = buf.indexOf("\r\n\r\n");
      if (end < 0) return;
      headersDone = true;
      let status = 200;
      const headers = {};
      for (const line of buf.subarray(0, end).toString("latin1").split("\r\n")) {
        const i = line.indexOf(":");
        const k = line.slice(0, i).trim();
        const v = line.slice(i + 1).trim();
        if (k.toLowerCase() === "status") status = parseInt(v, 10);
        else headers[k] = v;
      }
      res.writeHead(status, headers);
      const rest = buf.subarray(end + 4);
      if (rest.length) res.write(rest);
    });
    cgi.on("close", () => {
      if (!headersDone) res.writeHead(500);
      res.end();
    });
  });
  // A push over a slow connection takes longer than the 5 minutes that Node gives a request.
  server.requestTimeout = 0;
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address();
  return {
    url: `http://127.0.0.1:${port}`,
    requests,
    /** Commits `text` as `file` on `repo`'s `main`. */
    commit(repo, file, text) {
      const work = fs.mkdtempSync(path.join(root, "work-"));
      git(root, "clone", path.join(root, `${repo}.git`), work);
      fs.writeFileSync(path.join(work, file), text);
      git(work, "commit", "-am", "change");
      git(work, "push", "origin", "HEAD:main");
      fs.rmSync(work, { recursive: true, force: true });
    },
    async refs(repo) {
      const out = git(path.join(root, `${repo}.git`), "for-each-ref", "--format=%(refname) %(objectname)");
      return new Map(out.split("\n").filter(Boolean).map(l => l.split(" ")));
    },
    async close() {
      server.closeAllConnections();
      await new Promise(resolve => server.close(resolve));
      fs.rmSync(root, { recursive: true, force: true });
    },
  };
}
