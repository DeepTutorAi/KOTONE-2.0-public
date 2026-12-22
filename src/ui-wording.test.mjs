// Wording rules for the Thai and English UI text: Kotone speaks in her own polite first person only
// in kotone.* lines, internal terms appear only in text that developer mode shows, and the core
// terms stay the same on every page.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { setUiLanguage, t, translationKeys } from "./i18n.js";

const keys = translationKeys("th");
const textIn = (language) => {
  setUiLanguage(language);
  return Object.fromEntries(keys.map((key) => [key, t(key)]));
};
// Placeholders such as {engine} are filled in at run time and are not part of the wording.
const withoutPlaceholders = (text) => text.replace(/\{\w+\}/g, "");
const th = textIn("th");
const en = textIn("en");
setUiLanguage("th");

// Kotone's voice: only her lines say หนู / ค่ะ / คะ or speak as "I", and each of her Thai lines is polite.
const kotoneKey = (key) => key.startsWith("kotone.") && key !== "kotone.name";
for (const key of keys) {
  if (kotoneKey(key)) {
    assert.match(th[key], /ค่ะ|คะ/, `${key} is polite Thai`);
    continue;
  }
  assert.doesNotMatch(th[key], /หนู|ค่ะ|คะ/, `${key} is neutral Thai, not Kotone's voice`);
  assert.doesNotMatch(en[key], /\b(I|I'm|I'll|I've|me|my)\b/, `${key} is neutral English, not Kotone's voice`);
}

// Internal terms only in text that developer mode shows.
const INTERNAL_TERMS = /\b(K4|artifacts?|checkpoints?|units?|gates?|dry-?run|manifests?|jobs?|runtimes?|SQLite|patch(es)?|backend)\b/i;
const DEVELOPER_ONLY_PREFIXES = ["developer.", "aiSetup.tech."];
const DEVELOPER_ONLY_KEYS = new Set([
  "run.backendProof", "run.checkpoint", "run.dryRun", "run.modelRuntime", "run.patchControls", "run.patchProof", "run.runtime",
  "settings.dataSqlitePath", "settings.dataSqliteStatus", "settings.dataNoDatabaseFile",
  "jobs.jobId", "dialogue.removePatch",
]);
const developerOnly = (key) => DEVELOPER_ONLY_KEYS.has(key) || DEVELOPER_ONLY_PREFIXES.some((prefix) => key.startsWith(prefix));
for (const key of keys.filter((item) => !developerOnly(item))) {
  for (const [language, text] of [["th", th[key]], ["en", en[key]]]) {
    assert.doesNotMatch(withoutPlaceholders(text), INTERNAL_TERMS, `${key} (${language}) shows an internal term outside developer mode: ${text}`);
  }
}

// In the pages, developer-only text sits inside an element that only developer mode shows.
function developerRanges(html) {
  const ranges = [];
  for (const match of html.matchAll(/<([a-z][a-z0-9]*)\b[^>]*(\bdata-developer-only\b|id="page-developer")[^>]*>/g)) {
    const tag = match[1];
    let depth = 0;
    const pattern = new RegExp(`<(/?)${tag}\\b[^>]*>`, "g");
    pattern.lastIndex = match.index;
    for (let next = pattern.exec(html); next; next = pattern.exec(html)) {
      depth += next[1] ? -1 : 1;
      if (depth === 0) {
        ranges.push([match.index, next.index]);
        break;
      }
    }
  }
  return ranges;
}
for (const page of ["control-center.html", "setup.html"]) {
  const html = readFileSync(new URL(page, import.meta.url), "utf8");
  const ranges = developerRanges(html);
  for (const match of html.matchAll(/data-i18n(?:-[a-z-]+)?="([\w.]+)"/g)) {
    if (!developerOnly(match[1])) continue;
    assert.ok(ranges.some(([start, end]) => match.index > start && match.index < end), `${page}: ${match[1]} shows only in developer mode`);
  }
}

// The same words for the same things on every page.
const CORE_TERMS = {
  "nav.library": "คลังเกม",
  "library.title": "คลังเกม",
  "gameCard.action.install": "ติดตั้งคำแปล",
  "dialogue.install": "ติดตั้งคำแปล",
  "gameCard.action.update": "อัปเดตคำแปล",
  "dialogue.update": "อัปเดตคำแปล",
  "run.uninstall": "ถอดคำแปลออกจากเกม",
  "ai.title": "AI ที่ใช้แปล",
  "setup.item.ai": "AI ที่ใช้แปล",
  "wizard.step.ai": "AI ที่ใช้แปล",
  "game.sectionCharacters": "ตัวละคร",
  "wizard.step.characters": "ตัวละคร",
};
for (const [key, term] of Object.entries(CORE_TERMS)) assert.equal(th[key], term, `${key} uses the shared term`);
const THAI_VARIANTS = /แพตช์|ไลบรารี|ลบคำแปล|เอาคำแปลออก|ท้องถิ่น|โลคัล|แคช|โปรไฟล์|ตัวละครในเกม/;
for (const key of keys.filter((item) => !developerOnly(item))) assert.doesNotMatch(th[key], THAI_VARIANTS, `${key} uses the shared terms: ${th[key]}`);
// Thai text names English words only where there is no plain Thai word (product and file names).
for (const key of keys.filter((item) => !developerOnly(item))) {
  assert.doesNotMatch(withoutPlaceholders(th[key]), /\b(engine|game|translation|install|update|library|cover|character)\b/i, `${key} has an English word in Thai: ${th[key]}`);
}

console.log("UI wording tests passed");
