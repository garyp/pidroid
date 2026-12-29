// What a hostile git server answers: small packs that unpack to far more than they are, and an answer without an end.
// `answer(kind)` is for `startGitServer`, and serves the repository `attack`.
import { once } from "node:events";
import { oidOf, PackWriter, varint } from "../packs.mjs";

const packet = b => Buffer.concat([Buffer.from((b.length + 4).toString(16).padStart(4, "0")), b]);
const line = text => packet(Buffer.from(text));
const flush = Buffer.from("0000");
const entry = (mode, name, oid) => Buffer.concat([Buffer.from(`${mode} `), Buffer.from(name), Buffer.from([0]), oid]);

const TYPES = { commit: 1, tree: 2, blob: 3 };

/** A pack of one commit of the tree that `build` gives. */
function packOf(build) {
  const w = new PackWriter();
  const put = (type, bytes) => {
    w.whole(TYPES[type], bytes);
    return oidOf(type, bytes);
  };
  const tree = build(put, w);
  const commit = put("commit", Buffer.from(`tree ${tree.toString("hex")}\nauthor F <f@e> 1 +0000\ncommitter F <f@e> 1 +0000\n\nm\n`));
  return { commit, pack: w.finish() };
}

/** The folder `tree` below `depth` folders, each with a name of `length` bytes. */
function nested(put, tree, depth, length = 250) {
  for (let i = 0; i < depth; i++) tree = put("tree", entry("40000", String(i).padStart(length, "d"), tree));
  return tree;
}

const PACKS = {
  /** 4,000 folders of one file each, with paths of 475 KB. */
  "deep": put => {
    const leaf = put("tree", entry("100644", "f", put("blob", Buffer.from("x\n"))));
    const folders = Array.from({ length: 4000 }, (_, i) => entry("40000", `s${String(i).padStart(5, "0")}`, leaf));
    return nested(put, put("tree", Buffer.concat(folders)), 1900);
  },
  /** 10,000 files that cannot be stored, with paths of 120 KB. */
  "long-index": put => {
    const blob = put("blob", Buffer.from("x\n"));
    const files = Array.from({ length: 10_000 }, (_, i) => entry("100644", Buffer.concat([Buffer.from([0xff]), Buffer.from(String(i).padStart(5, "0"))]), blob));
    return nested(put, put("tree", Buffer.concat(files)), 480);
  },
  /** 9,000 files with paths of 3,800 bytes, which storage takes. */
  "long-paths": put => {
    const blob = put("blob", Buffer.from("x\n"));
    const files = put("tree", Buffer.concat(Array.from({ length: 1000 }, (_, i) => entry("100644", String(i).padStart(5, "0"), blob))));
    return nested(put, put("tree", Buffer.concat(Array.from({ length: 9 }, (_, i) => entry("40000", String(i), files)))), 15);
  },
  /** A delta of 1 KB that makes 3 GB, and one on that. */
  "large-delta": (put, w) => {
    const n = 0xffffff;
    const base = Buffer.alloc(n + 1);
    const copies = 180;
    const large = w.ofs(w.whole(3, base), Buffer.concat([varint(base.length), varint(n * copies), ...Array(copies).fill(Buffer.from([0xf0, 255, 255, 255]))]));
    w.ofs(large, Buffer.concat([varint(n * copies), varint(10), Buffer.from([0x90, 10])]));
    return put("tree", Buffer.alloc(0));
  },
};

/** Answers a clone of `attack.git`. The kinds are those of `PACKS`, and `endless-lines`, which sends 400 MB before a pack. */
export function answer(kind) {
  const { commit, pack } = kind === "endless-lines" ? { commit: Buffer.alloc(20, 1), pack: undefined } : packOf(PACKS[kind]);
  return (req, res) => {
    if (!req.url.startsWith("/attack.git/")) return false;
    if (req.method === "GET") {
      const id = commit.toString("hex");
      res.end(Buffer.concat([line("# service=git-upload-pack\n"), flush, line(`${id} HEAD\0shallow side-band-64k ofs-delta symref=HEAD:refs/heads/main\n`), line(`${id} refs/heads/main\n`), flush]));
      return true;
    }
    req.resume().on("end", async () => {
      if (pack === undefined) {
        const closed = once(res, "close");
        const lines = Buffer.concat(Array(150_000).fill(line("NAK\n")));
        for (let i = 0; i < 340 && !res.destroyed; i++) {
          if (!res.write(lines)) await Promise.race([once(res, "drain"), closed]);
        }
        res.end();
        return;
      }
      const parts = [line("NAK\n")];
      for (let i = 0; i < pack.length; i += 65515) parts.push(packet(Buffer.concat([Buffer.from([1]), pack.subarray(i, i + 65515)])));
      res.end(Buffer.concat([...parts, flush]));
    });
    return true;
  };
}
