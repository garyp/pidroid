// The runtime half of "Add from git" (`src/skill-source.ts`): isomorphic-git over a Node-backed `ExecutionEnv` and a
// loopback `git http-backend` server.
import test, { after } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";
import { installFakeHost, useHost } from "./fake-host.mjs";
import { startGitServer } from "./fixtures/git-server.mjs";

installFakeHost();
useHost({});
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "skill-source-"));
await bundleNode({
  contents: [
    'export { fetchSkillInto } from "./src/skill-source.ts";',
    'export { NodeExecutionEnv } from "@earendil-works/pi-durable/env/node";',
  ].join("\n"),
  out: path.join(tmp, "s.mjs"),
});
const m = await import(pathToFileURL(path.join(tmp, "s.mjs")).href);

const write = (dir, rel, text) => {
  fs.mkdirSync(path.dirname(path.join(dir, rel)), { recursive: true });
  fs.writeFileSync(path.join(dir, rel), text);
};
const skill = name => `---\nname: ${name}\ndescription: Does ${name}.\n---\nBody of ${name}.\n`;
const server = await startGitServer({
  repos: ["many", "linked", "plain", "badname", "crowded", "badnames"],
  seed(work) {
    const name = work.split(path.sep).pop().replace("-seed", "");
    if (name === "many") {
      write(work, "skills/a/SKILL.md", skill("a"));
      write(work, "skills/a/scripts/run.sh", "echo a\n");
      write(work, "skills/b/SKILL.md", skill("b"));
    } else if (name === "crowded") {
      for (let i = 0; i < 40; i++) write(work, `s/n${String(i).padStart(2, "0")}/SKILL.md`, skill(`n${i}`));
      write(work, "s/with space/SKILL.md", skill("spaced"));
      write(work, "my skills/deep/SKILL.md", skill("deep"));
    } else if (name === "badnames") {
      write(work, "my skills/a/SKILL.md", skill("a"));
    } else if (name === "linked") {
      write(work, "SKILL.md", skill("linked"));
      fs.symlinkSync("/etc/passwd", path.join(work, "p"));
    } else if (name === "badname") {
      write(work, "SKILL.md", skill("badname"));
      write(work, `docs/${"n".repeat(150)} here`, "");
    }
  },
});
after(async () => {
  await server.close();
  fs.rmSync(tmp, { recursive: true, force: true });
});

let n = 0;
async function fetch_(repo, ref = "", folder = "", limit) {
  const staging = path.join(tmp, `j${n++}`);
  fs.mkdirSync(staging);
  const env = new m.NodeExecutionEnv({ cwd: staging });
  const request = { url: `${server.url}/${repo}.git`, ref, folder, staging, authorization: null, lease: "x" };
  const result = await m.fetchSkillInto(request, env, new AbortController().signal, undefined, limit);
  const out = path.join(staging, "skill");
  const files = fs.existsSync(out)
    ? fs.readdirSync(out, { recursive: true }).filter(f => fs.statSync(path.join(out, f)).isFile()).sort()
    : [];
  return { result, files, out };
}

const head = async repo => (await server.refs(repo)).get("refs/heads/main");

test("writes only the chosen folder of the default branch", async () => {
  const { result, files, out } = await fetch_("many", "", "skills/a");
  assert.deepEqual(result, { commit: await head("many"), kind: "branch" });
  assert.deepEqual(files, ["SKILL.md", path.join("scripts", "run.sh")]);
  assert.equal(fs.readFileSync(path.join(out, "SKILL.md"), "utf8"), skill("a"));
});

test("a folder without SKILL.md lists the folders that have one", async () => {
  const { result, files } = await fetch_("many");
  assert.deepEqual(result, { folders: ["skills/a", "skills/b"] });
  assert.deepEqual(files, []);
});

test("lists every skill folder and counts those left out for their names", async () => {
  const { result } = await fetch_("crowded");
  assert.equal(result.folders.length, 40);
  assert.equal(result.folders.at(-1), "s/n39");
  assert.equal(result.skipped, 2);
});

