// Loads src/control-center.js as a real ES module with stubbed DOM and Tauri globals,
// runs DOMContentLoaded, exercises Ctrl+digit navigation and Copy Diagnostics, and
// fails on any uncaught error or ReferenceError logged during the run.
// Usage: node cc-smoke.mjs <repoRoot>
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = process.argv[2] || fileURLToPath(new URL("../..", import.meta.url));
const errors = [];
const logs = [];

class FakeClassList {
  constructor() { this.values = new Set(); }
  add(...n) { n.forEach((x) => this.values.add(x)); }
  remove(...n) { n.forEach((x) => this.values.delete(x)); }
  toggle(n, force) { const on = force === undefined ? !this.values.has(n) : Boolean(force); if (on) this.values.add(n); else this.values.delete(n); return on; }
  contains(n) { return this.values.has(n); }
}

class FakeElement {
  constructor(selector) {
    this.selector = selector;
    this.dataset = {};
    this.style = {};
    this.children = [];
    this.classList = new FakeClassList();
    this.attributes = new Map();
    this.listeners = new Map();
    this.textContent = "";
    this.innerHTML = "";
    this.value = "";
    this.checked = false;
    this.disabled = false;
    this.title = "";
  }
  addEventListener(type, fn) { if (!this.listeners.has(type)) this.listeners.set(type, []); this.listeners.get(type).push(fn); }
  removeEventListener() {}
  setAttribute(n, v) { this.attributes.set(n, String(v)); }
  getAttribute(n) { return this.attributes.has(n) ? this.attributes.get(n) : null; }
  removeAttribute(n) { this.attributes.delete(n); }
  appendChild(c) { this.children.push(c); return c; }
  append(...c) { this.children.push(...c); }
  prepend(...c) { this.children.unshift(...c); }
  replaceChildren(...c) { this.children = [...c]; }
  insertBefore(c) { this.children.push(c); return c; }
  remove() {}
  querySelector() { return null; }
  querySelectorAll() { return []; }
  closest() { return null; }
  contains() { return false; }
  // D5: Ctrl+8 opens the Developer page at its cloud chat test by focusing that section's heading.
  focus() { focused.push(this.selector); }
  blur() {}
  scrollIntoView() {}
  get options() { return this.children; }
  get firstChild() { return this.children[0] || null; }
}

const elements = new Map();
const focused = [];
// D5: the local and cloud chat tests share one Developer page.
const navPages = ["dashboard", "game", "history", "translation", "model", "settings", "developer"];
const navButtons = navPages.map((page) => { const b = new FakeElement(`nav:${page}`); b.dataset.page = page; return b; });
const pages = navPages.map((page) => { const p = new FakeElement(`page:${page}`); p.id = `page-${page}`; return p; });
const docListeners = new Map();
const document = {
  querySelector(sel) { if (!elements.has(sel)) elements.set(sel, new FakeElement(sel)); return elements.get(sel); },
  querySelectorAll(sel) { if (sel === ".cc-nav-btn") return navButtons; if (sel === ".cc-page") return pages; return []; },
  getElementById(id) { return this.querySelector(`#${id}`); },
  createElement(tag) { return new FakeElement(tag); },
  createTextNode(text) { return { textContent: text }; },
  createDocumentFragment() { return new FakeElement("fragment"); },
  addEventListener(type, fn) { if (!docListeners.has(type)) docListeners.set(type, []); docListeners.get(type).push(fn); },
  activeElement: null,
  body: new FakeElement("body"),
  documentElement: { lang: "th", dataset: {} },
};

