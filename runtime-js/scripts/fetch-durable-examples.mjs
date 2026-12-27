// Refreshes vendor/pi-durable-examples/ from the earendil-works/pi repository at the pinned 1.12.0 release commit:
// the whole packages/durable/test/examples/ directory and the repository LICENSE, byte for byte (they are not in the
// npm tarball). The build copies the directory into dist/resources/examples/durable/ unchanged (scripts/resources.mjs).
//
//   node scripts/fetch-durable-examples.mjs           # fetch, check, replace vendor/pi-durable-examples/
//   node scripts/fetch-durable-examples.mjs --check   # only check the vendored copy against FILES
//
// The fetch is a shallow, blob-filtered git clone of COMMIT (so the directory listing is upstream's, not ours), run in a
// temporary directory. It fails unless the listing is exactly FILES and every file's SHA-256 matches. COMMIT moves
// together with the @earendil-works/* pins in package.json: on an upgrade, set COMMIT to the new release tag's commit
// (`git ls-remote --tags https://github.com/earendil-works/pi.git`), run with --print to get the new FILES list from
// that commit, read the diff, and paste it here.
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

/** The commit of tag v1.12.0 (pi-durable 1.12.0, the version package.json pins). */
export const COMMIT = "145f6b3a1f9239e82e587ad60a17290227ae1b55";
export const REPO = "https://github.com/earendil-works/pi.git";
const EXAMPLES = "packages/durable/test/examples";

