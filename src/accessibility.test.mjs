// Static accessibility rules for the Control Center and the Local AI Setup window: focus that is
// visible to keyboard users, accessible names, live regions that do not read out every line, and
// modal dialogs that keep the page behind them still.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (name) => readFileSync(new URL(name, import.meta.url), "utf8");
const pages = { "control-center.html": read("control-center.html"), "setup.html": read("setup.html") };
const css = read("styles.css").replace(/\/\*[\s\S]*?\*\//g, "");
const entry = read("control-center.js");

function startTags(html) {
  return [...html.matchAll(/<([a-z][a-z0-9-]*)\b([^>]*)>/gi)].map((match) => ({ tag: match[1].toLowerCase(), attrs: match[2], index: match.index }));
}
function attr(attrs, name) {
  const match = attrs.match(new RegExp(`(?:^|\\s)${name}\\s*=\\s*"([^"]*)"`));
  return match ? match[1] : null;
}
const byId = (html, id) => startTags(html).find((tag) => attr(tag.attrs, "id") === id);
const cssRules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((match) => ({ selector: match[1].trim(), body: match[2] }));

// Headings that take focus on page, section and step changes are the only tabindex="-1" elements,
// and they show a light underline to keyboard users instead of a box ring.
for (const [name, html] of Object.entries(pages)) {
  const programmatic = startTags(html).filter((tag) => attr(tag.attrs, "tabindex") === "-1");
  assert.ok(programmatic.length > 0, `${name} has headings that take focus`);
  for (const tag of programmatic) assert.match(tag.tag, /^h[1-4]$/, `${name}: tabindex="-1" on <${tag.tag} ${tag.attrs.trim()}>`);
}
const headingFocus = cssRules.find((rule) => rule.selector === ':is(h1, h2, h3, h4)[tabindex="-1"]:focus');
const headingFocusVisible = cssRules.find((rule) => rule.selector === ':is(h1, h2, h3, h4)[tabindex="-1"]:focus-visible');
assert.match(headingFocus?.body ?? "", /outline:\s*none/, "no focus ring on a heading after pointer use");
assert.match(headingFocusVisible?.body ?? "", /text-decoration:\s*underline\s+2px\s+var\(--k-accent\)/, "keyboard users see a light underline");
for (const rule of cssRules.filter((item) => /(title|heading h3):focus-visible/.test(item.selector))) {
  assert.doesNotMatch(rule.body, /outline/, `${rule.selector} draws no box ring around a heading`);
}

// A rule that removes the focus outline for keyboard focus puts another visible indicator there.
for (const rule of cssRules.filter((item) => /:focus-visible/.test(item.selector) && /outline:\s*(none|0)/.test(item.body))) {
  assert.match(rule.body, /border-color|box-shadow|text-decoration|background/, `${rule.selector} keeps a visible focus indicator`);
}
for (const rule of cssRules.filter((item) => /:focus(?!-)/.test(item.selector) && /outline:\s*(none|0)/.test(item.body))) {
  const visibleRule = rule.selector.replace(/:focus(?!-)/g, ":focus-visible");
  const indicated = /border-color|box-shadow/.test(rule.body) || cssRules.some((other) => other.selector === visibleRule && /text-decoration|outline:\s*\d/.test(other.body));
  assert.ok(indicated, `${rule.selector} hides the outline without another indicator`);
}

// Progress is spoken through hidden polite regions; the visible lines that change with every
// translated line and the job list are not live regions.
const html = pages["control-center.html"];
for (const id of ["k4-run-step", "wizard-run-phase", "translation-history-list"]) {
  assert.equal(attr(byId(html, id).attrs, "aria-live"), null, `#${id} is not a live region`);
}
for (const id of ["k4-run-announcer", "wizard-run-announcer"]) {
  const tag = byId(html, id);
  assert.equal(attr(tag.attrs, "aria-live"), "polite", `#${id} is a polite live region`);
  assert.equal(attr(tag.attrs, "class"), "cc-visually-hidden", `#${id} is hidden from sight`);
}

for (const [name, page] of Object.entries(pages)) {
  const tags = startTags(page);
  // The page language is set for screen readers; i18n.js updates it on a switch.
  assert.match(page, /<html lang="th">/, `${name} declares its language`);
  // Every progress bar and dialog has a name.
  for (const tag of tags.filter((item) => attr(item.attrs, "role") === "progressbar")) {
    assert.ok(attr(tag.attrs, "aria-label") || attr(tag.attrs, "aria-labelledby"), `${name}: progressbar ${attr(tag.attrs, "id")} has a name`);
  }
  for (const tag of tags.filter((item) => item.tag === "dialog")) {
    const labelledBy = attr(tag.attrs, "aria-labelledby");
    assert.ok(labelledBy && byId(page, labelledBy), `${name}: dialog ${attr(tag.attrs, "id")} is named by an element on the page`);
  }
  // Every image has alternative text (empty for decoration).
  for (const tag of tags.filter((item) => item.tag === "img")) assert.notEqual(attr(tag.attrs, "alt"), null, `${name}: <img ${tag.attrs.trim()}> has alt`);
  // A button that shows only an icon is named.
  for (const match of page.matchAll(/<button\b([^>]*)>([\s\S]*?)<\/button>/g)) {
    const [, attrs, inner] = match;
    if (!/<svg\b/.test(inner)) continue;
    const text = inner.replace(/<svg[\s\S]*?<\/svg>/g, "").replace(/<[^>]+>/g, "").trim();
    assert.ok(text || attr(attrs, "aria-label"), `${name}: icon button ${attr(attrs, "id") || attrs.trim()} has a name`);
  }
  // Every form field has a label, an aria-label or a wrapping <label>.
  const labelled = new Set([...page.matchAll(/<label\b[^>]*\bfor="([^"]+)"/g)].map((match) => match[1]));
  const wrapped = [...page.matchAll(/<label\b[^>]*>([\s\S]*?)<\/label>/g)].map((match) => match[1]);
  for (const tag of tags.filter((item) => ["input", "select", "textarea"].includes(item.tag))) {
    const id = attr(tag.attrs, "id");
    const named = attr(tag.attrs, "aria-label") || (id && labelled.has(id)) || wrapped.some((inner) => inner.includes(tag.attrs));
    assert.ok(named, `${name}: <${tag.tag} ${tag.attrs.trim()}> has a label`);
  }
}

// Landmarks: the rail is a named navigation, the pages sit in main, the setup window has a main.
assert.match(html, /<nav class="cc-rail" aria-label="[^"]+" data-i18n-aria-label="nav.main">/);
assert.match(html, /<main class="cc-main">/);
assert.match(pages["setup.html"], /<main class="setup-main" aria-labelledby="setup-title">/);

// While a modal dialog is open, the Ctrl+digit shortcuts leave the page behind it alone.
const modalSelectors = entry.match(/const MODAL_DIALOG_SELECTORS = \[([^\]]*)\]/)?.[1] ?? "";
for (const tag of startTags(html).filter((item) => item.tag === "dialog")) {
  assert.ok(modalSelectors.includes(`"#${attr(tag.attrs, "id")}"`), `Ctrl+digit is ignored while #${attr(tag.attrs, "id")} is open`);
}

console.log("accessibility tests passed");