let clipboardText = null;
const invokeCalls = [];
const responses = {
  get_runtime_readiness: { runtime_state: "running", model_state: "loaded", api_health: "healthy", health_ok: true, status_detail: "Runtime healthy" },
  get_app_settings: ({ close_to_tray: true, keep_awake_during_translation: true, developer_mode: true, ui_language: "th", theme: "system" }),
  get_active_ai_source: { source_kind: "local", model_id: "gemma", display_name: "Gemma 4 E4B" },
};
const windowListeners = new Map();
globalThis.window = {
  __TAURI__: {
    core: {
      invoke: async (cmd, payload) => {
        invokeCalls.push(cmd);
        if (cmd in responses) return responses[cmd];
        throw new Error(`stub: ${cmd} not implemented`);
      },
      convertFileSrc: (p) => p,
    },
    window: { getCurrentWindow: () => ({}) },
    event: { listen: async () => () => {} },
    app: { getVersion: async () => "0.1.5" },
  },
  addEventListener(type, fn) { if (!windowListeners.has(type)) windowListeners.set(type, []); windowListeners.get(type).push(fn); },
};
globalThis.document = document;
globalThis.localStorage = { m: new Map(), getItem(k) { return this.m.has(k) ? this.m.get(k) : null; }, setItem(k, v) { this.m.set(k, String(v)); } };
Object.defineProperty(globalThis, "navigator", { value: { clipboard: { writeText: async (t) => { clipboardText = t; } } }, configurable: true });
globalThis.alert = () => {};
globalThis.confirm = () => false;
globalThis.requestAnimationFrame = (cb) => cb();
globalThis.setInterval = () => 1;
globalThis.clearInterval = () => {};
const origError = console.error;
const origWarn = console.warn;
console.error = (...a) => { errors.push(a.map(String).join(" ")); };
console.warn = (...a) => { logs.push(a.map(String).join(" ")); };
console.log = (...a) => { logs.push(a.map(String).join(" ")); };
console.info = (...a) => { logs.push(a.map(String).join(" ")); };
process.on("unhandledRejection", (e) => { errors.push(`unhandledRejection: ${e?.stack || e}`); });

await import(pathToFileURL(path.join(root, "src", "control-center.js")).href);
for (const fn of windowListeners.get("DOMContentLoaded") || []) await fn();

let prevented = 0;
const key = (k) => ({ ctrlKey: true, key: k, preventDefault: () => { prevented += 1; } });
for (const fn of docListeners.get("keydown") || []) fn(key("8"));
const cloudActive = navButtons.find((b) => b.dataset.page === "developer").classList.contains("active")
  && pages.find((p) => p.id === "page-developer").classList.contains("active")
  && focused.at(-1) === "#developer-cloud-chat-title";
const preventedAfter8 = prevented;
for (const fn of docListeners.get("keydown") || []) fn(key("9"));
const preventedAfter9 = prevented;

const copyBtn = elements.get("#btn-copy-diag");
for (const fn of copyBtn?.listeners.get("click") || []) await fn();

responses.get_active_ai_source = undefined;
delete responses.get_active_ai_source;
const clipboardOk = clipboardText;
clipboardText = null;
Object.defineProperty(globalThis, "navigator", { value: { clipboard: { writeText: async () => { throw new Error("clipboard denied"); } } }, configurable: true });
for (const fn of copyBtn?.listeners.get("click") || []) await fn();
const notice = elements.get("#diagnostics-error");

console.error = origError;
console.warn = origWarn;
const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function/.test(line));
const result = {
  cloudActiveAfterCtrl8: cloudActive,
  preventDefaultOnCtrl8: preventedAfter8 === 1,
  noPreventDefaultOnCtrl9: preventedAfter9 === preventedAfter8,
  copyListeners: copyBtn?.listeners.get("click")?.length || 0,
  clipboardReport: clipboardOk,
  failureNoticeShown: notice ? !notice.classList.contains("hidden") && notice.textContent : null,
  overlayListenerQueries: ["#status-attached", "#status-ocr", "#dash-last-source", "#dash-last-translation", "#btn-k4-build", "#btn-refresh-k4-pipeline", "#cc-collapse-btn", "#k4-run-model-gate", "#k4-run-job", "#k4-run-artifact"].filter((s) => elements.has(s)),
  referenceErrors,
};
process.stdout.write(`${JSON.stringify(result, null, 2)}\n`);
const ok = cloudActive && result.preventDefaultOnCtrl8 && result.noPreventDefaultOnCtrl9 && result.copyListeners === 1
  && typeof clipboardOk === "string" && !/Attached Game/.test(clipboardOk) && /^Kotone v0\.1\.5$/m.test(clipboardOk)
  && /^Active AI Source: Local: Gemma 4 E4B$/m.test(clipboardOk)
  && typeof result.failureNoticeShown === "string" && result.failureNoticeShown.includes("clipboard denied")
  && result.overlayListenerQueries.length === 0 && referenceErrors.length === 0;
process.exitCode = ok ? 0 : 1;
