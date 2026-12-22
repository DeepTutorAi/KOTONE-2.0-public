// Drives src/control-center.js as a real ES module with a stubbed DOM and Tauri bridge to check the
// spoken progress on the Game page and in the Library: a new phase is spoken at once, the same
// phase with new numbers at most once per PROGRESS_ANNOUNCE_INTERVAL_MS, while the visible text
// follows every event; the bar shimmers only while work runs.
// Usage: node d6-a11y-scenarios.mjs <repoRoot>
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = process.argv[2] || fileURLToPath(new URL("../..", import.meta.url));
const errors = [];
const checks = [];
const check = (name, ok, detail = "") => checks.push({ name, ok: Boolean(ok), detail: String(detail) });

class FakeClassList {
  constructor() { this.values = new Set(); }
  add(...n) { n.forEach((x) => this.values.add(x)); }
  remove(...n) { n.forEach((x) => this.values.delete(x)); }
  toggle(n, force) { const on = force === undefined ? !this.values.has(n) : Boolean(force); if (on) this.values.add(n); else this.values.delete(n); return on; }
  contains(n) { return this.values.has(n); }
}

const created = [];
class FakeElement {
  constructor(selector) {
    this.selector = selector;
    this.dataset = {};
    this.style = {};
    this.children = [];
    this.classList = new FakeClassList();
    this.attributes = new Map();
    this.listeners = new Map();
    this.text = "";
    this.value = "";
    this.checked = false;
    this.disabled = false;
    this.title = "";
    created.push(this);
  }
  set className(value) { this.classList = new FakeClassList(); String(value).split(/\s+/).filter(Boolean).forEach((name) => this.classList.add(name)); }
  get className() { return [...this.classList.values].join(" "); }
  get textContent() { return this.text; }
  set textContent(value) { this.text = String(value ?? ""); }
  get innerHTML() { return this.text; }
  set innerHTML(value) { this.text = String(value ?? ""); }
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
  // The setup checklist's delegated click looks for the button that was pressed.
  closest(selector) { return selector === "button[data-setup-action]" && this.dataset.setupAction ? this : null; }
  contains() { return false; }
  focus() { globalThis.document.activeElement = this; }
  blur() {}
  select() {}
  scrollIntoView() {}
  showModal() { this.open = true; }
  close() { this.open = false; }
  get options() { return this.children; }
  get firstChild() { return this.children[0] || null; }
}

