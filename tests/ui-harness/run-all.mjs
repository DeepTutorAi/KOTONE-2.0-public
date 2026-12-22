// Runs every frontend check: the node unit tests (src/*.test.mjs), a syntax check of every
// src/**/*.js file and every scenario in this folder. Prints one PASS or FAIL line per check, the
// output of each failed check, and exits with 1 when anything failed.
// Usage: node tests/ui-harness/run-all.mjs   (or: npm run test:ui)
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..", "..");
const srcDir = path.join(root, "src");
const FAILED_OUTPUT_LINES = 60;

function run(args) {
  return new Promise((resolve) => {
    const child = spawn(process.execPath, args, { cwd: root });
    let output = "";
    child.stdout.on("data", (chunk) => { output += chunk; });
    child.stderr.on("data", (chunk) => { output += chunk; });
    child.on("error", (error) => resolve({ code: 1, output: `${output}${error.message}\n` }));
    child.on("close", (code) => resolve({ code, output }));
  });
}

function sourceFiles(dir, accept) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === "node_modules" ? [] : sourceFiles(full, accept);
    return accept(entry.name) ? [full] : [];
  }).sort();
}

// The last line that says something, skipping lines that only close a JSON report.
const lastLine = (output) => output.trim().split(/\r?\n/).filter((line) => /[\p{L}\p{N}]/u.test(line)).at(-1) ?? "";

async function syntaxCheck(files) {
  const failures = [];
  for (const file of files) {
    const result = await run(["--check", file]);
    if (result.code !== 0) failures.push(result.output);
  }
  return { code: failures.length ? 1 : 0, output: failures.join("\n") || `${files.length} files parsed` };
}

const unitTests = fs.readdirSync(srcDir).filter((name) => name.endsWith(".test.mjs")).sort().map((name) => path.join(srcDir, name));
const scripts = sourceFiles(srcDir, (name) => name.endsWith(".js"));
const scenarios = fs.readdirSync(here).filter((name) => name.endsWith(".mjs") && name !== "run-all.mjs").sort();

const checks = [
  { name: `node unit tests (${unitTests.length} files)`, result: run(["--test", ...unitTests]) },
  { name: `node --check (${scripts.length} files)`, result: syntaxCheck(scripts) },
  ...scenarios.map((name) => ({ name, result: run([path.join(here, name), root]) })),
];

let failed = 0;
for (const check of checks) {
  const { code, output } = await check.result;
  const ok = code === 0;
  if (!ok) failed += 1;
  console.log(`${ok ? "PASS" : "FAIL"}  ${check.name.padEnd(34)} ${lastLine(output).slice(0, 120)}`);
  if (!ok) {
    const lines = output.trim().split(/\r?\n/);
    console.log(`----- output of ${check.name} (last ${FAILED_OUTPUT_LINES} lines) -----`);
    console.log(lines.slice(-FAILED_OUTPUT_LINES).join("\n"));
    console.log("-----");
  }
}
console.log(`\n${checks.length - failed} passed, ${failed} failed`);
process.exitCode = failed ? 1 : 0;