/** Every file of the vendored directory and its SHA-256: upstream's examples at COMMIT, and the repository LICENSE. */
export const FILES = [
  ["00-conversation.ts", "7002314bd29e0b2cb0a14f73ce43c821042a264036c44c58803381b361ce301d"],
  ["01-documents.ts", "6e0d2b6f918df5357a8623363b0d20a34e6afeb29d4e66db13b3ef8b998df972"],
  ["02-forks.ts", "8ff8160cf6ee182d67d26df0b4295e50b0e14619562abc168015a228b338f987"],
  ["03-owned-conversations.ts", "fbffea80c41d4270233a5b64b8bcbb2b3febe682c916177deefda8385e8a12cd"],
  ["04-watches.ts", "ac141752ff2ae2ad2e13cd13e0ffdea4e827b6b5d463fd0848079515f2eb4b52"],
  ["05-harness.ts", "9b668ee6812fa91f89b875521d99be4a8f1601d5f5ca7c5c55da21a28b50ece8"],
  ["06-configuration.ts", "5fe4a484fe801a04d1f749f921d56e0bf8379695e3a6e45d14f9e53db097a67f"],
  ["07-harness-conversations.ts", "f564936eb7e7ff45b8792167fcaa23e24a8c45f4428c2c7bcf9c97759c6831b6"],
  ["08-context.ts", "50534d8102e9108a598f16c48e24f606e0e0cab5f8305b8bd2ce59b7b94b21bd"],
  ["09-registry-reload.ts", "a90a2839c12b38c0e7d7ee0da1bab964e131f5e6c3105ccbaea088ca98ad4732"],
  ["10-extension-state.ts", "bf95f4ca8c469648b9466f28a373da08af6350849f80445c9d7d074a26b4e4fb"],
  ["11-tasks.ts", "337f44c9f979510091193076a07cee6453d93ff0387ba87b0d1fdeda93c41668"],
  ["12-recovery.ts", "1f65378bd0f1c4c9921be20d5b6dce4c1a9ef38d7581688aad9ccda168a68d4a"],
  ["13-chat.ts", "79b2c849059c6d9c718115fc39e876d819f3f396dccc5e1a99e73b2ae945b00e"],
  ["14-system-prompt.ts", "a1fc5ada2565d16eb3cb46a89123708a0ebff06f2385fbdc756b0108f762ee6e"],
  ["15-real-model.ts", "2b0f47681147478328c95f332d71122785c9b86b45de52be94cc68ea5130ea06"],
  ["16-coding-tools.ts", "52d4156ca6e8b27b89ccda2dbbd6d6be3fd3baac4b741c86d97498765beb90cc"],
  ["17-print.ts", "9f342cf3ccbf718661a90eed70537f985a26e21e89073aea93285834b0a560db"],
  ["18-json.ts", "4e60aa74bdd18caaef28c80d7042c16c2b09209bb865d5ff7699bce14d6df730"],
  ["19-inbox.ts", "52844936e583617b19df805f8ad451b08bdf87525a89ee7007d2a9561336e1d3"],
  ["20-late-join.ts", "61791116e107033aa319731ef2071318b86f29f95cd46aa847dfdfdd7bac2e74"],
  ["21-subagent-foreground.ts", "2323e000667e37ef46b38a4d1c3d902b3bf006565409e36528461c44220264e7"],
  ["22-subagent-background.ts", "4f6835bc86ecebbfb76e964e91b4ad1d04f0730de960ededcef561d4728b8e1d"],
  ["23-child-tasks.ts", "233420aabb6d135fce16e773a9d93f4d518aaaf04b49d7741b3254371e7903b3"],
  ["24-compaction.ts", "f40b7e09024f33a5ae0a0c025f7ab77d9283c2143d5a41d480b5eab68637551e"],
  ["25-coding-agent.ts", "9f20b900b71600079e3cf4a03b486d81750cd27369d93b07bb3af7f9b818454d"],
  ["26-plan-mode.ts", "2ca8900b86c123b26e3b03cc9f926130b2b659e05377fe03bbbdbd55c80b7c2b"],
  ["27-reviewer.ts", "e0bff7645022725a97f663bbbd1c80f5c1f84a66fcff8386ce678c871c1e8bb7"],
  ["28-sandbox-per-conversation.ts", "8b3999020f3df38dd9eee02b0ec58d87bf7014deab41a0f40dd1b8842d61627a"],
  ["29-tool-override.ts", "ef5848370530801dccfd4ed55a8db4d5172246ec5699297d2e2707744ea9c0c5"],
  ["30-reload-and-restart.ts", "be4a1b9109d43bef34682b6b5ab9b73702581101dbe2b6f5e15ce127229e2e5a"],
  ["31-transcript.ts", "708afcaee122293163b1a9041d02fd3e208eec47f578c30bf1823c9cb94a0278"],
  ["32-tests-after-edits.ts", "7b2603e3deaa47b95624e828571a23bb6771473e7de3d1506682feabc920046c"],
  ["33-turn-limit-and-continue.ts", "c2fbe5eb6ffdb746337a5d18fa177cd0cf3bc9fc32157ed11a12dc3904e3108e"],
  ["34-submit-in-commit.ts", "f885216566681df74386e362cb86a7e00864b8180afb56f85117e0b92bf56913"],
  ["35-durable-on-the-store.ts", "0454a3c6f2c040947f1d27fe65e41bd1fba2cf8fa3584488491eecc45ab63072"],
  ["36-durable-views.ts", "9461186f1c2b5bbedfdeb79b52aa2a67f2e380b06cdec29e159f44a9b83fb3c3"],
  ["37-harness-registry.ts", "0c1f492cc5a385e33da958db3f8b6b902f40330d67957027dddbe0e583bc15e1"],
  ["38-signals.ts", "0ab526a92aeec37fcc56e46d4f73b782ea2bf9e566d24f25eced248b5a400289"],
  ["39-ask-a-person.ts", "94a8306fffc561bdfaf51b19cc7827897c1c5dbedf7b5e1b3f30b64d6a372804"],
  ["40-tool-waits-for-webhook.ts", "7334853a1b010278b70958b45bf5ed93f95fc0838e7ba8f541ce4f8f7a2e5239"],
  ["41-tool-polls.ts", "591e830603706e2dc9c0e17a40c512cfb85221b604d6c2e9afe6d5e41a166319"],
  ["42-parallel-children.ts", "56759b4bfa129da695c0f1e0c2a63a4676211d4f16328390c537d11076620d82"],
  ["43-subagent-waits.ts", "72ff1d6ef6acb814ce3bb4421287933afe4f4b02d46d19b6cec8fd4bc24498f1"],
  ["44-approval-gate.ts", "546940783de84f849fb62e2bacede6922f543908d3c88b67ab096137b13361dc"],
  ["45-review-on-yield.ts", "97d3ff7cf9f85c7df66014f674646ef8f0773f655c42e453a1409a71c9d5ab0c"],
  ["46-after-tools-terminate.ts", "9f95224a5785cbee4c4dce0fe5b766a46b8e7d97c7cb42603088bd3ac7f7926a"],
  ["47-fit-images.ts", "bd1101c6e215ff7c2ebb9727c710984aed8b6ce178fd7af4727c9bc7fc0412fb"],
  ["48-run-ends.ts", "f056044dfe93767fc06229a6241a6bfb17f2a8a03385932090849f3a872a0afd"],
  ["LICENSE", "4780a6e9d4b2213784027092b8f305d49059728495fab1ddb93f3c6fb8b283c7"],
];

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
export const VENDOR = path.join(root, "vendor", "pi-durable-examples");

