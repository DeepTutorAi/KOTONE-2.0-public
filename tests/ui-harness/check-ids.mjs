// Reports every literal #id that a page's JS looks up but neither the page HTML
// nor the JS itself defines. Usage: node check-ids.mjs <repoRoot>
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = process.argv[2] || fileURLToPath(new URL("../..", import.meta.url));
const read = (rel) => fs.readFileSync(path.join(root, rel), "utf8");

// The Control Center entry module imports the modules under src/control-center/.
const controlCenterModules = fs.existsSync(path.join(root, "src/control-center"))
  ? fs.readdirSync(path.join(root, "src/control-center")).filter((name) => name.endsWith(".js")).sort().map((name) => `src/control-center/${name}`)
  : [];

const pages = [
  { html: "src/control-center.html", js: ["src/control-center.js", ...controlCenterModules, "src/control-center-profile-validation.js"] },
  { html: "src/setup.html", js: ["src/setup.js"] },
];

function definedIds(text) {
  const ids = new Set();
  for (const m of text.matchAll(/\bid\s*=\s*["']([A-Za-z][\w-]*)["']/g)) ids.add(m[1]);
  for (const m of text.matchAll(/\.id\s*=\s*["'`]([A-Za-z][\w-]*)["'`]/g)) ids.add(m[1]);
  return ids;
}

function queriedIds(text) {
  const out = new Map();
  const add = (id, line) => { if (!out.has(id)) out.set(id, []); out.get(id).push(line); };
  const lines = text.split(/\r?\n/);
  lines.forEach((line, i) => {
    for (const m of line.matchAll(/["'`]#([A-Za-z][\w-]*)(?=["'`\s,.:\[>~+)])/g)) add(m[1], i + 1);
    for (const m of line.matchAll(/getElementById\(\s*["'`]([A-Za-z][\w-]*)["'`]/g)) add(m[1], i + 1);
  });
  return out;
}

let misses = 0;
for (const page of pages) {
  const html = read(page.html);
  const defined = definedIds(html);
  const jsTexts = page.js.map((rel) => [rel, read(rel)]);
  for (const [, text] of jsTexts) for (const id of definedIds(text)) defined.add(id);
  for (const [rel, text] of jsTexts) {
    for (const [id, lines] of queriedIds(text)) {
      if (defined.has(id)) continue;
      misses += 1;
      console.log(`MISS ${rel} #${id} lines ${lines.join(",")}`);
    }
  }
}
console.log(`total misses: ${misses}`);
process.exitCode = misses ? 1 : 0;
