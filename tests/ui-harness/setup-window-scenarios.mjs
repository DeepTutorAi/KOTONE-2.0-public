// Drives the real src/setup.js (Local AI Setup window) as an ES module over a fake DOM built from
// the real src/setup.html, with a stubbed Tauri bridge that never downloads anything. It checks:
// the theme and language from the saved settings, the plain text of every step and error in Thai
// and English, the buttons per step, progress values from stubbed events (real numbers only,
// indeterminate otherwise), Esc never stopping or hiding a download, the close button calling
// show_control_center then hide while a download keeps running, Finish calling
// finish_runtime_setup, start_runtime_setup only after Install, Resume or Try again, developer
// details only in developer mode, no style attributes, and no English left in Thai mode outside
// model names and sizes. It then runs the same checks in English (--english).
// Usage: node setup-window-scenarios.mjs <repoRoot> [--english]
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = process.argv[2] || fileURLToPath(new URL("../..", import.meta.url));
const englishMode = process.argv.includes("--english");
const LANGUAGE = englishMode ? "en" : "th";
const checks = [];
const errors = [];
const check = (name, ok, detail = "") => checks.push({ name: `${englishMode ? "[en] " : ""}${name}`, ok: Boolean(ok), detail: String(detail) });
const THAI = /[฀-๿]/;