const sha256 = bytes => crypto.createHash("sha256").update(bytes).digest("hex");

/** The problems of directory `dir` against FILES (an empty list when it matches exactly). */
export function check(dir) {
  const problems = [];
  const want = new Map(FILES);
  const have = fs.readdirSync(dir, { withFileTypes: true });
  for (const e of have) {
    if (!e.isFile()) problems.push(`${e.name}: not a regular file`);
    else if (!want.has(e.name)) problems.push(`${e.name}: not in FILES`);
    else if (sha256(fs.readFileSync(path.join(dir, e.name))) !== want.get(e.name)) problems.push(`${e.name}: SHA-256 differs`);
  }
  const names = new Set(have.map(e => e.name));
  for (const [name] of FILES) if (!names.has(name)) problems.push(`${name}: missing`);
  return problems;
}

/** Clones COMMIT (examples and LICENSE only) into a temporary directory; returns it with the files gathered in `out`. */
function fetchUpstream() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pi-durable-examples-"));
  const repo = path.join(tmp, "repo");
  const git = (...args) => execFileSync("git", args, { cwd: repo, stdio: ["ignore", "pipe", "inherit"] });
  fs.mkdirSync(repo);
  git("init", "-q");
  git("remote", "add", "origin", REPO);
  git("fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", COMMIT);
  git("sparse-checkout", "set", "--no-cone", `/${EXAMPLES}/`, "/LICENSE");
  git("checkout", "-q", COMMIT);
  const out = path.join(tmp, "out");
  fs.mkdirSync(out);
  const src = path.join(repo, EXAMPLES);
  for (const e of fs.readdirSync(src, { withFileTypes: true })) {
    if (!e.isFile()) throw new Error(`${EXAMPLES}/${e.name}: not a regular file; FILES lists files only`);
    fs.copyFileSync(path.join(src, e.name), path.join(out, e.name));
  }
  fs.copyFileSync(path.join(repo, "LICENSE"), path.join(out, "LICENSE"));
  return { tmp, out };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const mode = process.argv[2];
  if (mode === "--check") {
    const problems = check(VENDOR);
    if (problems.length > 0) {
      console.error(`vendor/pi-durable-examples differs from FILES:\n${problems.join("\n")}`);
      process.exit(1);
    }
    console.log(`vendor/pi-durable-examples: ${FILES.length} files match`);
  } else {
    const { tmp, out } = fetchUpstream();
    try {
      if (mode === "--print") {
        for (const name of fs.readdirSync(out).sort()) {
          console.log(`  [${JSON.stringify(name)}, ${JSON.stringify(sha256(fs.readFileSync(path.join(out, name))))}],`);
        }
      } else {
        const problems = check(out);
        if (problems.length > 0) throw new Error(`upstream at ${COMMIT} differs from FILES:\n${problems.join("\n")}`);
        fs.rmSync(VENDOR, { recursive: true, force: true });
        fs.cpSync(out, VENDOR, { recursive: true });
        console.log(`vendor/pi-durable-examples: ${FILES.length} files from ${COMMIT}`);
      }
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  }
}
