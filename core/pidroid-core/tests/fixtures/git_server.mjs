// A loopback git smart-HTTP server for the Rust `git_tool` test: the Node fixture of the runtime tests, with a
// repository `demo` of 300 files in 15 folders. Prints `{"url": ...}` on stdout when it is listening and exits when
// stdin closes. A line `requests` on stdin is answered with one JSON line: the headers of every request so far.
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
    if (line === "requests") console.log(JSON.stringify(server.requests.map(r => r.headers)));
  }
});
process.stdin.on("end", async () => {
  await server.close();
  process.exit(0);
});
