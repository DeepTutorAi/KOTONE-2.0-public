// Checks the static markup of the AI, Settings and Developer pages: every visible text and every
// title, placeholder and label goes through the UI text layer (so English mode shows no Thai and
// Thai mode no English chrome), cloud provider controls live only on the developer-only page,
// technical details stay hidden outside developer mode, and no app version is written into src.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { setUiLanguage, t, translationKeys } from "./i18n.js";

const read = (relative) => readFileSync(new URL(relative, import.meta.url), "utf8");
const html = read("./control-center.html");

const VOID_ELEMENTS = new Set(["area", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track", "wbr"]);
const TRANSLATED_ATTRIBUTES = { title: "data-i18n-title", placeholder: "data-i18n-placeholder", "aria-label": "data-i18n-aria-label" };
// Text with no letters (a dash placeholder, a slash, numbers) reads the same in both languages.
const LETTERS = /[A-Za-z฀-๿]/;

function attributes(source) {
  const found = {};
  for (const match of source.matchAll(/([\w:-]+)(?:\s*=\s*("([^"]*)"|'([^']*)'))?/g)) {
    found[match[1]] = match[3] ?? match[4] ?? "";
  }
  return found;
}

// The elements and text of the section whose id is `id`, as a flat list with each node's
// ancestors (innermost last).
function sectionNodes(id) {
  const start = html.indexOf(`<section id="${id}"`);
  assert.notEqual(start, -1, `#${id} is present`);
  const nodes = [];
  const stack = [];
  const token = /<!--[\s\S]*?-->|<(\/?)([a-zA-Z][\w-]*)([^>]*?)(\/?)>|([^<]+)/g;
  token.lastIndex = start;
  let match;
  while ((match = token.exec(html))) {
    const [, closing, tag, attributeSource, selfClosing, text] = match;
    if (text !== undefined) {
      if (text.trim()) nodes.push({ text: text.trim(), ancestors: [...stack] });
      continue;
    }
    if (!tag) continue;
    const name = tag.toLowerCase();
    if (closing) {
      while (stack.length && stack.pop().name !== name);
      if (!stack.length) break;
      continue;
    }
    const element = { name, attributes: attributes(attributeSource) };
    nodes.push({ element, ancestors: [...stack] });
    if (!selfClosing && !VOID_ELEMENTS.has(name)) stack.push(element);
  }
  return nodes;
}

const PAGES = ["page-model", "page-settings", "page-developer"];
for (const page of PAGES) {
  const nodes = sectionNodes(page);
  for (const node of nodes) {
    if (node.text !== undefined) {
      if (!LETTERS.test(node.text)) continue;
      const owner = node.ancestors.at(-1);
      const untranslated = node.ancestors.some((ancestor) => ancestor.attributes.translate === "no");
      assert.ok(
        untranslated || owner?.attributes["data-i18n"] !== undefined,
        `#${page}: "${node.text}" in <${owner?.name}> goes through the UI text layer`,
      );
      continue;
    }
    for (const [attribute, marker] of Object.entries(TRANSLATED_ATTRIBUTES)) {
      if (node.element.attributes[attribute] === undefined) continue;
      assert.ok(node.element.attributes[marker] !== undefined, `#${page}: the ${attribute} of <${node.element.name}> has ${marker}`);
    }
  }
}

// The Thai text written in the markup is the Thai dictionary text, so nothing changes when the
// first translation pass runs.
setUiLanguage("th");
for (const page of PAGES) {
  for (const node of sectionNodes(page)) {
    if (node.text === undefined || node.ancestors.at(-1)?.attributes["data-i18n"] === undefined) continue;
    const owner = node.ancestors.at(-1);
    const params = owner.attributes["data-i18n-params"] ? JSON.parse(owner.attributes["data-i18n-params"]) : {};
    assert.equal(node.text, t(owner.attributes["data-i18n"], params), `#${page}: ${owner.attributes["data-i18n"]}`);
  }
}

// Every text these pages can show: English holds no Thai, and Thai holds no English words apart
// from names that read the same in both (products, units, acronyms) and {placeholders}.
const PAGE_KEY_PREFIXES = ["ai.", "developer.", "settings.", "licenses."];
const OTHER_PAGE_KEYS = [
  "nav.ai", "nav.settings", "nav.developer", "wizard.ai.setupError", "error.aiSourceLocked",
  "dialogue.clearCache", "dialogue.cancel", "kotone.confirmClearCache", "toast.diagnosticsCopied",
];
const SHARED_NAMES = /\b(?:AI|API|CPU|Kotone|Windows|Credential|Manager|SQLite|OpenAI|Gemini|DeepSeek|Qwen|Claude|[KMG]?B)\b/g;
const PLACEHOLDER = /\{\w+\}/g;
const pageKeys = [...translationKeys("th").filter((key) => PAGE_KEY_PREFIXES.some((prefix) => key.startsWith(prefix))), ...OTHER_PAGE_KEYS];
for (const count of [1, 2]) {
  for (const key of pageKeys) {
    setUiLanguage("th");
    assert.doesNotMatch(t(key, { count }).replace(PLACEHOLDER, "").replace(SHARED_NAMES, ""), /[A-Za-z]/, `th ${key} has no English words`);
    setUiLanguage("en");
    assert.doesNotMatch(t(key, { count }), /[฀-๿]/, `en ${key} has no Thai`);
  }
}
setUiLanguage("th");

// Cloud provider controls are on the Developer page only; the AI page offers no cloud choice.
const aiPage = sectionNodes("page-model");
assert.ok(
  aiPage.every((node) => (node.text === undefined || !/cloud/i.test(node.text))
    && (!node.element || !Object.keys(node.element.attributes).some((name) => name.startsWith("data-cloud")))),
  "the AI page has no cloud provider UI",
);
const developerPage = sectionNodes("page-developer");
const cloudCards = developerPage.filter((node) => node.element?.attributes["data-cloud-provider-card"] !== undefined);
assert.deepEqual(cloudCards.map((node) => node.element.attributes["data-cloud-provider-card"]), ["openai", "gemini", "deepseek", "qwen", "claude"]);
assert.equal(html.match(/data-cloud-provider-card="/g).length, cloudCards.length, "no cloud card outside the Developer page");
for (const id of ["chat-test-input", "cloud-chat-test-input", "btn-copy-diag", "diagnostics-error", "runtime-status", "model-api-health", "model-name", "model-setup-selection", "model-context", "model-keepalive", "active-ai-source"]) {
  assert.ok(developerPage.some((node) => node.element?.attributes.id === id), `#${id} is on the Developer page`);
}
for (const id of ["btn-open-setup", "btn-reconnect", "btn-check-health", "ai-state", "model-catalog-list"]) {
  assert.ok(aiPage.some((node) => node.element?.attributes.id === id), `#${id} is on the AI page`);
}

// The Developer page is reached only from its rail item, which shows in developer mode only, and
// the Settings technical rows are hidden (and so out of the Tab order) until then.
assert.match(html, /<li class="hidden" data-developer-only>\s*<button class="cc-nav-btn cc-rail-btn" type="button" data-page="developer"/);
assert.match(html, /<details id="settings-technical-details" class="[^"]*\bhidden\b[^"]*" data-developer-only>/);
const settingsPage = sectionNodes("page-settings");
const technicalIds = new Set(["app-data-models", "app-data-sqlite-path", "app-data-sqlite-status", "app-data-skipped"]);
for (const node of settingsPage) {
  if (!technicalIds.has(node.element?.attributes.id)) continue;
  assert.ok(node.ancestors.some((ancestor) => ancestor.attributes.id === "settings-technical-details"), `#${node.element.attributes.id} is a technical row`);
}

// The version shown in the rail and in About comes from getVersion; src never repeats it.
const versions = [
  JSON.parse(read("../package.json")).version,
  JSON.parse(read("../src-tauri/tauri.conf.json")).version,
].filter(Boolean);
const sourceFiles = [
  ...readdirSync(new URL("./", import.meta.url)).filter((name) => /\.(js|html)$/.test(name)).map((name) => `./${name}`),
  ...readdirSync(new URL("./control-center/", import.meta.url)).filter((name) => name.endsWith(".js")).map((name) => `./control-center/${name}`),
];
for (const file of sourceFiles) {
  const source = read(file);
  for (const version of versions) assert.ok(!source.includes(version), `${file} does not hard-code the version ${version}`);
}
assert.match(read("./control-center/settings.js"), /window\.__TAURI__\.app\.getVersion\(\)/);

console.log("control-center page markup tests passed");
