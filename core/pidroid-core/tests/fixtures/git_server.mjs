// A loopback git smart-HTTP server for the Rust `git_tool` and `tickets_tool` tests: the Node fixture of the runtime
// tests, with a repository `demo` of 300 files in 15 folders and two tickets in `.tickets/`. Prints `{"url": ...}` on
// stdout when it is listening and exits when stdin closes. A line `requests` on stdin is answered with one JSON line:
// the headers of every request so far. With the argument `large`, `demo` also holds 1500 files of text that does not
// compress well, so its pack takes seconds of CPU to index.
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { startGitServer } from "../../../../runtime-js/test/fixtures/git-server.mjs";

const server = await startGitServer({
  repos: ["demo"],
  seed(work) {
    for (let i = 0; i < 300; i++) {
      const dir = path.join(work, "src", `module-${i % 15}`);
      fs.mkdirSync(dir, { recursive: true });
      const lines = Array.from({ length: 80 }, (_, n) => `export const v${i}_${n} = ${i * n}; // file ${i}, line ${n}`);
      fs.writeFileSync(path.join(dir, `file-${i}.ts`), lines.join("\n") + "\n");
    }
    if (process.argv.includes("large")) {
      const dir = path.join(work, "large");
      fs.mkdirSync(dir);
      for (let i = 0; i < 1500; i++) fs.writeFileSync(path.join(dir, `${i}.txt`), crypto.randomBytes(6000).toString("base64"));
    }
    // A skill in a folder of the repository, for the `skills_git` test.
    const skill = path.join(work, "skills", "trip-notes");
    fs.mkdirSync(skill, { recursive: true });
    fs.writeFileSync(path.join(skill, "SKILL.md"), "---\nname: trip-notes\ndescription: Notes for trips.\n---\nBody.\n");
    // Tickets in tk's layout, for the `tickets_tool` test.
    const tickets = path.join(work, ".tickets");
    fs.mkdirSync(tickets, { recursive: true });
    const ticket = (id, title, deps) =>
      `---\nid: ${id}\nstatus: open\ndeps: [${deps}]\nlinks: []\ncreated: 2026-01-02T03:04:05Z\ntype: task\npriority: 2\n---\n# ${title}\n`;
    fs.writeFileSync(path.join(tickets, "demo-aaaa.md"), ticket("demo-aaaa", "Seeded base ticket", ""));
    fs.writeFileSync(path.join(tickets, "demo-bbbb.md"), ticket("demo-bbbb", "Seeded dependent ticket", "demo-aaaa"));
  },
});
console.log(JSON.stringify({ url: server.url }));
let pending = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", chunk => {
  pending += chunk;
  for (let i = pending.indexOf("\n"); i >= 0; i = pending.indexOf("\n")) {
    const line = pending.slice(0, i);
    pending = pending.slice(i + 1);
    // `commit <text>`: a new commit on `main` that changes the skill's body to `<text>`.
    if (line.startsWith("commit ")) {
      server.commit("demo", "skills/trip-notes/SKILL.md", `---\nname: trip-notes\ndescription: Notes for trips.\n---\n${line.slice(7)}\n`);
      console.log("{}");
    }
    if (line === "requests") console.log(JSON.stringify(server.requests.map(r => r.headers)));
  }
});
process.stdin.on("end", async () => {
  await server.close();
  process.exit(0);
});
