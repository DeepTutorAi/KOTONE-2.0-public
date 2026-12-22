// Checks that the Control Center modules under src/control-center/ never import each other in a
// cycle. Shared state lives in state.js and upward calls go through the hooks the entry module
// registers, so a cycle means a module was placed in the wrong layer.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";

const folder = new URL("./control-center/", import.meta.url);
const modules = readdirSync(folder).filter((name) => name.endsWith(".js")).sort();
assert.ok(modules.length > 0, "the Control Center modules are present");

const imports = new Map(modules.map((name) => {
  const source = readFileSync(new URL(name, folder), "utf8");
  return [name, [...source.matchAll(/from "\.\/([\w-]+\.js)"/g)].map(([, target]) => target)];
}));

for (const [name, targets] of imports) {
  for (const target of targets) assert.ok(imports.has(target), `${name} imports ${target}, which exists`);
}

const finished = new Set();
function assertNoCycle(name, path) {
  if (finished.has(name)) return;
  assert.ok(!path.includes(name), `import cycle: ${[...path.slice(path.indexOf(name)), name].join(" -> ")}`);
  for (const target of imports.get(name)) assertNoCycle(target, [...path, name]);
  finished.add(name);
}
for (const name of modules) assertNoCycle(name, []);