test("says so when every skill folder has a name PiDroid cannot use", async () => {
  assert.match((await fetch_("badnames")).result.error, /folders whose names PiDroid can't use/);
});

test("a repository with no skill, a missing ref and a symlink are refused", async () => {
  assert.match((await fetch_("plain")).result.error, /no SKILL\.md/);
  assert.match((await fetch_("many", "nope")).result.error, /no branch or tag named nope/);
  assert.match((await fetch_("linked")).result.error, /symbolic link/);
});

test("fetches a tag, an annotated tag and a commit id", async () => {
  const first = await head("many");
  // Tags made on the server's own repository.
  const work = path.join(tmp, "work");
  // Asynchronous: the server runs in this process.
  const run = promisify(execFile);
  await run("git", ["clone", "-q", `${server.url}/many.git`, work]);
  const git = (...args) => run("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", ...args], { cwd: work });
  await git("tag", "light");
  await git("tag", "-a", "noted", "-m", "noted");
  write(work, "skills/a/SKILL.md", skill("a") + "more\n");
  await git("commit", "-qam", "more");
  await git("push", "-q", "origin", "main", "light", "noted");
  for (const [ref, kind] of [["light", "tag"], ["noted", "tag"]]) {
    assert.deepEqual((await fetch_("many", ref, "skills/a")).result, { commit: first, kind });
  }
  assert.notEqual((await fetch_("many", "main", "skills/a")).result.commit, first);
  const byId = await fetch_("many", first, "skills/a");
  assert.deepEqual(byId.result, { commit: first, kind: "commit" });
});

test("stops past the response limit", async () => {
  assert.match((await fetch_("many", "", "skills/a", 64)).result.error, /too large/);
});

test("an unreachable server and a missing repository say so", async () => {
  assert.match((await fetch_("absent")).result.error, /not found, or it is private/);
});

test("a connection failure reads plainly", async () => {
  const staging = path.join(tmp, `j${n++}`);
  fs.mkdirSync(staging);
  const env = new m.NodeExecutionEnv({ cwd: staging });
  const request = { url: "http://127.0.0.1:1/x.git", ref: "", folder: "", staging, authorization: null, lease: "x" };
  const result = await m.fetchSkillInto(request, env, new AbortController().signal);
  assert.equal(result.error, "Could not reach the repository. Check your connection and try again.");
});

test("a certificate problem keeps its own text", async () => {
  const staging = path.join(tmp, `j${n++}`);
  fs.mkdirSync(staging);
  const env = new m.NodeExecutionEnv({ cwd: staging });
  const request = { url: "https://git.invalid/x.git", ref: "", folder: "", staging, authorization: null, lease: "x" };
  const real = globalThis.fetch;
  globalThis.fetch = async () => {
    throw new Error("Network: error sending request: invalid peer certificate: Expired");
  };
  try {
    const result = await m.fetchSkillInto(request, env, new AbortController().signal);
    assert.match(result.error, /invalid peer certificate/);
  } finally {
    globalThis.fetch = real;
  }
});

test("a file name PiDroid cannot take is named whole", async () => {
  assert.equal((await fetch_("badname")).result.error, `The skill has a file name PiDroid cannot take: docs/${"n".repeat(150)} here`);
});

test("a long error is cut with the rest counted, and logged whole", async () => {
  const staging = path.join(tmp, `j${n++}`);
  fs.mkdirSync(staging);
  const env = new m.NodeExecutionEnv({ cwd: staging });
  const request = { url: "https://git.invalid/x.git", ref: "", folder: "", staging, authorization: null, lease: "x" };
  const real = { fetch: globalThis.fetch, warn: console.warn };
  const logged = [];
  globalThis.fetch = async () => {
    throw new Error("e".repeat(250));
  };
  console.warn = line => logged.push(line);
  try {
    const result = await m.fetchSkillInto(request, env, new AbortController().signal);
    assert.equal(result.error, `Could not fetch the repository: ${"e".repeat(200)}\u2026 (50 more characters)`);
    assert.deepEqual(logged, [`pidroid: fetching a skill: ${"e".repeat(250)}`]);
  } finally {
    globalThis.fetch = real.fetch;
    console.warn = real.warn;
  }
});
