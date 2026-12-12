// Counts Intl usage in the agent bundle (dist/agent/: the entry and every chunk its manifest lists) and writes
// dist/intl-usage.json. { members: { name: count }, sites: [{ member, package, file, line, snippet }] }
import fs from "node:fs";

const manifest = JSON.parse(fs.readFileSync("dist/agent/manifest.json", "utf8"));
const files = [manifest.entry, ...manifest.chunks].map(file => ({ file, lines: fs.readFileSync(`dist/agent/${file}`, "utf8").split("\n") }));

const PATTERNS = {
  "Intl.Collator": /\bIntl\.Collator\b/g,
  "Intl.DateTimeFormat": /\bIntl\.DateTimeFormat\b/g,
  "Intl.DisplayNames": /\bIntl\.DisplayNames\b/g,
  "Intl.ListFormat": /\bIntl\.ListFormat\b/g,
  "Intl.Locale": /\bIntl\.Locale\b/g,
  "Intl.NumberFormat": /\bIntl\.NumberFormat\b/g,
  "Intl.PluralRules": /\bIntl\.PluralRules\b/g,
  "Intl.RelativeTimeFormat": /\bIntl\.RelativeTimeFormat\b/g,
  "Intl.Segmenter": /\bIntl\.Segmenter\b/g,
  "Intl.getCanonicalLocales": /\bIntl\.getCanonicalLocales\b/g,
  "Intl.supportedValuesOf": /\bIntl\.supportedValuesOf\b/g,
  "Intl[": /\bIntl\[/g,
  "new Intl.": /\bnew Intl\./g,
  ".toLocaleString(": /\.toLocaleString\(/g,
  ".toLocaleDateString(": /\.toLocaleDateString\(/g,
  ".toLocaleTimeString(": /\.toLocaleTimeString\(/g,
  ".localeCompare(": /\.localeCompare\(/g,
  ".toLocaleUpperCase(": /\.toLocaleUpperCase\(/g,
  ".toLocaleLowerCase(": /\.toLocaleLowerCase\(/g,
};

// The bundler prefixes each module with `// node_modules/<pkg>/...` or `// src/...`.
for (const f of files) {
  f.pkgAt = [];
  let cur = "(bundle entry/app code)";
  for (let i = 0; i < f.lines.length; i++) {
    const m = /^\/\/ (?:\.\.\/)*(node_modules\/(?:@[^/]+\/)?[^/]+|src\/[^\s]*)/.exec(f.lines[i]);
    if (m) cur = m[1].replace(/^node_modules\//, "");
    f.pkgAt[i] = cur;
  }
}

const members = {};
const sites = [];
for (const [name, re] of Object.entries(PATTERNS)) {
  let count = 0;
  for (const { file, lines, pkgAt } of files) {
    for (let i = 0; i < lines.length; i++) {
      const n = (lines[i].match(re) || []).length;
      if (!n) continue;
      if (pkgAt[i] === "src/intl-polyfill.ts") continue; // the polyfill is not a caller
      count += n;
      sites.push({ member: name, package: pkgAt[i], file, line: i + 1, snippet: lines[i].trim().slice(0, 160) });
    }
  }
  members[name] = count;
}
fs.writeFileSync("dist/intl-usage.json", JSON.stringify({ members, sites }, null, 2));
console.log(JSON.stringify(members, null, 2));
