// Evaluates every `<var>.contains("...")` call in hotfix_tests.rs whose <var> was read
// from a ../src frontend file, against the current frontend files. Reports each call
// whose truth value (including a leading `!`) is false, i.e. a broken assertion term.
// Usage: node hotfix-frontend-asserts.mjs <repoRoot>
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = process.argv[2] || fileURLToPath(new URL("../..", import.meta.url));
const testPath = path.join(root, "src-tauri", "src", "tests", "hotfix_tests.rs");
const source = fs.readFileSync(testPath, "utf8");

function unescapeRust(text) {
  return text.replace(/\\(u\{[0-9a-fA-F]+\}|.)/g, (_, esc) => {
    if (esc === "n") return "\n";
    if (esc === "t") return "\t";
    if (esc === "\\") return "\\";
    if (esc === "\"") return "\"";
    if (esc.startsWith("u{")) return String.fromCodePoint(parseInt(esc.slice(2, -1), 16));
    return esc;
  });
}

const testRe = /fn (test_\w+)\(\)\s*\{/g;
const starts = [...source.matchAll(testRe)].map((m) => ({ name: m[1], index: m.index }));
let broken = 0;
let checked = 0;
for (let t = 0; t < starts.length; t += 1) {
  const body = source.slice(starts[t].index, t + 1 < starts.length ? starts[t + 1].index : source.length);
  const vars = new Map();
  for (const m of body.matchAll(/let (\w+)\s*=\s*fs::read_to_string\(\s*"(\.\.\/src\/[^"]+)"\s*\)/g)) {
    const file = path.join(root, "src-tauri", m[2]);
    vars.set(m[1], fs.existsSync(file) ? fs.readFileSync(file, "utf8").replace(/\r\n/g, "\n") : null);
  }
  if (!vars.size) continue;
  const callRe = /(!?)\s*(\w+)\s*\.contains\(\s*(?:r#"([\s\S]*?)"#|"((?:[^"\\]|\\.)*)")\s*\)/g;
  for (const m of body.matchAll(callRe)) {
    const [, bang, variable, raw, escaped] = m;
    if (!vars.has(variable)) continue;
    const content = vars.get(variable);
    const needle = raw !== undefined ? raw : unescapeRust(escaped);
    checked += 1;
    if (content === null) {
      broken += 1;
      console.log(`BROKEN ${starts[t].name}: ${variable} file missing`);
      continue;
    }
    const has = content.includes(needle);
    const ok = bang ? !has : has;
    if (!ok) {
      broken += 1;
      console.log(`BROKEN ${starts[t].name}: ${bang}${variable}.contains(${JSON.stringify(needle)})`);
    }
  }
  for (const m of body.matchAll(/(\w+)\s*\.matches\("([^"]+)"\)\s*\.count\(\),\s*(\d+)/g)) {
    if (!vars.has(m[1]) || vars.get(m[1]) === null) continue;
    checked += 1;
    const count = vars.get(m[1]).split(m[2]).length - 1;
    if (count !== Number(m[3])) { broken += 1; console.log(`BROKEN ${starts[t].name}: ${m[1]}.matches(${m[2]}) = ${count}, expected ${m[3]}`); }
  }
}
console.log(`checked ${checked} frontend contains terms, broken ${broken}`);
process.exitCode = broken ? 1 : 0;
