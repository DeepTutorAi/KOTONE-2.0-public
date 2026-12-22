// Checks that every text/background pair the theme tokens are used for stays readable
// (WCAG AA, 4.5:1 for normal text) in both Moonlit (dark) and Dawn (light).
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const css = readFileSync(new URL("./styles.css", import.meta.url), "utf8");

function tokenBlock(selector) {
  const start = css.indexOf(`${selector} {`);
  assert.notEqual(start, -1, `${selector} token block is present`);
  const body = css.slice(start, css.indexOf("}", start));
  return Object.fromEntries([...body.matchAll(/--k-([\w-]+):\s*([^;]+);/g)].map(([, name, value]) => [name, value.trim()]));
}

function mediaLightBlock() {
  const start = css.indexOf("@media (prefers-color-scheme: light)");
  assert.notEqual(start, -1, "the follow-Windows light block is present");
  const inner = css.indexOf(':root:not([data-theme="dark"]) {', start);
  const body = css.slice(inner, css.indexOf("}", inner));
  return Object.fromEntries([...body.matchAll(/--k-([\w-]+):\s*([^;]+);/g)].map(([, name, value]) => [name, value.trim()]));
}

function parseColor(value) {
  const hex = value.match(/^#([0-9a-f]{6})$/i);
  if (hex) {
    const n = Number.parseInt(hex[1], 16);
    return { r: (n >> 16) & 255, g: (n >> 8) & 255, b: n & 255, a: 1 };
  }
  const rgba = value.match(/^rgba\(\s*(\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\s*\)$/);
  if (rgba) return { r: Number(rgba[1]), g: Number(rgba[2]), b: Number(rgba[3]), a: Number(rgba[4]) };
  throw new Error(`Unsupported color value: ${value}`);
}

function over(top, bottom) {
  const mix = (channel) => top[channel] * top.a + bottom[channel] * (1 - top.a);
  return { r: mix("r"), g: mix("g"), b: mix("b"), a: 1 };
}

function luminance({ r, g, b }) {
  const linear = (channel) => {
    const c = channel / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
}

function contrast(foreground, background) {
  const [light, dark] = [luminance(foreground), luminance(background)].sort((a, b) => b - a);
  return (light + 0.05) / (dark + 0.05);
}

const MIN_TEXT_CONTRAST = 4.5;
const PLACEHOLDER_TOKEN = "text-secondary";
const PLACEHOLDER_BACKGROUNDS = ["bg", "surface", "surface-raised"];

// Hint text uses its token at full strength; the browser default is a faded grey below 4.5:1.
const placeholderRules = [...css.matchAll(/::placeholder\s*\{([^}]*)\}/g)].map((match) => match[1]);
assert.equal(placeholderRules.length, 1, "one rule styles every field hint");
assert.match(placeholderRules[0], new RegExp(`color:\\s*var\\(--k-${PLACEHOLDER_TOKEN}\\)`), "field hints use the secondary text token");
assert.match(placeholderRules[0], /opacity:\s*1\s*;/, "field hints are not faded by the browser default opacity");

const SOLID_BACKGROUNDS = ["bg", "surface", "surface-raised", "rail", "hover"];

// [text token, background token, optional translucent tint laid over that background]
const PAIRS = [
  ...SOLID_BACKGROUNDS.flatMap((bg) => [["text", bg], ["text-secondary", bg]]),
  ...["bg", "surface", "surface-raised"].flatMap((bg) => [
    ["text-muted", bg],
    ["accent", bg],
    ["success", bg],
    ["warning", bg],
    ["danger", bg],
  ]),
  ["on-accent", "accent-fill"],
  ["on-accent", "accent-fill-hover"],
  ["accent", "surface", "accent-tint"],
  ["text", "surface", "accent-tint"],
  ["danger", "surface", "danger-tint"],
  ["text", "surface", "danger-tint"],
  // Icon rail: the version under the rail items and the current rail item.
  ["text-muted", "rail"],
  ["accent", "rail", "accent-tint"],
  // Dialogue box: a destructive choice on the raised dialogue surface.
  ["danger", "surface-raised", "danger-tint"],
  // Library card menu: the remove item under the pointer.
  ["danger", "hover"],
  // Game page install steps: the running step in the translation panel.
  ["text", "surface-raised", "accent-tint"],
  ["accent", "surface-raised", "accent-tint"],
  // Add-game wizard: the current step in the step indicator on the window background.
  ["text", "bg", "accent-tint"],
  // AI page model list: an option's facts on the chosen option.
  ["text-secondary", "surface-raised", "accent-tint"],
  // Local AI setup window: the technical labels and their summary on a failed setup's card.
  ["text-secondary", "surface", "danger-tint"],
  ["accent", "surface", "danger-tint"],
  // Field hints (::placeholder) on the field backgrounds: the window background behind text
  // areas and text inputs, and the card surfaces that show through the chat and key inputs.
  ...PLACEHOLDER_BACKGROUNDS.map((bg) => [PLACEHOLDER_TOKEN, bg]),
];

const themes = {
  moonlit: tokenBlock(":root"),
  dawn: tokenBlock(':root[data-theme="light"]'),
};

assert.deepEqual(mediaLightBlock(), themes.dawn, "follow-Windows light tokens match the Dawn tokens");
assert.deepEqual(Object.keys(themes.dawn).sort(), Object.keys(themes.moonlit).sort(), "both themes define the same tokens");

const failures = [];
for (const [themeName, tokens] of Object.entries(themes)) {
  for (const [text, background, tint] of PAIRS) {
    const base = parseColor(tokens[background]);
    const backdrop = tint ? over(parseColor(tokens[tint]), base) : base;
    const ratio = contrast(parseColor(tokens[text]), backdrop);
    if (ratio < MIN_TEXT_CONTRAST) {
      failures.push(`${themeName}: ${text} on ${tint ? `${tint} over ` : ""}${background} is ${ratio.toFixed(2)}:1`);
    }
  }
}
assert.deepEqual(failures, [], `text contrast below ${MIN_TEXT_CONTRAST}:1`);
