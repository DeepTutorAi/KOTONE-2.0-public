// Motion stays subtle and switches off with Windows' reduced motion: one rule in the
// prefers-reduced-motion block removes every animation and transition, no other rule outranks it,
// and scripts start no motion of their own.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";

const css = readFileSync(new URL("styles.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

// The body of each @media block whose condition matches `condition`, with nested braces kept.
function mediaBlocks(condition) {
  const blocks = [];
  for (const match of css.matchAll(/@media\s*([^{]+)\{/g)) {
    if (!condition.test(match[1])) continue;
    let depth = 1;
    let index = match.index + match[0].length;
    const start = index;
    while (depth > 0 && index < css.length) {
      if (css[index] === "{") depth += 1;
      if (css[index] === "}") depth -= 1;
      index += 1;
    }
    blocks.push({ start: match.index, end: index, body: css.slice(start, index - 1) });
  }
  return blocks;
}

const reduced = mediaBlocks(/prefers-reduced-motion:\s*reduce/);
assert.ok(reduced.length > 0, "styles.css has a reduced-motion block");
const reset = reduced.map((block) => block.body.match(/\*\s*,\s*\*::before\s*,\s*\*::after\s*\{([^}]*)\}/)).find(Boolean);
assert.ok(reset, "the reduced-motion block covers every element and pseudo-element");
assert.match(reset[1], /animation:\s*none\s*!important/, "every animation is off under reduced motion");
assert.match(reset[1], /transition:\s*none\s*!important/, "every transition is off under reduced motion");

// Outside the reduced-motion blocks, no animation or transition is marked !important, so the reset
// above wins over each of them, and each animation names keyframes that exist.
const outside = reduced.reduceRight((text, block) => text.slice(0, block.start) + text.slice(block.end), css);
const motionDeclarations = [...outside.matchAll(/(?:^|[;{\s])(animation(?:-name)?|transition(?:-property)?)\s*:\s*([^;}]+)/g)];
assert.ok(motionDeclarations.length > 0, "the stylesheet has motion to switch off");
const keyframes = new Set([...css.matchAll(/@keyframes\s+([\w-]+)/g)].map((match) => match[1]));
for (const [, property, value] of motionDeclarations) {
  assert.doesNotMatch(value, /!important/, `${property}: ${value} would outrank the reduced-motion reset`);
  if (property.startsWith("animation") && value.trim() !== "none") {
    const name = value.trim().split(/\s+/).find((part) => keyframes.has(part));
    assert.ok(name, `${property}: ${value} names defined keyframes`);
  }
}
// The motion the plan asks for: page and wizard step fade, pose crossfade, progress shimmer.
for (const selector of [".cc-page.active", ".cc-wizard-step", ".cc-companion-image", ".cc-companion-image--leaving"]) {
  assert.match(outside, new RegExp(`(^|\\n)${selector.replace(/[.-]/g, (c) => `\\${c}`)}\\s*\\{[^}]*animation:\\s*cc-fade-(in|out)`), `${selector} fades`);
}
assert.match(outside, /\.cc-progress-bar::after[\s\S]*?animation:\s*cc-progress-shimmer/, "a running bar shimmers");
// Every animation, the indeterminate progress slide included, changes only opacity and transform.
for (const name of keyframes) {
  const body = css.match(new RegExp(`@keyframes ${name}\\s*\\{([\\s\\S]*?)\\n\\}`))?.[1] ?? "";
  assert.ok(body.trim(), `${name} has a body`);
  const properties = [...body.matchAll(/([\w-]+)\s*:/g)].map((match) => match[1]);
  assert.deepEqual(properties.filter((property) => !["opacity", "transform"].includes(property)), [], `${name} animates only opacity and transform, so no layout runs per frame`);
}

// Scripts start no motion of their own: no inline animation or transition and no smooth scrolling.
const scriptDirs = [new URL("./", import.meta.url), new URL("control-center/", import.meta.url)];
for (const dir of scriptDirs) {
  for (const name of readdirSync(dir).filter((file) => file.endsWith(".js"))) {
    const source = readFileSync(new URL(name, dir), "utf8");
    assert.doesNotMatch(source, /\.style\.(animation|transition)\w*\s*=/, `${name} sets no animation from script`);
    assert.doesNotMatch(source, /behavior:\s*["']smooth["']/, `${name} does not scroll smoothly`);
    assert.doesNotMatch(source, /\.animate\(/, `${name} uses no Web Animations`);
  }
}

console.log("motion tests passed");