// ===== Fake DOM built from the real markup =====
const styleWrites = [];
const kebab = (name) => name.replace(/[A-Z]/g, (letter) => `-${letter.toLowerCase()}`);
class FakeText {
  constructor(text) { this.text = text; this.parentNode = null; }
  get textContent() { return this.text; }
}
class FakeElement {
  constructor(tagName) {
    this.tagName = tagName.toUpperCase();
    this.attributes = new Map();
    this.classes = new Set();
    this.children = [];
    this.parentNode = null;
    this.listeners = new Map();
    this.style = {};
    this.disabled = false;
    this.scrollTop = 0;
    this.rooted = false;
    const element = this;
    this.classList = {
      add: (...names) => names.forEach((name) => element.classes.add(name)),
      remove: (...names) => names.forEach((name) => element.classes.delete(name)),
      contains: (name) => element.classes.has(name),
      toggle: (name, force) => {
        const on = force === undefined ? !element.classes.has(name) : Boolean(force);
        if (on) element.classes.add(name); else element.classes.delete(name);
        return on;
      },
    };
    this.dataset = new Proxy({}, {
      get: (_, key) => (typeof key === "string" ? element.getAttribute(`data-${kebab(key)}`) ?? undefined : undefined),
      set: (_, key, value) => { element.setAttribute(`data-${kebab(key)}`, value); return true; },
      deleteProperty: (_, key) => { element.removeAttribute(`data-${kebab(key)}`); return true; },
    });
  }
  get id() { return this.getAttribute("id") || ""; }
  set id(value) { this.setAttribute("id", value); }
  // As in a browser, the lang property reflects the attribute.
  get lang() { return this.getAttribute("lang") || ""; }
  set lang(value) { this.setAttribute("lang", value); }
  get className() { return [...this.classes].join(" "); }
  set className(value) { this.classes = new Set(String(value).split(/\s+/).filter(Boolean)); }
  set src(value) { this.setAttribute("src", value); }
  get src() { return this.getAttribute("src") || ""; }
  set alt(value) { this.setAttribute("alt", value); }
  set type(value) { this.setAttribute("type", value); }
  setAttribute(name, value) {
    if (name === "style") styleWrites.push(`${this.tagName}#${this.id}: ${value}`);
    if (name === "class") { this.className = value; return; }
    this.attributes.set(name, String(value));
  }
  getAttribute(name) {
    if (name === "class") return this.className;
    return this.attributes.has(name) ? this.attributes.get(name) : null;
  }
  hasAttribute(name) { return this.getAttribute(name) !== null; }
  removeAttribute(name) { this.attributes.delete(name); }
  get textContent() { return this.children.map((child) => child.textContent).join(""); }
  set textContent(value) { this.replaceChildren(new FakeText(String(value ?? ""))); }
  set innerHTML(value) {
    if (/style\s*=/.test(String(value))) styleWrites.push(`${this.tagName}#${this.id}: ${value}`);
    this.textContent = value;
  }
  adopt(child) { if (child.parentNode) child.parentNode.children = child.parentNode.children.filter((item) => item !== child); child.parentNode = this; return child; }
  appendChild(child) { this.children.push(this.adopt(child)); return child; }
  append(...children) { for (const child of children) this.appendChild(typeof child === "string" ? new FakeText(child) : child); }
  replaceChildren(...children) {
    for (const old of this.children) old.parentNode = null;
    this.children = [];
    this.append(...children);
  }
  remove() { if (this.parentNode) this.parentNode.children = this.parentNode.children.filter((child) => child !== this); this.parentNode = null; }
  get isConnected() { for (let node = this; node; node = node.parentNode) if (node.rooted) return true; return false; }
  checkVisibility() {
    for (let node = this; node; node = node.parentNode) if (node.classes?.has("hidden")) return false;
    return this.isConnected;
  }
  addEventListener(type, fn) { if (!this.listeners.has(type)) this.listeners.set(type, []); this.listeners.get(type).push(fn); }
  removeEventListener() {}
  dispatch(type, extra = {}) {
    const event = { type, target: this, defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, ...extra };
    for (const fn of [...(this.listeners.get(type) || [])]) fn(event);
    return event;
  }
  focus() { fakeDocument.activeElement = this; }
  blur() {}
  descendants() { return this.children.flatMap((child) => (child instanceof FakeElement ? [child, ...child.descendants()] : [])); }
  matches(selector) {
    if (selector.startsWith("#")) return this.id === selector.slice(1);
    if (selector.startsWith(".")) return this.classes.has(selector.slice(1));
    const attribute = selector.match(/^\[([\w-]+)\]$/);
    if (attribute) return this.hasAttribute(attribute[1]);
    return false;
  }
  querySelectorAll(selector) {
    if (!/^(#[\w-]+|\.[\w-]+|\[[\w-]+\])$/.test(selector)) return [];
    return this.descendants().filter((element) => element.matches(selector));
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
}

const VOID_ELEMENTS = new Set(["br", "img", "input", "link", "meta"]);
function parseMarkup(html) {
  const htmlElement = new FakeElement("html");
  htmlElement.rooted = true;
  const stack = [htmlElement];
  const token = /<!--[\s\S]*?-->|<!doctype[^>]*>|<(\/?)([a-zA-Z][\w-]*)([^>]*?)(\/?)>|([^<]+)/gi;
  let match;
  let body = null;
  let inScript = false;
  while ((match = token.exec(html))) {
    const [, closing, tag, attributeSource, selfClosing, text] = match;
    if (text !== undefined) {
      if (!inScript && text.trim()) stack.at(-1).appendChild(new FakeText(text.replace(/\s+/g, " ").trim()));
      continue;
    }
    if (!tag) continue;
    const name = tag.toLowerCase();
    if (closing) {
      if (name === "script") inScript = false;
      while (stack.length > 1 && stack.pop().tagName.toLowerCase() !== name);
      continue;
    }
    if (name === "html") {
      for (const [, attribute, value] of attributeSource.matchAll(/([\w:-]+)(?:\s*=\s*"([^"]*)")?/g)) htmlElement.setAttribute(attribute, value ?? "");
      continue;
    }
    const element = new FakeElement(name);
    for (const [, attribute, value] of attributeSource.matchAll(/([\w:-]+)(?:\s*=\s*"([^"]*)")?/g)) element.setAttribute(attribute, value ?? "");
    stack.at(-1).appendChild(element);
    if (name === "body") body = element;
    if (name === "script") inScript = !selfClosing;
    if (!selfClosing && !VOID_ELEMENTS.has(name)) stack.push(element);
  }
  return { htmlElement, body };
}

const html = fs.readFileSync(path.join(root, "src", "setup.html"), "utf8");
let fakeDocument;
let fakeWindow;
const documentListeners = new Map();
const windowListeners = new Map();
function buildDocument() {
  const { htmlElement, body } = parseMarkup(html);
  documentListeners.clear();
  windowListeners.clear();
  fakeDocument = {
    documentElement: htmlElement,
    body,
    activeElement: body,
    scrollTop: 0,
    createElement: (tag) => new FakeElement(tag),
    createTextNode: (text) => new FakeText(text),
    querySelector: (selector) => htmlElement.querySelector(selector),
    querySelectorAll: (selector) => htmlElement.querySelectorAll(selector),
    getElementById: (id) => htmlElement.querySelector(`#${id}`),
    addEventListener(type, fn) { if (!documentListeners.has(type)) documentListeners.set(type, []); documentListeners.get(type).push(fn); },
  };
  globalThis.document = fakeDocument;
}
const $ = (selector) => fakeDocument.querySelector(selector);
function fireWindow(type) { for (const fn of [...(windowListeners.get(type) || [])]) fn({ type }); }
function fireDocument(type, extra = {}) {
  const event = { type, defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, ...extra };
  for (const fn of [...(documentListeners.get(type) || [])]) fn(event);
  return event;
}

// ===== Stubbed Tauri bridge (no download, no window) =====
const GEMMA = "gemma-4-E4B-it-Q4_K_M";
const QWEN = "qwen3-4b-instruct-Q4_K_M";
const MB = 1024 * 1024;
const modelContext = (modelId, installed = false) => ({
  selected_model: {
    model_id: modelId,
    display_name: modelId === GEMMA ? "Gemma 4 E4B Q4_K_M" : "Qwen3 4B Instruct Q4_K_M",
    quantization: "Q4_K_M",
    download_size_bytes: modelId === GEMMA ? 5_100_000_000 : 2_684_354_560,
    installed_size_estimate_bytes: modelId === GEMMA ? 5_100_000_000 : 2_684_354_560,
    installation_state: installed ? "installed" : "not_installed",
  },
  active_model: { model_id: modelId, display_name: "Gemma 4 E4B Q4_K_M" },
  install_target_dir: "\\\\?\\C:\\KotoneData\\models\\gemma",
  runtime_executable_path: "\\\\?\\C:\\KotoneData\\runtime\\llama-server.exe",
  model_file_path: "\\\\?\\C:\\KotoneData\\models\\gemma\\model.gguf",
});
let bridge;
function resetBridge() {
  bridge = {
    calls: [],
    unknownCommands: [],
    listeners: new Map(),
    settings: { close_to_tray: true, keep_awake_during_translation: true, developer_mode: false, ui_language: LANGUAGE, theme: "light" },
    settingsError: null,
    contextError: null,
    context: modelContext(GEMMA),
    runtimeLoaded: false,
    showControlCenterError: null,
    pendingStarts: [],
    clipboard: [],
  };
}
const calls = (command) => bridge.calls.filter((call) => call.command === command);
const commandOrder = () => bridge.calls.map((call) => call.command);
function invoke(command, args) {
  bridge.calls.push({ command, args });
  switch (command) {
    case "get_app_settings":
      return bridge.settingsError ? Promise.reject(bridge.settingsError) : Promise.resolve(structuredClone(bridge.settings));
    case "get_runtime_setup_model":
      return bridge.contextError ? Promise.reject(bridge.contextError) : Promise.resolve(structuredClone(bridge.context));
    case "get_model_runtime_status":
      return Promise.resolve({
        active_model: { model_id: GEMMA, display_name: "Gemma 4 E4B Q4_K_M" },
        loaded_state: bridge.runtimeLoaded ? "loaded" : "not_loaded",
        running_state: bridge.runtimeLoaded ? "running" : "not_running",
        health_state: bridge.runtimeLoaded ? "healthy" : "unknown",
        provider_state: bridge.runtimeLoaded ? "provider_ready" : "provider_not_ready",
      });
    case "start_runtime_setup": {
      let resolve;
      let reject;
      const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
      bridge.pendingStarts.push({ resolve, reject });
      return promise;
    }
    case "pause_runtime_setup":
    case "finish_runtime_setup":
      return Promise.resolve(null);
    case "show_control_center":
      return bridge.showControlCenterError ? Promise.reject(bridge.showControlCenterError) : Promise.resolve(null);
    default:
      bridge.unknownCommands.push(command);
      return Promise.reject(new Error(`No stub for ${command}`));
  }
}
const windowMethod = (name) => () => { bridge.calls.push({ command: `window.${name}` }); return Promise.resolve(); };
const fakeAppWindow = Object.fromEntries(["setIgnoreCursorEvents", "setFocusable", "setFocus", "show", "center", "hide", "minimize"].map((name) => [name, windowMethod(name)]));
const ignoreCursorArgs = [];
fakeAppWindow.setIgnoreCursorEvents = (value) => { ignoreCursorArgs.push(value); bridge.calls.push({ command: "window.setIgnoreCursorEvents" }); return Promise.resolve(); };
async function emit(eventName, payload) {
  for (const handler of bridge.listeners.get(eventName) || []) handler({ payload });
  await settle();
}
const settle = async () => { for (let i = 0; i < 6; i += 1) await new Promise((resolve) => setTimeout(resolve, 0)); };
const lastStart = () => bridge.pendingStarts.at(-1);

// ===== Globals the page uses =====
fakeWindow = {
  __TAURI__: {
    core: { invoke },
    window: { getCurrentWindow: () => fakeAppWindow },
    event: { listen: (name, handler) => { if (!bridge.listeners.has(name)) bridge.listeners.set(name, []); bridge.listeners.get(name).push(handler); return Promise.resolve(() => {}); } },
  },
  addEventListener(type, fn) { if (!windowListeners.has(type)) windowListeners.set(type, []); windowListeners.get(type).push(fn); },
  scrollTo() {},
  location: { pathname: "/setup.html" },
};
globalThis.window = fakeWindow;
globalThis.requestAnimationFrame = (fn) => setTimeout(fn, 0);
Object.defineProperty(globalThis, "navigator", { configurable: true, value: { clipboard: { writeText: (text) => { bridge.clipboard.push(text); return Promise.resolve(); } } } });
const originalError = console.error;
const originalWarn = console.warn;
console.error = (...parts) => errors.push(parts.map(String).join(" "));
console.warn = (...parts) => errors.push(`warn: ${parts.map(String).join(" ")}`);
process.on("unhandledRejection", (reason) => errors.push(`unhandledRejection: ${reason}`));

const { t, setUiLanguage } = await import(pathToFileURL(path.join(root, "src", "i18n.js")).href);
const tr = (key, params) => t(key, params);

let instance = 0;
async function boot({ before } = {}) {
  resetBridge();
  buildDocument();
  if (before) before();
  instance += 1;
  await import(`${pathToFileURL(path.join(root, "src", "setup.js")).href}?instance=${instance}`);
  fireWindow("DOMContentLoaded");
  await settle();
}
const click = async (element) => { element.dispatch("click"); await settle(); };
const shown = (element) => element.checkVisibility();
const textOf = (selector) => $(selector).textContent;
const visibleButtons = () => ["#setup-copy-btn", "#setup-cancel-btn", "#setup-retry-btn", "#setup-start-btn", "#setup-finish-btn"].filter((selector) => shown($(selector))).map((selector) => `${selector.slice(7, -4)}:${$(selector).textContent}`);
const buttonsAre = (expected) => JSON.stringify(visibleButtons()) === JSON.stringify(expected);
const poseFile = () => $("#setup-companion").descendants().find((node) => node.tagName === "IMG")?.getAttribute("src") || "";
const bubbleText = () => $("#setup-companion").descendants().find((node) => node.classes.has("cc-companion-bubble"))?.textContent || "";

// Every visible text and label of the window, with the element that shows it.
function visibleStrings() {
  const found = [];
  const walk = (node) => {
    if (node instanceof FakeText) {
      if (node.text.trim()) found.push({ text: node.text.trim(), owner: node.parentNode });
      return;
    }
    if (node.classes.has("hidden")) return;
    for (const attribute of ["aria-label", "aria-valuetext", "title", "alt"]) {
      const value = node.getAttribute(attribute);
      if (value) found.push({ text: value, owner: node, attribute });
    }
    node.children.forEach(walk);
  };
  walk(fakeDocument.body);
  return found;
}
const MODEL_NAMES = /Gemma 4 E4B(?: Q4_K_M)?|Qwen3 4B Instruct(?: Q4_K_M)?/g;
const SHARED_NAMES = /\b(?:AI|Kotone|[KMG]?B)\b/g;
const languageProblems = [];
function checkLanguage(where) {
  for (const { text, owner } of visibleStrings()) {
    if (englishMode) {
      if (THAI.test(text)) languageProblems.push(`${where}: "${text}" in #${owner.id || owner.tagName}`);
    } else if (/[A-Za-z]/.test(text.replace(MODEL_NAMES, "").replace(SHARED_NAMES, ""))) {
      languageProblems.push(`${where}: "${text}" in #${owner.id || owner.tagName}`);
    }
  }
}

// ===== Before the first paint: theme-boot.js reads the Control Center's saved copy =====
{
  buildDocument();
  const saved = { "kotone.theme": "dark", "kotone.uiLanguage": LANGUAGE };
  const bootScript = fs.readFileSync(path.join(root, "src", "theme-boot.js"), "utf8");
  new Function("localStorage", "document", "console", bootScript)({ getItem: (key) => saved[key] ?? null }, fakeDocument, console);
  check("theme-boot paints the saved theme and language before the settings load", fakeDocument.documentElement.dataset.theme === "dark" && fakeDocument.documentElement.getAttribute("lang") === LANGUAGE, `${fakeDocument.documentElement.dataset.theme} / ${fakeDocument.documentElement.getAttribute("lang")}`);
  check("The markup no longer locks the dark theme", !/data-theme=/.test(html) && /<script src="theme-boot.js"><\/script>/.test(html));
}

// ===== Main flow: ready, download, pause, resume, finish =====
await boot();
setUiLanguage(LANGUAGE);
const root_ = fakeDocument.documentElement;
check("The theme follows the saved setting", root_.dataset.theme === "light", root_.dataset.theme);
check("The language follows the saved setting", root_.getAttribute("lang") === LANGUAGE, root_.getAttribute("lang"));
check("The window is made clickable and shown at startup", JSON.stringify(ignoreCursorArgs) === "[false]" && ["window.setFocusable", "window.setFocus", "window.show", "window.center"].every((command) => calls(command).length === 1));
check("The plain model name is shown", textOf("#setup-model-name") === "Gemma 4 E4B", textOf("#setup-model-name"));
check("The download size is shown", textOf("#setup-model-size") === tr("aiSetup.model.size", { size: "4.7 GB" }) && shown($("#setup-model-size")), textOf("#setup-model-size"));
check("What Install will do is said plainly", textOf("#setup-model-plan") === tr("aiSetup.model.plan"), textOf("#setup-model-plan"));
check("Ready: the step text", textOf("#setup-stage") === tr("aiSetup.stage.ready") && $("#setup-stage").dataset.tone === "muted", textOf("#setup-stage"));
check("Ready: Cancel and Install only", buttonsAre([`cancel:${tr("dialogue.cancel")}`, `start:${tr("aiSetup.action.install")}`]), visibleButtons().join(","));
check("Ready: no progress bar and no numbers before anything runs", !shown($("#setup-progress")) && !shown($("#setup-size-row")) && !shown($("#setup-speed-row")) && !shown($("#setup-eta-row")) && !shown($("#setup-close-note")));
check("Ready: Kotone offers to install in her bubble", poseFile() === "assets/ui/kotone-model-installing.webp" && bubbleText() === tr("kotone.setupReady"), `${poseFile()} / ${bubbleText()}`);
check("Technical paths stay hidden outside developer mode", !shown($("#setup-technical-details")) && !shown($("#setup-error-technical")));
check("Nothing is installed before Install is pressed", calls("start_runtime_setup").length === 0);
checkLanguage("ready");

const escape = fireDocument("keydown", { key: "Escape" });
fireWindow("keydown");
await settle();
check("Esc on the ready window does nothing", !escape.defaultPrevented && calls("start_runtime_setup").length === 0 && calls("window.hide").length === 0 && calls("show_control_center").length === 0);

$("#setup-start-btn").focus();
await click($("#setup-start-btn"));
check("Install starts the setup for the selected model", calls("start_runtime_setup").length === 1 && calls("start_runtime_setup")[0].args?.modelId === GEMMA, JSON.stringify(calls("start_runtime_setup")));
const bar = $("#setup-progress");
const indeterminate = () => shown(bar) && bar.classList.contains("cc-progress-shell--indeterminate") && bar.getAttribute("aria-valuenow") === null && $("#setup-progress-bar").style.width === "" && !shown($("#setup-percent"));
check("Preparing: the step text and an indeterminate bar", textOf("#setup-stage") === tr("aiSetup.stage.preparing") && indeterminate() && bar.getAttribute("aria-valuetext") === tr("aiSetup.stage.preparing"), `${textOf("#setup-stage")} / ${bar.getAttribute("aria-valuetext")}`);
check("Preparing: Close and a Pause that waits for the download, with the note that closing keeps it running", buttonsAre([`cancel:${tr("dialogue.close")}`, `start:${tr("aiSetup.action.pause")}`]) && $("#setup-start-btn").disabled && $("#setup-start-btn").classList.contains("cc-btn-secondary") && shown($("#setup-close-note")) && textOf("#setup-close-note") === tr("aiSetup.progress.closeNote"), `${visibleButtons().join(",")} disabled=${$("#setup-start-btn").disabled}`);
check("Focus moves from the pressed Install button, now a waiting Pause, to the progress heading", fakeDocument.activeElement === $("#setup-progress-heading"), fakeDocument.activeElement?.id);
await click($("#setup-start-btn"));
check("A second press of Install (a double-click) sends no pause, starts nothing more and does not close the window", calls("pause_runtime_setup").length === 0 && calls("start_runtime_setup").length === 1 && calls("window.hide").length === 0 && calls("show_control_center").length === 0 && textOf("#setup-stage") === tr("aiSetup.stage.preparing"), `pause=${calls("pause_runtime_setup").length} start=${calls("start_runtime_setup").length}`);
check("Running: Kotone is preparing the AI", bubbleText() === tr("kotone.setupWorking") && poseFile() === "assets/ui/kotone-model-installing.webp");
checkLanguage("preparing");

await emit("runtime-setup-progress", { status: "downloading_server", progress: 0, message: "กำลังดาวน์โหลดเครื่องยนต์ AI (llama-server.exe)...", downloaded_bytes: null, total_bytes: null, speed_bps: null, eta_seconds: null });
check("AI engine download before byte counts: indeterminate", textOf("#setup-stage") === tr("aiSetup.stage.engineDownload") && indeterminate(), textOf("#setup-stage"));
check("A download offers Close and Pause, and Pause is a secondary button that can be pressed now", buttonsAre([`cancel:${tr("dialogue.close")}`, `start:${tr("aiSetup.action.pause")}`]) && !$("#setup-start-btn").disabled && $("#setup-start-btn").classList.contains("cc-btn-secondary") && !$("#setup-start-btn").classList.contains("cc-btn-primary"), visibleButtons().join(","));
checkLanguage("engine download starting");
check("The backend's own message is not shown", !visibleStrings().some(({ text }) => text.includes("llama-server.exe")));
await emit("runtime-setup-progress", { status: "downloading_server", progress: 25, message: "x", downloaded_bytes: 100 * MB, total_bytes: 400 * MB, speed_bps: 5 * MB, eta_seconds: 125 });
check("AI engine download: the percent from the backend", shown(bar) && !bar.classList.contains("cc-progress-shell--indeterminate") && bar.getAttribute("aria-valuenow") === "25" && $("#setup-progress-bar").style.width === "25%" && textOf("#setup-percent") === "25.0%", `${bar.getAttribute("aria-valuenow")} / ${$("#setup-progress-bar").style.width} / ${textOf("#setup-percent")}`);
check("AI engine download: the bar's text says the step and percent", bar.getAttribute("aria-valuetext") === tr("aiSetup.progress.value", { stage: tr("aiSetup.stage.engineDownload"), percent: "25.0" }), bar.getAttribute("aria-valuetext"));
check("AI engine download: bytes, speed and time left", textOf("#setup-size") === tr("aiSetup.progress.downloadedValue", { done: "100.0 MB", total: "400.0 MB" }) && textOf("#setup-speed") === tr("aiSetup.progress.speedValue", { speed: "5.0 MB" }) && textOf("#setup-eta") === tr("aiSetup.eta.minutes", { minutes: 2, seconds: 5 }) && shown($("#setup-size-row")) && shown($("#setup-speed-row")) && shown($("#setup-eta-row")), `${textOf("#setup-size")} / ${textOf("#setup-speed")} / ${textOf("#setup-eta")}`);
checkLanguage("engine download");
await emit("runtime-setup-progress", { status: "downloading_server", progress: 99, message: "SHA-256", downloaded_bytes: null, total_bytes: null, speed_bps: null, eta_seconds: null });
check("The file check after a download: its own step, indeterminate, nothing to pause", textOf("#setup-stage") === tr("aiSetup.stage.checking") && indeterminate() && !shown($("#setup-speed-row")) && !shown($("#setup-eta-row")) && textOf("#setup-status-text") === tr("aiSetup.detail.checking") && buttonsAre([`cancel:${tr("dialogue.close")}`]), `${textOf("#setup-stage")} / ${visibleButtons()}`);
checkLanguage("file check");
await emit("runtime-setup-progress", { status: "extracting_server", progress: 99.5, message: "x", downloaded_bytes: null, total_bytes: null, speed_bps: null, eta_seconds: null });
check("Installing the AI engine", textOf("#setup-stage") === tr("aiSetup.stage.engineInstall") && indeterminate() && !shown($("#setup-status-text")));
checkLanguage("engine install");
await emit("runtime-setup-progress", { status: "downloading_model", progress: 40, message: "x", downloaded_bytes: 2000 * MB, total_bytes: 5000 * MB, speed_bps: 10 * MB, eta_seconds: 27 });
check("Model download: step, percent and Pause again", textOf("#setup-stage") === tr("aiSetup.stage.modelDownload") && bar.getAttribute("aria-valuenow") === "40" && textOf("#setup-eta") === tr("aiSetup.eta.seconds", { seconds: 27 }) && buttonsAre([`cancel:${tr("dialogue.close")}`, `start:${tr("aiSetup.action.pause")}`]), `${textOf("#setup-stage")} / ${visibleButtons()}`);
checkLanguage("model download");

fireDocument("keydown", { key: "Escape" });
await settle();
check("Esc during a download neither pauses nor hides it", calls("pause_runtime_setup").length === 0 && calls("window.hide").length === 0 && calls("show_control_center").length === 0 && textOf("#setup-stage") === tr("aiSetup.stage.modelDownload"));

await click($("#setup-start-btn"));
check("Pause asks the backend to pause", calls("pause_runtime_setup").length === 1 && calls("start_runtime_setup").length === 1);
lastStart().reject("PAUSED");
await settle();
check("Paused: step text, Kotone's line and the plain explanation", textOf("#setup-stage") === tr("aiSetup.stage.paused") && $("#setup-stage").dataset.tone === "warning" && bubbleText() === tr("kotone.setupPaused") && poseFile() === "assets/ui/kotone-status-idle.webp" && textOf("#setup-status-text") === tr("aiSetup.detail.paused"), textOf("#setup-stage"));
check("Paused: Close and Resume", buttonsAre([`cancel:${tr("dialogue.close")}`, `start:${tr("aiSetup.action.resume")}`]) && $("#setup-start-btn").classList.contains("cc-btn-primary") && !shown($("#setup-close-note")), visibleButtons().join(","));
check("Paused: the downloaded amount stays, speed and time left go", shown($("#setup-size-row")) && textOf("#setup-size") === tr("aiSetup.progress.downloadedValue", { done: "2.0 GB", total: "4.9 GB" }) && !shown($("#setup-speed-row")) && !shown($("#setup-eta-row")) && bar.getAttribute("aria-valuenow") === "40" && !bar.classList.contains("cc-progress-shell--indeterminate"), textOf("#setup-size"));
checkLanguage("paused");
await emit("runtime-setup-progress", { status: "downloading_model", progress: 41, message: "late", downloaded_bytes: 2050 * MB, total_bytes: 5000 * MB, speed_bps: 10 * MB, eta_seconds: 20 });
check("A late progress event after the pause does not bring back a running download", textOf("#setup-stage") === tr("aiSetup.stage.paused") && bar.getAttribute("aria-valuenow") === "40" && buttonsAre([`cancel:${tr("dialogue.close")}`, `start:${tr("aiSetup.action.resume")}`]));

$("#setup-start-btn").focus();
await click($("#setup-start-btn"));
check("Resume starts the setup again for the same model",calls("start_runtime_setup").length === 2 && calls("start_runtime_setup")[1].args?.modelId === GEMMA);
await emit("runtime-setup-progress", { status: "files_verified", progress: 100, message: "ติดตั้งระบบ AI ท้องถิ่นสำหรับ Gemma เสร็จสิ้น!", downloaded_bytes: null, total_bytes: null, speed_bps: null, eta_seconds: null });
check("Files in place: still checking, never shown as finished", textOf("#setup-stage") === tr("aiSetup.stage.checking") && indeterminate() && !shown($("#setup-finish-btn")));
checkLanguage("files in place");
await emit("runtime-setup-progress", { status: "starting_server", progress: 99.95, message: "x", downloaded_bytes: null, total_bytes: null, speed_bps: null, eta_seconds: null });
check("Starting the AI", textOf("#setup-stage") === tr("aiSetup.stage.starting") && textOf("#setup-status-text") === tr("aiSetup.detail.starting") && indeterminate() && buttonsAre([`cancel:${tr("dialogue.close")}`]));
checkLanguage("starting");
const statusReadsBefore = calls("get_model_runtime_status").length;
bridge.runtimeLoaded = true;
await emit("runtime-setup-progress", { status: "completed", progress: 100, message: "Local AI server is ready for Gemma.", downloaded_bytes: null, total_bytes: null, speed_bps: null, eta_seconds: null });
lastStart().resolve(null);
await settle();
check("Done: step text, full bar and Kotone's line", textOf("#setup-stage") === tr("aiSetup.stage.done") && $("#setup-stage").dataset.tone === "success" && bar.getAttribute("aria-valuenow") === "100" && $("#setup-progress-bar").style.width === "100%" && bubbleText() === tr("kotone.setupDone") && poseFile() === "assets/ui/kotone-status-success.webp" && textOf("#setup-status-text") === tr("aiSetup.detail.done"), textOf("#setup-stage"));
check("Done: Finish only", buttonsAre([`finish:${tr("aiSetup.action.finish")}`]) && !shown($("#setup-close-note")), visibleButtons().join(","));
check("Done: focus moves from the hidden Pause button to Finish", fakeDocument.activeElement === $("#setup-finish-btn"), fakeDocument.activeElement?.id);
check("Done: the loaded model is read from the runtime again", calls("get_model_runtime_status").length === statusReadsBefore + 1 && textOf("#setup-current-model") === "Gemma 4 E4B Q4_K_M", textOf("#setup-current-model"));
checkLanguage("done");
const hidesBeforeFinish = calls("window.hide").length;
await click($("#setup-finish-btn"));
check("Finish calls finish_runtime_setup and does not hide the window itself", calls("finish_runtime_setup").length === 1 && calls("window.hide").length === hidesBeforeFinish);
check("start_runtime_setup ran only for Install and Resume", calls("start_runtime_setup").length === 2);

// ===== Closing while a download runs keeps it running =====
await boot();
await click($("#setup-start-btn"));
await emit("runtime-setup-progress", { status: "downloading_model", progress: 10, message: "x", downloaded_bytes: 500 * MB, total_bytes: 5000 * MB, speed_bps: 8 * MB, eta_seconds: 600 });
await click($("#setup-cancel-btn"));
const order = commandOrder().filter((command) => command === "show_control_center" || command === "window.hide");
check("Close calls show_control_center, then hides the window", JSON.stringify(order) === JSON.stringify(["show_control_center", "window.hide"]), order.join(","));
check("Closing during a download does not pause or stop it", calls("pause_runtime_setup").length === 0 && textOf("#setup-stage") === tr("aiSetup.stage.modelDownload") && shown($("#setup-close-note")));
await emit("runtime-setup-progress", { status: "downloading_model", progress: 12, message: "x", downloaded_bytes: 600 * MB, total_bytes: 5000 * MB, speed_bps: 8 * MB, eta_seconds: 550 });
check("The hidden window keeps following the download", $("#setup-progress").getAttribute("aria-valuenow") === "12");
// Another model chosen on the AI page while this download runs does not rename the running setup.
const runningModelSize = textOf("#setup-model-size");
await emit("runtime-setup-model-changed", modelContext(QWEN, true));
check("A running setup keeps showing the model it installs when another model is chosen", textOf("#setup-model-name") === "Gemma 4 E4B" && textOf("#setup-model-size") === runningModelSize && textOf("#setup-stage") === tr("aiSetup.stage.modelDownload"), `${textOf("#setup-model-name")} / ${textOf("#setup-model-size")}`);
bridge.showControlCenterError = "Control Center window is missing [CONTROL_CENTER_MISSING]";
await click($("#setup-cancel-btn"));
check("When the Control Center cannot be shown, the window stays and says so", calls("window.hide").length === 1 && shown($("#setup-notice")) && textOf("#setup-notice") === tr("aiSetup.returnFailed") && $("#setup-notice").getAttribute("role") === "alert", textOf("#setup-notice"));
checkLanguage("return failed");
bridge.showControlCenterError = null;
await click($("#setup-cancel-btn"));
check("A later close works and clears the notice", calls("window.hide").length === 2 && !shown($("#setup-notice")));

// ===== Ready window: Cancel returns to the Control Center without installing =====
await boot();
await click($("#setup-cancel-btn"));
check("Cancel on the ready window returns to the Control Center without installing", JSON.stringify(commandOrder().filter((command) => command === "show_control_center" || command === "window.hide")) === JSON.stringify(["show_control_center", "window.hide"]) && calls("start_runtime_setup").length === 0);

// ===== Every error explained plainly, then the developer details =====
const ERROR_SAMPLES = [
  ["Pause or finish the translation before changing the AI model. [AI_SOURCE_LOCKED_DURING_TRANSLATION]", "AI_SOURCE_LOCKED", "error.aiSourceLocked", "aiSetup.error.aiSourceLocked.advice"],
  ["Insufficient disk space: need 5 GB [DISK_SPACE]", "DISK_SPACE", "aiSetup.error.diskSpace.title", "aiSetup.error.diskSpace.advice"],
  ["operation timed out", "TIMEOUT", "aiSetup.error.timeout.title", "aiSetup.error.timeout.advice"],
  ["Download request failed: dns error", "NETWORK_OFFLINE", "aiSetup.error.network.title", "aiSetup.error.network.advice"],
  ["HTTP_404 file not found", "HTTP_404", "aiSetup.error.notFound.title", "aiSetup.error.notFound.advice"],
  ["Server returned HTTP 503", "HTTP_FAILURE", "aiSetup.error.server.title", "aiSetup.error.server.advice"],
  ["Download incomplete: 10 of 20 bytes", "INCOMPLETE_DOWNLOAD", "aiSetup.error.incomplete.title", "aiSetup.error.incomplete.advice"],
  ["Model checksum verification FAILED [CHECKSUM_MISMATCH]", "SHA256_MISMATCH", "aiSetup.error.checksum.title", "aiSetup.error.checksum.advice"],
  ["Failed to write model file", "FILE_WRITE_FAILED", "aiSetup.error.writeFailed.title", "aiSetup.error.writeFailed.advice"],
  ["The file is being used by another process", "FILE_LOCKED", "aiSetup.error.fileLocked.title", "aiSetup.error.fileLocked.advice"],
  ["llama-server failed to become ready", "LLAMA_SERVER_START_FAILED", "aiSetup.error.startFailed.title", "aiSetup.error.startFailed.advice"],
  ["Model verification failed", "MODEL_VERIFICATION_FAILED", "aiSetup.error.verifyFailed.title", "aiSetup.error.verifyFailed.advice"],
  ["Something unexpected happened", "SETUP_FAILED", "aiSetup.error.failed.title", "aiSetup.error.failed.advice"],
];
await boot();
let errorPresses = 0;
for (const [message, code, titleKey, adviceKey] of ERROR_SAMPLES) {
  const button = errorPresses === 0 ? $("#setup-start-btn") : $("#setup-retry-btn");
  button.focus();
  await click(button);
  errorPresses += 1;
  await emit("runtime-setup-progress", { status: "downloading_model", progress: 30, message: "x", downloaded_bytes: 300 * MB, total_bytes: 1000 * MB, speed_bps: 4 * MB, eta_seconds: 175 });
  lastStart().reject(message);
  await settle();
  const ok = shown($("#setup-error-card"))
    && textOf("#setup-error-title") === tr(titleKey)
    && textOf("#setup-error-advice") === tr(adviceKey)
    && textOf("#setup-stage") === tr("aiSetup.stage.problem")
    && $("#setup-stage").dataset.tone === "danger"
    && buttonsAre([`cancel:${tr("dialogue.close")}`, `retry:${tr("run.retry")}`])
    && !shown($("#setup-error-technical"))
    && bubbleText() === tr("kotone.setupProblem")
    && poseFile() === "assets/ui/kotone-status-error.webp"
    && !shown($("#setup-speed-row")) && !shown($("#setup-eta-row"))
    && $("#setup-error-code").textContent === code
    && !visibleStrings().some(({ text }) => text.includes(message) || text.includes(code));
  check(`Error ${code}: plain title and advice, Try again and Close, no raw text`, ok, `${textOf("#setup-error-title")} / ${textOf("#setup-error-advice")} / ${visibleButtons()}`);
  if (errorPresses > 1) check(`Error ${code}: focus moved from the hidden Try again button to the progress heading`, fakeDocument.activeElement === $("#setup-progress-heading"), fakeDocument.activeElement?.id);
  checkLanguage(`error ${code}`);
}
check("start_runtime_setup ran once per Install or Try again press", calls("start_runtime_setup").length === errorPresses, `${calls("start_runtime_setup").length} / ${errorPresses}`);
await click($("#setup-retry-btn"));
check("Try again hides the explanation while it runs", !shown($("#setup-error-card")) && textOf("#setup-stage") === tr("aiSetup.stage.preparing"));
lastStart().reject("Insufficient disk space [DISK_SPACE]");
await settle();
bridge.settings.developer_mode = true;
fireWindow("focus");
await settle();
check("Developer mode: the technical details and Copy show", shown($("#setup-error-technical")) && shown($("#setup-technical-details")) && buttonsAre([`copy:${tr("aiSetup.action.copyDetails")}`, `cancel:${tr("dialogue.close")}`, `retry:${tr("run.retry")}`]), visibleButtons().join(","));
check("Developer mode: the failed step, code and redacted detail", textOf("#setup-error-stage") === tr("aiSetup.stage.preparing") && textOf("#setup-error-code") === "DISK_SPACE" && textOf("#setup-error-detail") === "Category: DISK_SPACE\nStage: preparing\nDetail: Insufficient disk space [DISK_SPACE]", textOf("#setup-error-detail"));
check("Developer mode: install paths without the Windows verbatim prefix", textOf("#setup-install-target") === "C:\\KotoneData\\models\\gemma" && textOf("#setup-model-file-path") === "C:\\KotoneData\\models\\gemma\\model.gguf", textOf("#setup-install-target"));
await click($("#setup-copy-btn"));
check("Copy puts the technical details on the clipboard", bridge.clipboard.at(-1) === textOf("#setup-error-detail") && textOf("#setup-copy-btn") === tr("aiSetup.action.copied"), textOf("#setup-copy-btn"));
bridge.settings.developer_mode = false;
fireWindow("focus");
await settle();
check("Developer mode off again hides the details", !shown($("#setup-error-technical")) && !shown($("#setup-technical-details")) && !shown($("#setup-copy-btn")));
check("No error raw text reaches the plain view", !visibleStrings().some(({ text }) => /\[[A-Z_]+\]|Category:/.test(text)));

// ===== The model details cannot be read at startup =====
await boot({ before: () => { bridge.contextError = "Selected model is not in the catalog [MODEL_NOT_FOUND]"; } });
check("Unreadable model details: explained, nothing installed", shown($("#setup-error-card")) && textOf("#setup-model-name") === tr("aiSetup.model.unavailable") && calls("start_runtime_setup").length === 0 && buttonsAre([`cancel:${tr("dialogue.close")}`, `retry:${tr("run.retry")}`]), `${textOf("#setup-model-name")} / ${visibleButtons()}`);
checkLanguage("model unavailable");
bridge.contextError = null;
await click($("#setup-retry-btn"));
check("Try again reads the model details and starts the setup for that model", calls("get_runtime_setup_model").length === 2 && calls("start_runtime_setup").length === 1 && calls("start_runtime_setup")[0].args?.modelId === GEMMA && textOf("#setup-model-name") === "Gemma 4 E4B");

// ===== Another model chosen after a finished setup =====
await boot();
await click($("#setup-start-btn"));
await emit("runtime-setup-progress", { status: "completed", progress: 100, message: "x" });
const finishedStage = textOf("#setup-stage");
await emit("runtime-setup-model-changed", modelContext(GEMMA, true));
const sameModelStage = textOf("#setup-stage");
await emit("runtime-setup-model-changed", modelContext(QWEN, false));
check("A finished setup of one model never reads as done for another", finishedStage === tr("aiSetup.stage.done") && sameModelStage === finishedStage && textOf("#setup-stage") === tr("aiSetup.stage.ready") && shown($("#setup-start-btn")) && textOf("#setup-model-name") === "Qwen3 4B Instruct", `${finishedStage} / ${textOf("#setup-stage")}`);

// ===== Reopened for another model, language and theme changed in the Control Center =====
await boot();
const otherLanguage = englishMode ? "th" : "en";
bridge.settings = { ...bridge.settings, ui_language: otherLanguage, theme: "dark" };
bridge.context = modelContext(QWEN, true);
await emit("runtime-setup-model-changed", modelContext(QWEN, true));
setUiLanguage(otherLanguage);
check("Reopening for another model shows that model and what Install will do", textOf("#setup-model-name") === "Qwen3 4B Instruct" && textOf("#setup-model-plan") === tr("aiSetup.model.planInstalled") && textOf("#setup-model-size") === tr("aiSetup.model.size", { size: "2.5 GB" }), `${textOf("#setup-model-name")} / ${textOf("#setup-model-plan")}`);
check("Reopening reads the language and theme again", fakeDocument.documentElement.getAttribute("lang") === otherLanguage && fakeDocument.documentElement.dataset.theme === "dark");
const switched = visibleStrings();
check("Every visible text follows the new language", switched.length > 8 && switched.every(({ text }) => (otherLanguage === "en" ? !THAI.test(text) : !/[A-Za-z]/.test(text.replace(MODEL_NAMES, "").replace(SHARED_NAMES, "")))), switched.map(({ text }) => text).filter((text) => (otherLanguage === "en" ? THAI.test(text) : /[A-Za-z]/.test(text.replace(MODEL_NAMES, "").replace(SHARED_NAMES, "")))).join(" | "));
bridge.settings = { ...bridge.settings, ui_language: LANGUAGE, theme: "system" };
fireWindow("focus");
await settle();
setUiLanguage(LANGUAGE);
check("Follow Windows removes the forced theme", fakeDocument.documentElement.dataset.theme === undefined && fakeDocument.documentElement.getAttribute("data-theme") === null);
check("Switching back restores the texts", textOf("#setup-stage") === tr("aiSetup.stage.ready") && textOf("#setup-start-btn") === tr("aiSetup.action.install"));
checkLanguage("switched back");

// ===== Settings cannot be read: the saved appearance stays and setup still works =====
await boot({ before: () => {
  bridge.settingsError = "database is busy [PROFILE_DB_BUSY]";
  fakeDocument.documentElement.setAttribute("lang", LANGUAGE);
} });
check("Unreadable settings keep the boot language and the setup usable", fakeDocument.documentElement.getAttribute("lang") === LANGUAGE && textOf("#setup-stage") === tr("aiSetup.stage.ready") && shown($("#setup-start-btn")) && errors.some((line) => line.startsWith("warn: [Kotone] Setup window settings could not be read")));

// ===== A pause the backend reports as an event keeps the downloaded numbers =====
await boot();
await click($("#setup-start-btn"));
await emit("runtime-setup-progress", { status: "downloading_model", progress: 30, message: "x", downloaded_bytes: 1500 * MB, total_bytes: 5000 * MB, speed_bps: 10 * MB, eta_seconds: 350 });
await emit("runtime-setup-progress", { status: "paused", progress: 30, message: "x", downloaded_bytes: null, total_bytes: null, speed_bps: null, eta_seconds: null });
check("A paused event keeps the percent and the downloaded amount", textOf("#setup-stage") === tr("aiSetup.stage.paused") && $("#setup-progress").getAttribute("aria-valuenow") === "30" && shown($("#setup-size-row")) && !shown($("#setup-speed-row")) && !shown($("#setup-eta-row")), `${$("#setup-progress").getAttribute("aria-valuenow")} / ${textOf("#setup-stage")}`);

// ===== The same flows in the other language =====
if (!englishMode) {
  const english = spawnSync(process.execPath, [fileURLToPath(import.meta.url), root, "--english"], { encoding: "utf8" });
  for (const line of english.stdout.trim().split(/\r?\n/).filter((item) => /^(PASS|FAIL) /.test(item))) {
    const ok = line.startsWith("PASS ");
    const [name, detail = ""] = line.slice(5).split(" :: ");
    checks.push({ name, ok, detail });
  }
  check("The English run passed", english.status === 0, english.stderr.slice(0, 400));
}

console.error = originalError;
console.warn = originalWarn;
check(englishMode ? "No Thai is shown in English" : "No English is shown in Thai outside model names and sizes", languageProblems.length === 0, languageProblems.slice(0, 8).join(" || "));
check("Every backend command used has a stub", bridge.unknownCommands.length === 0, bridge.unknownCommands.join(","));
check("No inline style attribute is ever written", styleWrites.length === 0, styleWrites.join(" | "));
const problems = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection|TypeError|Missing UI text/.test(line));
check("No reference errors, missing text or unhandled rejections", problems.length === 0, problems.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