const elements = new Map();
const navPages = ["library", "game", "model", "settings", "chat-test", "cloud-chat-test"];
const navButtons = navPages.map((page) => { const b = new FakeElement(`nav:${page}`); b.dataset.page = page; return b; });
const pages = navPages.map((page) => { const p = new FakeElement(`page:${page}`); p.id = `page-${page}`; return p; });
const docListeners = new Map();
const el = (sel) => { if (!elements.has(sel)) elements.set(sel, new FakeElement(sel)); return elements.get(sel); };
// The developer mode switch in Settings and the Game page's developer-only area, as in the HTML.
const developerToggle = el("#setting-developer-mode");
developerToggle.type = "checkbox";
developerToggle.dataset.appSetting = "developer_mode";
const developerArea = el("#translation-developer");
developerArea.classList.add("hidden");
globalThis.document = {
  querySelector: el,
  querySelectorAll(sel) {
    if (sel === ".cc-nav-btn") return navButtons;
    if (sel === ".cc-page") return pages;
    if (sel === "[data-app-setting]") return [developerToggle];
    if (sel === "[data-developer-only]") return [developerArea];
    return [];
  },
  getElementById(id) { return el(`#${id}`); },
  createElement(tag) { return new FakeElement(tag); },
  createTextNode(text) { return { textContent: text }; },
  createDocumentFragment() { return new FakeElement("fragment"); },
  addEventListener(type, fn) { if (!docListeners.has(type)) docListeners.set(type, []); docListeners.get(type).push(fn); },
  activeElement: null,
  body: new FakeElement("body"),
  documentElement: { lang: "th", dataset: {} },
};

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const profile = (id, name) => ({
  profile_id: id,
  display_name: name,
  canonical_installation_path: `\\\\?\\C:\\Games\\${name}`,
  canonical_executable_path: `C:\\Games\\${name}\\Game.exe`,
  executable_filename: "Game.exe",
  engine: "renpy",
  safety_classification: "safe_offline",
  capability_static_patch: "candidate",
  capability_game_bridge: "manual_review",
  capability_overlay: "recommended_fallback",
  preferred_delivery_mode: "static_patch",
  installation_status: "available",
  source_language_override: null,
  user_notes: null,
  last_seen_at: "2026-11-15T00:00:00Z",
  revision: 1,
  warnings: [],
});
// Alpha and Delta are fully translated, Beta holds an earlier translation in its folder, and
// Gamma has no translation yet.
const gameA = profile("gp_a", "Game Alpha");
const gameB = profile("gp_b", "Game Beta");
const gameC = profile("gp_c", "Game Gamma");
const gameD = profile("gp_d", "Game Delta");
const job = (profileId, jobId) => ({ job_id: jobId, profile_id: profileId, job_state: "ready_for_translation", patch_build_state: "artifact_ready" });
const jobsByProfile = { gp_a: [job("gp_a", "job_a1")], gp_b: [job("gp_b", "job_b2")], gp_c: [], gp_d: [job("gp_d", "job_d1")] };
const missingMarker = (profileId) => ({ profile_id: profileId, marker_path: "kotone-marker.json", state: "missing", blockers: [], marker: null });
const installedMarker = (profileId, jobId) => ({
  profile_id: profileId,
  marker_path: "kotone-marker.json",
  state: "current",
  blockers: [],
  marker: { profile_id: profileId, job_id: jobId, operation_status: "applied", target_language: "th" },
});
const markers = { gp_b: installedMarker("gp_b", "job_b1") };
const lastResults = {};
let activeInstall = null;
let aiInstalled = true;
let developerMode = false;

const activeModel = { model_id: "gemma-4-E4B-it-Q4_K_M", display_name: "Gemma 4 E4B", provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp", source: "default", fallback_reason: null };
const k4Status = () => ({
  overall_status: "implemented_unverified",
  backend_status: "backend_tested",
  real_ai_model_runtime: "not_proven",
  real_game_e2e: "not_proven",
  real_game_write: "not_performed",
  model_runtime_gate: {
    status: "blocked",
    target_language: "th",
    active_model: activeModel,
    runtime_status: {
      active_model: activeModel, provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp",
      installed_state: aiInstalled ? "installed" : "not_installed", active_state: "active", loaded_state: "not_loaded", running_state: "not_running",
      health_state: "unknown", provider_state: "provider_not_ready", status_detail: "Runtime is not running.",
      diagnostics: { installation_state: aiInstalled ? "installed" : "not_installed", active_model_verified_for_provider: true, owned_server_running: false, owned_server_identity_present: false, owned_server_model_matches_active: false, health_probe_attempted: false },
    },
    generation_admission: {
      decision: "denied_runtime_not_loaded", admitted: false, active_model: activeModel, provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp",
      loaded_state: "not_loaded", running_state: "not_running", health_state: "unknown", provider_state: "provider_not_ready", generation_in_flight: false, status_detail: "No local runtime is loaded.",
    },
    supported_target_languages: ["th"], context_window_tokens: 8192, min_recommended_context_for_vn: 4096, limitations: [], reasons: [],
  },
  stages: [],
  operations: [],
  blockers: [],
});
const settings = () => ({ close_to_tray: true, keep_awake_during_translation: true, developer_mode: developerMode, ui_language: "th", theme: "system" });

const tauriListeners = new Map();
const invokeCalls = [];
let activeGeneration = null;
let generationCall = null;
let installCall = null;
const responses = {
  get_runtime_readiness: () => ({ runtime_state: "stopped", model_state: "not_loaded", api_health: "unknown", health_ok: false, status_detail: "Runtime stopped" }),
  get_active_ai_source: () => ({ source_kind: "local", model_id: activeModel.model_id, display_name: activeModel.display_name }),
  get_active_k4_generation: () => activeGeneration,
  list_game_profiles: () => [gameA, gameB, gameC, gameD],
  get_game_profile_patch_marker_status: ({ profileId }) => markers[profileId] || missingMarker(profileId),
  get_k4_static_pipeline_status: () => k4Status(),
  list_translation_jobs: ({ profileId } = {}) => jobsByProfile[profileId] || [],
  get_translation_job_progress: ({ jobId }) => ({ job_id: jobId, total_unit_count: 40, completed_unit_count: 40, accepted_unit_count: 40, failed_unit_count: 0, review_unit_count: 0 }),
  get_k4_static_patch_artifact_status: ({ jobId }) => ({ job: { ...job("gp_x", jobId) }, artifact_ready: true, artifact_root: `C:\\Kotone\\artifacts\\${jobId}`, manifest_path: `C:\\Kotone\\artifacts\\${jobId}\\manifest.json`, manifest: null, blockers: [] }),
  list_character_metadata: () => [],
  refresh_character_metadata_from_profile: () => [],
  get_app_settings: () => settings(),
  set_app_settings: ({ update }) => { if ("developerMode" in update) developerMode = Boolean(update.developerMode); return settings(); },
  list_configured_cloud_providers: () => [],
  list_game_covers: () => [],
  ensure_game_cover: ({ profileId }) => ({ profile_id: profileId, file_path: null, source: "none_found", updated_at: "2026-11-15 10:00:00" }),
  generate_k4_static_patch_artifact: () => { generationCall = deferred(); return generationCall.promise; },
  control_k4_static_generation: ({ jobId, action }) => ({ job_id: jobId, action, was_active: true, status: "stop_requested", message: "Pause requested." }),
  get_game_setup_facts: ({ profileId }) => ({ profile_id: profileId, characters_analyzed_at: "2026-11-15 10:00:00", character_review: "reviewed" }),
  get_k4_translation_install_status: ({ profileId } = {}) => ({ active: activeInstall, last_result: profileId ? lastResults[profileId] || null : null }),
  run_k4_translation_install: () => { installCall = deferred(); return installCall.promise; },
  launch_game_profile: () => null,
  set_runtime_setup_model: ({ modelId }) => ({ selected_model: { model_id: modelId } }),
  open_runtime_setup_window: () => null,
};
globalThis.window = {
  __TAURI__: {
    core: {
      invoke: async (cmd, payload = {}) => {
        invokeCalls.push({ cmd, payload });
        if (cmd in responses) return responses[cmd](payload);
        throw new Error(`stub: ${cmd} not implemented`);
      },
      convertFileSrc: (p) => `http://asset.localhost/${encodeURIComponent(p)}`,
    },
    window: { getCurrentWindow: () => ({}) },
    event: { listen: async (name, fn) => { tauriListeners.set(name, fn); return () => {}; } },
    app: { getVersion: async () => "0.1.5" },
  },
  addEventListener(type, fn) { if (!this.handlers.has(type)) this.handlers.set(type, []); this.handlers.get(type).push(fn); },
  handlers: new Map(),
};
globalThis.localStorage = { m: new Map(), getItem(k) { return this.m.has(k) ? this.m.get(k) : null; }, setItem(k, v) { this.m.set(k, String(v)); } };
Object.defineProperty(globalThis, "navigator", { value: { clipboard: { writeText: async () => {} } }, configurable: true });
globalThis.alert = () => {};
globalThis.confirm = () => { throw new Error("window.confirm must not be used"); };
globalThis.requestAnimationFrame = (cb) => cb();
globalThis.setInterval = () => 1;
globalThis.clearInterval = () => {};
console.error = (...a) => { errors.push(a.map(String).join(" ")); };
console.warn = () => {};
console.log = () => {};
console.info = () => {};
process.on("unhandledRejection", (e) => { errors.push(`unhandledRejection: ${e?.stack || e}`); });

const settle = async () => { for (let i = 0; i < 40; i += 1) await new Promise((r) => setImmediate(r)); };
const click = async (element) => { for (const fn of element.listeners.get("click") || []) fn({ target: element, preventDefault() {} }); await settle(); };
const calls = (cmd) => invokeCalls.filter((c) => c.cmd === cmd);
const activePage = () => pages.find((page) => page.classList.contains("active"))?.id;
const cardElement = (game, action) => [...created].reverse().find((item) => item.dataset.action === action && item.dataset.profileId === game.profile_id);
const cardRoot = (game) => el("#game-library-list").children.find((item) => item.dataset.profileId === game.profile_id);
const descendants = (node) => [node, ...node.children.flatMap((child) => (child instanceof FakeElement ? descendants(child) : []))];
const inCard = (game, className) => descendants(cardRoot(game)).find((node) => node.classList?.contains(className));
const openLibrary = async () => click(navButtons.find((b) => b.dataset.page === "library"));
const emit = async (event, payload) => { tauriListeners.get(event)({ payload }); await settle(); };
const emitInstallStep = (profileId, mode, step, status) => emit("k4-translation-install-progress", { profile_id: profileId, mode, step, status, code: null });
const emitGeneration = (payload) => emit("k4-generation-progress", payload);
const toastTexts = () => el("#toast-region").children.map((toast) => toast.children[0]?.textContent);

const dialogue = el("#kotone-dialogue");
let dialoguesShown = 0;
dialogue.showModal = function showModal() { this.open = true; dialoguesShown += 1; };
const dialogueChoices = () => el("#kotone-dialogue-choices").children;
const dialogueChoice = (id) => dialogueChoices().find((button) => button.dataset.choice === id);
const answerDialogue = async (id) => {
  const button = dialogueChoice(id);
  if (!dialogue.open || !button) throw new Error(`No open dialogue with the choice "${id}"`);
  await click(button);
};

const primary = el("#btn-k4-primary");
const headline = el("#k4-run-state");
const bar = el("#k4-run-progress-shell");
const stepRows = () => el("#install-steps").children.map((row) => [row.dataset.status, row.getAttribute("aria-current")]);
const companionBubble = () => el("#translation-companion").children[1]?.textContent;
const companionImage = () => el("#translation-companion").children[0]?.children[0]?.src;
const result = (profileId, mode, code, extra = {}) => ({
  profile_id: profileId,
  mode,
  code,
  succeeded: code === "INSTALL_DONE" || code === "REMOVE_DONE",
  game_folder: code === "REMOVE_DONE" ? "original" : "translated",
  failed_step: null,
  job_id: null,
  detail: null,
  ...extra,
});

const { t } = await import(pathToFileURL(path.join(root, "src", "i18n.js")).href);
const { kotonePoseSource } = await import(pathToFileURL(path.join(root, "src", "control-center", "kotone-companion.js")).href);
await import(pathToFileURL(path.join(root, "src", "control-center.js")).href);
for (const fn of window.handlers.get("DOMContentLoaded") || []) await fn();
await settle();
await openLibrary();

const { PROGRESS_ANNOUNCE_INTERVAL_MS } = await import(pathToFileURL(path.join(root, "src", "control-center", "live-announcer.js")).href);
const primaryOf = (game) => cardElement(game, "primary");
const spoken = () => el("#k4-run-announcer").textContent;
const libraryBubble = () => el("#library-companion").children[1]?.textContent;
const librarySpoken = () => el("#library-companion").children[2]?.textContent;
let now = Date.now();
Date.now = () => now;
const running = (completed) => {
  activeGeneration = { profile_id: "gp_c", job_id: "job_c1", game_name: "Game Gamma", completed, total: 40, status: "running" };
  return emitGeneration({ profile_id: "gp_c", job_id: "job_c1", status: "running", checkpoint: "unit_completed", requested_unit_count: 40, completed_unit_count: completed });
};

// Opening a game does not read out its state; starting the translation is spoken at once.
await click(cardElement(gameC, "open"));
check("Opening the Game page reads nothing out", activePage() === "page-game" && spoken() === "", `${activePage()} / "${spoken()}"`);
await click(primary);
check("Start is spoken as the new phase", calls("generate_k4_static_patch_artifact").length === 1 && spoken() === t("progress.phase.preparingAi"), `"${spoken()}"`);
check("The bar shimmers while the AI starts", bar.classList.contains("cc-progress-shell--running"), bar.className);

// Lines counted: the first count is a new phase; later counts show at once but are spoken only
// after the interval.
now += 1000;
await running(1);
check("The first counted line is spoken", spoken() === t("progress.phase.translating", { completed: 1, total: 40 }), `"${spoken()}"`);
now += 1000;
await running(2);
now += 1000;
await running(3);
check("The visible phase follows every line", el("#k4-run-step").textContent === t("progress.phase.translating", { completed: 3, total: 40 }), el("#k4-run-step").textContent);
check("Line counts within the interval are not spoken", spoken() === t("progress.phase.translating", { completed: 1, total: 40 }), `"${spoken()}"`);
check("The running bar shimmers", bar.classList.contains("cc-progress-shell--running") && !bar.classList.contains("cc-progress-shell--indeterminate"), bar.className);
now += PROGRESS_ANNOUNCE_INTERVAL_MS;
await running(10);
check("A count after the interval is spoken", spoken() === t("progress.phase.translating", { completed: 10, total: 40 }), `"${spoken()}"`);

// The Library companion names the percent; it too is spoken at most once per interval.
await openLibrary();
const libraryLine = (percent) => t("kotone.libraryTranslating", { name: "Game Gamma", percent });
check("The Library companion shows the running translation", libraryBubble() === libraryLine(25), libraryBubble());
const spokenBefore = librarySpoken();
now += 1000;
await running(12);
check("The Library bubble shows the new percent at once", libraryBubble() === libraryLine(30), libraryBubble());
check("A percent a second later is not spoken in the Library", librarySpoken() === spokenBefore, `"${librarySpoken()}"`);
now += PROGRESS_ANNOUNCE_INTERVAL_MS;
await running(16);
check("The Library percent is spoken again after the interval", librarySpoken() === libraryLine(40), `"${librarySpoken()}"`);

// Pausing is a new phase: spoken at once, and the bar stops shimmering.
await click(cardElement(gameC, "open"));
now += 1000;
activeGeneration = null;
await emitGeneration({ profile_id: "gp_c", job_id: "job_c1", status: "paused", checkpoint: "translation_paused", requested_unit_count: 40, completed_unit_count: 16, accepted_unit_count: 16 });
generationCall.reject("Translation stopped before every line was translated [K4_GENERATION_STOPPED]");
await settle();
// The view speaks its phase, or its headline when it has none.
const shownState = () => el("#k4-run-step").textContent || headline.textContent;
check("A stop is spoken at once as the new state", spoken() !== "" && spoken() === shownState() && spoken() !== t("progress.phase.translating", { completed: 16, total: 40 }), `"${spoken()}" / "${shownState()}"`);
check("A paused bar does not shimmer", !bar.classList.contains("cc-progress-shell--running"), bar.className);

// The hidden spoken copies are emptied once read, so a screen reader's browse mode finds neither a
// second copy of the visible text nor a line in an older language after a switch.
const { SPOKEN_TEXT_CLEAR_MS } = await import(pathToFileURL(path.join(root, "src", "control-center", "live-announcer.js")).href);
const spokenBeforeClear = [spoken(), librarySpoken()];
await new Promise((resolve) => { setTimeout(resolve, SPOKEN_TEXT_CLEAR_MS + 100); });
check("The spoken copies are emptied after they were read", spokenBeforeClear.every(Boolean) && spoken() === "" && librarySpoken() === "", `${JSON.stringify(spokenBeforeClear)} -> "${spoken()}" / "${librarySpoken()}"`);

const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection|TypeError|Kotone dialogue/.test(line));
check("No reference errors or unhandled rejections", referenceErrors.length === 0, referenceErrors.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
