// Drives src/control-center.js as a real ES module with a stubbed DOM and Tauri bridge to check
// the D3/D4 review fixes: removing a game whose translation is installed, the current revision
// on removal, a half-changed game folder without a stored result, plain Start refusals and line
// failures, keyboard focus and Esc, the install step's recovery, Try again after an update that
// stopped partway, a reattached install that finishes without step events, the local AI step's
// wait and reasons, Kotone's waiting line, risk names, untranslatable engines, the queued
// character analysis and the job list. With --fresh it starts a window while a translation's
// local AI starts and the model gate cannot be read.
// Usage: node d34-fix-scenarios.mjs <repoRoot> [--fresh]
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = process.argv[2] || fileURLToPath(new URL("../..", import.meta.url));
const freshMode = process.argv.includes("--fresh");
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
const styleWrites = [];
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
    this.scrollTop = 0;
    this.isConnected = true;
    this.pageTitles = [];
    created.push(this);
  }
  set className(value) { this.classList = new FakeClassList(); String(value).split(/\s+/).filter(Boolean).forEach((name) => this.classList.add(name)); }
  get className() { return [...this.classList.values].join(" "); }
  get textContent() { return this.text; }
  set textContent(value) { this.text = String(value ?? ""); }
  get innerHTML() { return this.text; }
  set innerHTML(value) { if (/style\s*=/.test(String(value))) styleWrites.push(`${this.selector}: ${value}`); this.text = String(value ?? ""); }
  addEventListener(type, fn) { if (!this.listeners.has(type)) this.listeners.set(type, []); this.listeners.get(type).push(fn); }
  removeEventListener() {}
  setAttribute(n, v) { if (n === "style") styleWrites.push(`${this.selector}: ${v}`); this.attributes.set(n, String(v)); }
  getAttribute(n) { return this.attributes.has(n) ? this.attributes.get(n) : null; }
  removeAttribute(n) { this.attributes.delete(n); }
  appendChild(c) { this.children.push(c); return c; }
  append(...c) { this.children.push(...c); }
  prepend(...c) { this.children.unshift(...c); }
  replaceChildren(...c) { this.children = [...c]; }
  insertBefore(c) { this.children.push(c); return c; }
  remove() {}
  querySelector() { return null; }
  querySelectorAll(sel) { return sel === ".cc-page-title" ? this.pageTitles : []; }
  // The setup checklist's delegated click looks for the button that was pressed.
  closest(selector) { return selector === "button[data-setup-action]" && this.dataset.setupAction ? this : null; }
  contains(node) { return Boolean(node) && node.page === this.id; }
  // As in a browser, an element inside a hidden container is not visible.
  checkVisibility() { return !this.classList.contains("hidden") && (!this.container || this.container.checkVisibility()); }
  // A focused control that turns hidden or disabled keeps focus until the browser moves it.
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
const el = (sel) => {
  if (!elements.has(sel)) {
    const element = new FakeElement(sel);
    if (/^#[\w-]+$/.test(sel)) element.id = sel.slice(1);
    elements.set(sel, element);
  }
  return elements.get(sel);
};
// The developer mode switch in Settings, as in the HTML.
const developerToggle = el("#setting-developer-mode");
developerToggle.type = "checkbox";
developerToggle.dataset.appSetting = "developer_mode";
el("#translation-developer").setAttribute("data-developer-only", "");
el("#translation-developer").classList.add("hidden");
globalThis.document = {
  querySelector: el,
  querySelectorAll(sel) {
    if (sel === ".cc-nav-btn") return navButtons;
    if (sel === ".cc-page") return pages;
    if (sel === "[data-app-setting]") return [developerToggle];
    if (sel === "[data-developer-only]") return created.filter((node) => node.getAttribute("data-developer-only") !== null);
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
pages[0].classList.add("active");
const pageByName = (name) => pages.find((page) => page.id === `page-${name}`);
for (const [name, titleSelector] of [["library", "#library-title"], ["game", "#game-title"]]) {
  const title = el(titleSelector);
  title.page = `page-${name}`;
  pageByName(name).pageTitles = [title];
}
// The wizard sits outside the pages and the rail (.cc-layout); each is hidden while the other shows.
const wizardRoot = el("#add-game-wizard");
wizardRoot.classList.add("hidden");
const layout = el(".cc-layout");
for (const selector of ["#wizard-step-title", "#btn-wizard-next", "#btn-wizard-back", "#btn-wizard-finish", "#btn-wizard-ai-check", "#btn-wizard-ai-setup"]) el(selector).container = wizardRoot;
for (const selector of ["#translation-title", "#btn-k4-primary", "#btn-game-uninstall", "#btn-translate-rest"]) el(selector).container = layout;

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const makeProfile = (id, name, extra = {}) => ({
  profile_id: id,
  display_name: name,
  canonical_installation_path: `C:\\Games\\${name}`,
  canonical_executable_path: `C:\\Games\\${name}\\Game.exe`,
  executable_filename: "Game.exe",
  engine: "renpy",
  safety_classification: "safe_offline",
  capability_static_patch: "candidate",
  capability_game_bridge: "manual_review",
  capability_overlay: "available",
  preferred_delivery_mode: "auto",
  installation_status: "available",
  source_language_override: null,
  user_notes: null,
  last_seen_at: "2026-11-15T00:00:00Z",
  revision: 1,
  warnings: [],
  ...extra,
});

// Backend state. Installed Game holds its own verified translation; Translated Game is fully
// translated with nothing installed; Update Game holds an earlier translation; Half Game's record
// says its translation is in the folder but the files no longer match; Fresh Game and Plain Game
// have no translation yet; Character Game was never analyzed.
let profiles = [
  makeProfile("gp_inst", "Installed Game"),
  makeProfile("gp_tr", "Translated Game"),
  makeProfile("gp_upd", "Update Game"),
  makeProfile("gp_half", "Half Game"),
  makeProfile("gp_new", "Fresh Game"),
  makeProfile("gp_plain", "Plain Game"),
  makeProfile("gp_chars", "Character Game"),
];
const job = (profileId, jobId) => ({ job_id: jobId, profile_id: profileId, job_state: "ready_for_translation", patch_build_state: "not_started", updated_at: "2026-11-15 10:00:00" });
const jobs = { gp_inst: [job("gp_inst", "job_i")], gp_tr: [job("gp_tr", "job_t")], gp_upd: [job("gp_upd", "job_u2")], gp_half: [job("gp_half", "job_h")] };
const progressFor = (jobId, completed = 40, failed = 0) => ({ job_id: jobId, total_unit_count: 40, completed_unit_count: completed, accepted_unit_count: completed - failed, failed_unit_count: failed, review_unit_count: 0 });
const marker = (profileId, jobId, { state = "current", operationStatus = "verified" } = {}) => ({
  profile_id: profileId,
  marker_path: "kotone-marker.json",
  state,
  blockers: state === "current" ? [] : [{ code: "file_hash_mismatch", reason: "A patched file does not match." }],
  marker: { profile_id: profileId, job_id: jobId, operation_status: operationStatus, target_language: "th" },
});
const missingMarker = (profileId) => ({ profile_id: profileId, marker_path: "kotone-marker.json", state: "missing", blockers: [], marker: null });
const markers = {
  gp_inst: marker("gp_inst", "job_i"),
  gp_upd: marker("gp_upd", "job_u1"),
  gp_half: marker("gp_half", "job_h", { state: "stale", operationStatus: "applied" }),
};
const setupFacts = {
  gp_new: { characters_analyzed_at: "2026-11-15 09:00:00", character_review: "reviewed" },
  gp_plain: { characters_analyzed_at: "2026-11-15 09:00:00", character_review: "reviewed" },
  gp_chars: { characters_analyzed_at: null, character_review: null },
};
const charactersByProfile = {};
const lastResults = {};
let aiInstalled = true;
let gateFails = freshMode;
let activeGeneration = null;
let startingGeneration = freshMode ? { profile_id: "gp_new", job_id: "", game_name: "Fresh Game", completed: 0, total: 0, status: "starting" } : null;
let activeInstall = null;
let generationCall = null;
let installCall = null;
let developerMode = false;
let heldCharacterList = null;
let analysisReport = null;
const analysisCalls = [];

const activeModel = { model_id: "gemma-4-E4B-it-Q4_K_M", display_name: "Gemma 4 E4B", provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp", source: "default", fallback_reason: null };
const k4Status = () => ({
  overall_status: "implemented_unverified", backend_status: "backend_tested", real_ai_model_runtime: "not_proven", real_game_e2e: "not_proven", real_game_write: "not_performed",
  model_runtime_gate: {
    status: "blocked", target_language: "th", active_model: activeModel,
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
  stages: [], operations: [], blockers: [],
});
const characterRow = (profileId, speaker) => ({ profile_id: profileId, speaker_name: speaker, display_name_th: null, gender: "female", bio_th: "ประวัติ", personality_th: "ร่าเริง", analysis_confidence: "high", analysis_source: "ai_deep", evidence_count: 4, extract_source: "ai_proposed", user_verified: false, created_at: "x", updated_at: "x" });
const settings = () => ({ close_to_tray: true, keep_awake_during_translation: true, developer_mode: developerMode, ui_language: "th", theme: "system" });
const reportFor = (requested, { engine = "rpg_maker", classification = "unknown_mixed", support = "ready", signals = [] } = {}) => ({
  analysis_id: "analysis-x",
  canonical_path: requested,
  identity: { root_dir: "C:\\Games\\Checked", name: "Checked Game" },
  engine: { detected_engine: engine, confidence: "high", evidence: [] },
  executable: { canonical_path: requested, filename: "Game.exe", architecture: "x64" },
  safety: { classification, risk_signals: signals },
  capabilities: { static_patch: "manual_review", game_bridge: "manual_review", overlay: "available" },
  translation_support: support,
  warnings: [],
});

const tauriListeners = new Map();
const invokeCalls = [];
const responses = {
  get_runtime_readiness: () => ({ runtime_state: "stopped", model_state: "not_loaded", api_health: "unknown", health_ok: false, status_detail: "Runtime stopped" }),
  get_active_ai_source: () => ({ source_kind: "local", model_id: activeModel.model_id, display_name: activeModel.display_name }),
  get_active_k4_generation: ({ includeStarting } = {}) => (includeStarting ? activeGeneration || startingGeneration : activeGeneration),
  list_game_profiles: () => profiles,
  get_game_profile_patch_marker_status: ({ profileId }) => markers[profileId] || missingMarker(profileId),
  get_k4_static_pipeline_status: () => { if (gateFails) throw new Error("The pipeline status could not be read [K4_STATUS_UNAVAILABLE]"); return k4Status(); },
  list_translation_jobs: ({ profileId } = {}) => jobs[profileId] || [],
  get_translation_job_progress: ({ jobId }) => progressFor(jobId),
  get_k4_static_patch_artifact_status: ({ jobId }) => ({ job: job("gp_x", jobId), artifact_ready: false, artifact_root: "C:\\Kotone\\artifacts", manifest_path: "C:\\Kotone\\artifacts\\manifest.json", manifest: null, blockers: [] }),
  list_character_metadata: ({ profileId }) => (heldCharacterList ? heldCharacterList.promise.then(() => charactersByProfile[profileId] || []) : charactersByProfile[profileId] || []),
  refresh_character_metadata_from_profile: ({ profileId }) => {
    setupFacts[profileId] = { ...setupFacts[profileId], characters_analyzed_at: "2026-11-15 10:00:00" };
    charactersByProfile[profileId] = [characterRow(profileId, "Luna")];
    return charactersByProfile[profileId];
  },
  get_game_setup_facts: ({ profileId }) => ({ profile_id: profileId, characters_analyzed_at: "2026-11-15 09:00:00", character_review: "reviewed", ...setupFacts[profileId] }),
  finish_character_review: ({ profileId, review }) => { setupFacts[profileId] = { ...setupFacts[profileId], character_review: review }; return responses.get_game_setup_facts({ profileId }); },
  get_app_settings: () => settings(),
  set_app_settings: ({ update }) => { if ("developerMode" in update) developerMode = Boolean(update.developerMode); return settings(); },
  list_configured_cloud_providers: () => [],
  list_game_covers: () => [],
  ensure_game_cover: ({ profileId }) => ({ profile_id: profileId, file_path: null, source: "none_found", updated_at: "2026-11-15 10:00:00" }),
  select_game_executable: () => "C:\\Games\\Checked\\Game.exe",
  analyze_game_path: ({ analysisId, path: requested }) => { analysisCalls.push({ analysisId, path: requested }); return analysisReport(requested); },
  cancel_game_analysis: () => null,
  match_game_profile: () => ({ kind: "no_match", profile_id: null, reason: "No existing profile matched" }),
  set_runtime_setup_model: ({ modelId }) => ({ selected_model: { model_id: modelId } }),
  open_runtime_setup_window: () => null,
  generate_k4_static_patch_artifact: () => { generationCall = deferred(); return generationCall.promise; },
  control_k4_static_generation: ({ jobId, action }) => ({ job_id: jobId, action, was_active: true, status: "stop_requested", message: "Pause requested." }),
  get_k4_translation_install_status: ({ profileId } = {}) => ({ active: activeInstall, last_result: profileId ? lastResults[profileId] || null : null }),
  run_k4_translation_install: () => { installCall = deferred(); return installCall.promise; },
  launch_game_profile: () => null,
  delete_game_profile: ({ request }) => {
    profiles = profiles.filter((item) => item.profile_id !== request.profileId);
    return { profile_id: request.profileId };
  },
};
const windowHandlers = new Map();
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
  addEventListener(type, fn) { if (!windowHandlers.has(type)) windowHandlers.set(type, []); windowHandlers.get(type).push(fn); },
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

const settle = async () => { for (let i = 0; i < 60; i += 1) await new Promise((r) => setImmediate(r)); };
// A disabled button cannot be pressed, as in a browser; pressing one gives it focus first.
const click = async (element) => { if (element.disabled) return; element.focus(); for (const fn of element.listeners.get("click") || []) fn({ target: element, preventDefault() {} }); await settle(); };
// A key press bubbles to the document, wherever focus is.
const pressDocumentKey = async (key) => { let prevented = false; for (const fn of docListeners.get("keydown") || []) fn({ key, defaultPrevented: false, preventDefault() { prevented = true; } }); await settle(); return prevented; };
const fireWindow = async (type) => { for (const fn of windowHandlers.get(type) || []) fn({ type }); await settle(); };
const calls = (cmd) => invokeCalls.filter((c) => c.cmd === cmd);
const activePage = () => pages.find((page) => page.classList.contains("active"))?.id;
const descendants = (node) => [node, ...node.children.flatMap((child) => (child instanceof FakeElement ? descendants(child) : []))];
const cardRoot = (id) => el("#game-library-list").children.find((item) => item.dataset.profileId === id);
const cardPart = (id, className) => (cardRoot(id) ? descendants(cardRoot(id)).find((node) => node.classList?.contains(className)) : undefined);
const cardButton = (id, action) => (cardRoot(id) ? descendants(cardRoot(id)).find((node) => node.dataset?.action === action) : undefined);
const emit = async (event, payload) => { tauriListeners.get(event)({ payload }); await settle(); };
const openLibrary = async () => click(navButtons.find((b) => b.dataset.page === "library"));
const openGame = async (id) => { await openLibrary(); await click(cardButton(id, "open")); };
const toastTexts = () => el("#toast-region").children.map((toast) => toast.children[0]?.textContent);
const shown = (selector) => !el(selector).classList.contains("hidden");

const dialogue = el("#kotone-dialogue");
const dialogueChoices = () => el("#kotone-dialogue-choices").children;
const dialogueChoice = (id) => dialogueChoices().find((button) => button.dataset.choice === id);
const answerDialogue = async (id) => {
  const button = dialogueChoice(id);
  if (!dialogue.open || !button) throw new Error(`No open dialogue with the choice "${id}"`);
  await click(button);
};

const primary = el("#btn-k4-primary");
const headline = el("#k4-run-state");
const next = el("#btn-wizard-next");
const stepTitle = () => el("#wizard-step-title").textContent;
const wizardShown = () => !wizardRoot.classList.contains("hidden");
const wizardCompanionLine = () => el("#wizard-companion").children[1]?.textContent;
const installResult = (profileId, mode, code, extra = {}) => ({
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
await import(pathToFileURL(path.join(root, "src", "control-center.js")).href);
const wizardModule = await import(pathToFileURL(path.join(root, "src", "control-center", "wizard.js")).href);
for (const fn of windowHandlers.get("DOMContentLoaded") || []) await fn();
await settle();

if (freshMode) {
  // A window that opens while Fresh Game's local AI starts: the translation counts from its request.
  check("Fresh: startup opens the page of a translation whose local AI still starts", activePage() === "page-game" && el("#game-title").textContent === "Fresh Game" && headline.textContent === t("gameCard.state.starting"), `${activePage()} / ${el("#game-title").textContent} / ${headline.textContent}`);
  check("Fresh: the starting check asked for runs whose job is not known yet", calls("get_active_k4_generation").some((c) => c.payload.includeStarting === true));
  // The model gate could not be read: a game that needs the AI is not ready on a guess.
  await openLibrary();
  check("Fresh: a failed model gate read gives Check again instead of a check that never ends", cardPart("gp_plain", "cc-chip")?.textContent === t("gameCard.state.unknown") && cardButton("gp_plain", "primary")?.dataset.cardAction === "refresh", `${cardPart("gp_plain", "cc-chip")?.textContent} / ${cardButton("gp_plain", "primary")?.dataset.cardAction}`);
  check("Fresh: installing needs no AI check", cardButton("gp_tr", "primary")?.dataset.cardAction === "install", cardButton("gp_tr", "primary")?.dataset.cardAction);
  gateFails = false;
  const gateReadsBefore = calls("get_k4_static_pipeline_status").length;
  await click(cardButton("gp_plain", "primary"));
  check("Fresh: Check again reads the model gate again", calls("get_k4_static_pipeline_status").length > gateReadsBefore && cardPart("gp_plain", "cc-chip")?.textContent === t("gameCard.state.ready") && cardButton("gp_plain", "primary")?.dataset.cardAction === "start", `${cardPart("gp_plain", "cc-chip")?.textContent} / ${cardButton("gp_plain", "primary")?.dataset.cardAction}`);
  check("Fresh: while Fresh Game's AI starts another game waits with the reason", cardButton("gp_plain", "primary")?.disabled && cardPart("gp_plain", "cc-game-card-reason")?.textContent === t("gameCard.reason.oneAtATime", { name: "Fresh Game" }), cardPart("gp_plain", "cc-game-card-reason")?.textContent);
} else {
  // ===== A half-changed game folder without a stored result =====
  await openLibrary();
  check("A half-changed folder's card says so and offers Install", cardPart("gp_half", "cc-chip")?.textContent === t("gameCard.state.installProblem") && cardPart("gp_half", "cc-chip")?.dataset.tone === "warning" && cardButton("gp_half", "primary")?.dataset.cardAction === "install", `${cardPart("gp_half", "cc-chip")?.textContent} / ${cardPart("gp_half", "cc-chip")?.dataset.tone}`);
  await openGame("gp_half");
  const installRow = el("#game-setup-checklist").children.find((row) => row.dataset.item === "install");
  check("The half-changed folder is said plainly on the Game page", headline.textContent === t("gameCard.state.installProblem") && headline.dataset.tone === "warning" && el("#install-result-note").textContent === t("setup.install.partial") && shown("#install-result-note") && installRow?.dataset.state === "problem", `${headline.textContent} / ${el("#install-result-note").textContent} / ${installRow?.dataset.state}`);
  check("The half-changed folder offers Install as the recovery", primary.dataset.action === "install" && !primary.disabled);

  // ===== Removing games =====
  await openLibrary();
  await click(cardButton("gp_plain", "remove"));
  check("A game without a translation in its folder gets the plain question", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmRemoveGame", { name: "Plain Game" }) && dialogueChoices().map((b) => b.dataset.choice).join(",") === "remove,cancel", el("#kotone-dialogue-message").textContent);
  await answerDialogue("cancel");
  await click(cardButton("gp_inst", "remove"));
  check("Removing a game whose translation is installed says it stays in the folder", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmRemoveGameInstalled", { name: "Installed Game" }), el("#kotone-dialogue-message").textContent);
  check("It offers removing the translation first, the library only, and Cancel as the safe choice", dialogueChoices().map((b) => b.dataset.choice).join(",") === "uninstall,remove,cancel" && dialogueChoice("uninstall").textContent === t("dialogue.removeTranslationAndGame") && dialogueChoice("remove").textContent === t("dialogue.removeGameOnly") && document.activeElement === dialogueChoice("cancel"), dialogueChoices().map((b) => b.dataset.choice).join(","));
  await answerDialogue("cancel");
  check("Cancel changes nothing", calls("delete_game_profile").length === 0 && calls("run_k4_translation_install").length === 0);
  await click(cardButton("gp_inst", "remove"));
  await answerDialogue("uninstall");
  check("Remove translation first runs the removal for that game without asking again", calls("run_k4_translation_install").length === 1 && JSON.stringify(calls("run_k4_translation_install")[0].payload) === JSON.stringify({ profileId: "gp_inst", mode: "uninstall", targetLanguage: "th" }) && !dialogue.open, JSON.stringify(calls("run_k4_translation_install")[0]?.payload));
  installCall.resolve(installResult("gp_inst", "uninstall", "REMOVE_FAILED", { game_folder: "unchanged", failed_step: "remove", job_id: "job_i" }));
  await settle();
  check("A removal that failed keeps the game in the library", calls("delete_game_profile").length === 0 && cardRoot("gp_inst") !== undefined && toastTexts().includes(t("toast.installProblem", { name: "Installed Game" })), toastTexts().join(" | "));
  await click(cardButton("gp_inst", "remove"));
  await answerDialogue("uninstall");
  markers.gp_inst = missingMarker("gp_inst");
  // The game was saved again while its translation came out; the removal sends that revision.
  profiles = profiles.map((item) => (item.profile_id === "gp_inst" ? { ...item, revision: 2 } : item));
  await click(el("#btn-refresh-game-library"));
  installCall.resolve(installResult("gp_inst", "uninstall", "REMOVE_DONE", { job_id: "job_i" }));
  await settle();
  const deleted = calls("delete_game_profile").at(-1)?.payload.request;
  check("After the translation came out the game is removed with its current revision", deleted?.profileId === "gp_inst" && deleted?.expectedRevision === 2 && cardRoot("gp_inst") === undefined, JSON.stringify(deleted));
  check("Both steps are reported", toastTexts().includes(t("toast.removeDone", { name: "Installed Game" })) && toastTexts().includes(t("toast.gameRemoved", { name: "Installed Game" })), toastTexts().join(" | "));
  // Library only: the user keeps the translation in the game folder knowingly.
  await click(cardButton("gp_upd", "remove"));
  check("A game holding an earlier translation is asked the same way", el("#kotone-dialogue-message").textContent === t("kotone.confirmRemoveGameInstalled", { name: "Update Game" }));
  await answerDialogue("cancel");
  // A relink that finishes while the question is open: the current revision is sent.
  await openGame("gp_plain");
  await click(el("#btn-game-remove"));
  profiles = profiles.map((item) => (item.profile_id === "gp_plain" ? { ...item, revision: 3 } : item));
  await click(el("#btn-refresh-game-library"));
  await answerDialogue("remove");
  check("Remove sends the revision stored after the question", calls("delete_game_profile").at(-1)?.payload.request.profileId === "gp_plain" && calls("delete_game_profile").at(-1)?.payload.request.expectedRevision === 3 && activePage() === "page-library", JSON.stringify(calls("delete_game_profile").at(-1)?.payload));

  // ===== Start refusals and line failures, with keyboard focus =====
  await openGame("gp_new");
  check("Fresh Game offers Start", primary.dataset.action === "start" && !primary.disabled, primary.dataset.action);
  await click(primary);
  check("Start that turns into a waiting Pause moves focus to the section heading, not the page body", primary.dataset.action === "pause" && primary.disabled && document.activeElement === el("#translation-title"), `${primary.dataset.action} disabled=${primary.disabled} focus=${document.activeElement?.selector}`);
  generationCall.reject("K4 project is not ready for static patch generation: no_supported_scripts: no script files [K4_PROJECT_NOT_READY]");
  await settle();
  check("A Start refusal is plain text without internal words", el("#status-last-error").textContent === t("error.translationNotReady") && !/K4|static patch/.test(el("#status-last-error").textContent), el("#status-last-error").textContent);
  check("The main button still offers Start", primary.dataset.action === "start" && !primary.disabled, primary.dataset.action);
  await click(primary);
  check("Start again starts again", calls("generate_k4_static_patch_artifact").length === 2);
  activeGeneration = { profile_id: "gp_new", job_id: "job_n", game_name: "Fresh Game", completed: 10, total: 40, status: "running" };
  await emit("k4-generation-progress", { profile_id: "gp_new", job_id: "job_n", status: "running", checkpoint: "translation_in_progress", requested_unit_count: 40, completed_unit_count: 10, accepted_unit_count: 8, failed_unit_count: 2, last_error: "output_validation_failed: The translated line lost a placeholder token {name}" });
  check("A line that fails while the run goes on is no alert", !shown("#status-last-error") && !el("#status-last-error").textContent.includes("output_validation_failed"), `${el("#status-last-error").textContent} retry=${shown("#btn-k4-retry")}`);
  check("Lines that did not pass are counted in plain words", el("#k4-run-step").textContent === t("progress.phase.translatingFailed", { completed: 10, total: 40, count: 2 }), el("#k4-run-step").textContent);
  activeGeneration = null;
  await emit("k4-generation-progress", { profile_id: "gp_new", job_id: "job_n", status: "stopped", checkpoint: "translation_checkpoint_saved", requested_unit_count: 40, completed_unit_count: 10, accepted_unit_count: 8, failed_unit_count: 2, last_error: "Failed to lock translation client [K4_CLIENT_LOCK]" });
  // The backend's raw cause has no code the Control Center explains, so the plain interrupted text
  // is shown; the cause itself stays in the developer run log.
  check("A run that stopped on a failure shows it in plain words, without its raw cause or code", shown("#status-last-error") && el("#status-last-error").textContent === t("error.translationInterrupted") && !el("#status-last-error").textContent.includes("K4_CLIENT_LOCK") && !el("#status-last-error").textContent.includes("Failed to lock"), el("#status-last-error").textContent);
  generationCall.reject("K4 generation stopped after 10/40 units; translated lines are saved for resume: Failed to lock translation client");
  await settle();
  check("An uncoded failure that names an internal step is a plain sentence", el("#status-last-error").textContent === t("error.stepFailed"), el("#status-last-error").textContent);

  // ===== Try again after an update that stopped partway, and focus after Remove =====
  await openGame("gp_upd");
  check("Update Game offers Update", primary.dataset.action === "update", primary.dataset.action);
  await click(primary);
  await answerDialogue("confirm");
  check("Pressing Update moves focus to the section heading while it runs", document.activeElement === el("#translation-title"), document.activeElement?.selector);
  installCall.resolve(installResult("gp_upd", "update", "APPLY_FAILED_INCOMPLETE", { game_folder: "mixed", failed_step: "apply", job_id: "job_u2" }));
  await settle();
  check("An update that stopped partway explains it and offers Try again", dialogue.open && el("#kotone-dialogue-message").textContent === `${t("kotone.installFailed")} ${t("install.result.applyFailedIncomplete")}` && dialogueChoices().map((b) => b.dataset.choice).join(",") === "retry,close", el("#kotone-dialogue-message").textContent);
  await answerDialogue("retry");
  check("Try again finishes it with an install, not another update", calls("run_k4_translation_install").at(-1)?.payload.mode === "install" && calls("run_k4_translation_install").at(-1)?.payload.profileId === "gp_upd", JSON.stringify(calls("run_k4_translation_install").at(-1)?.payload));
  markers.gp_upd = marker("gp_upd", "job_u2");
  lastResults.gp_upd = installResult("gp_upd", "install", "INSTALL_DONE", { job_id: "job_u2" });
  installCall.resolve(lastResults.gp_upd);
  await settle();
  check("The finished install offers Play", primary.dataset.action === "play" && toastTexts().includes(t("toast.installDone", { name: "Update Game" })), primary.dataset.action);
  const uninstall = el("#btn-game-uninstall");
  await click(uninstall);
  await answerDialogue("confirm");
  check("Remove translation from game keeps focus on the page while it runs", document.activeElement === el("#translation-title") && calls("run_k4_translation_install").at(-1)?.payload.mode === "uninstall", document.activeElement?.selector);
  markers.gp_upd = missingMarker("gp_upd");
  lastResults.gp_upd = installResult("gp_upd", "uninstall", "REMOVE_DONE", { job_id: "job_u2" });
  installCall.resolve(lastResults.gp_upd);
  await settle();

  // ===== A reattached install that finishes before any further step event =====
  activeInstall = { profile_id: "gp_tr", game_name: "Translated Game", mode: "install", step: "apply" };
  await openLibrary();
  await click(el("#btn-refresh-game-library"));
  check("The status read shows the running install", cardPart("gp_tr", "cc-chip")?.textContent === t("gameCard.state.installing"), cardPart("gp_tr", "cc-chip")?.textContent);
  activeInstall = null;
  markers.gp_tr = marker("gp_tr", "job_t");
  const doneBefore = toastTexts().filter((text) => text === t("toast.installDone", { name: "Translated Game" })).length;
  await emit("k4-translation-install-finished", installResult("gp_tr", "install", "INSTALL_DONE", { job_id: "job_t" }));
  check("An install known from the status read reports its finish", toastTexts().filter((text) => text === t("toast.installDone", { name: "Translated Game" })).length === doneBefore + 1 && cardButton("gp_tr", "primary")?.dataset.cardAction === "play", toastTexts().join(" | "));
  markers.gp_tr = missingMarker("gp_tr");
  await click(el("#btn-refresh-game-library"));

  // ===== The install step's recovery after a failed install =====
  await openGame("gp_tr");
  await wizardModule.continueGameSetup(profiles.find((item) => item.profile_id === "gp_tr"));
  await settle();
  check("Continue setup of a translated game opens the install step", wizardShown() && stepTitle() === t("wizard.step.install") && next.textContent === t("gameCard.action.install"), `${stepTitle()} / ${next.textContent}`);
  await click(next);
  check("Esc while Kotone asks does not close the wizard", dialogue.open && !(await pressDocumentKey("Escape")) && wizardShown());
  await answerDialogue("confirm");
  check("Pressing Install moves focus to the step heading while it runs, not the page body", document.activeElement === el("#wizard-step-title") && (next.disabled || next.classList.contains("hidden")), document.activeElement?.selector);
  await emit("k4-translation-install-progress", { profile_id: "gp_tr", mode: "install", step: "verify", status: "failed", code: "VERIFY_FAILED" });
  const verifyFailed = installResult("gp_tr", "install", "VERIFY_FAILED", { game_folder: "translated", failed_step: "verify", job_id: "job_t" });
  lastResults.gp_tr = verifyFailed;
  markers.gp_tr = marker("gp_tr", "job_t", { operationStatus: "applied" });
  installCall.resolve(verifyFailed);
  await settle();
  check("The failure offers Remove translation in the dialogue box", dialogue.open && dialogueChoices().map((b) => b.dataset.choice).join(",") === "remove,close", dialogueChoices().map((b) => b.dataset.choice).join(","));
  await answerDialogue("close");
  check("After closing the explanation the step still offers the recovery and Done", wizardShown() && next.textContent === t("gameCard.action.fix") && !next.disabled && !next.classList.contains("hidden") && shown("#btn-wizard-finish") && el("#wizard-install-note").textContent === t("install.result.verifyFailed"), `${next.textContent} disabled=${next.disabled} finish=${shown("#btn-wizard-finish")} note=${el("#wizard-install-note").textContent}`);
  await click(next);
  check("See how to fix explains it again in the wizard", wizardShown() && dialogue.open && dialogueChoice("remove") !== undefined);
  await answerDialogue("remove");
  check("Remove translation runs from the wizard", calls("run_k4_translation_install").at(-1)?.payload.mode === "uninstall" && calls("run_k4_translation_install").at(-1)?.payload.profileId === "gp_tr", JSON.stringify(calls("run_k4_translation_install").at(-1)?.payload));
  markers.gp_tr = missingMarker("gp_tr");
  lastResults.gp_tr = installResult("gp_tr", "uninstall", "REMOVE_DONE", { job_id: "job_t" });
  installCall.resolve(lastResults.gp_tr);
  await settle();
  check("The step offers Install again after the removal", next.textContent === t("gameCard.action.install") && !next.disabled, next.textContent);
  document.activeElement = document.body;
  check("Esc with focus on the page body closes the wizard", await pressDocumentKey("Escape") && !wizardShown(), `shown=${wizardShown()}`);

  // ===== The job list =====
  await openGame("gp_tr");
  const jobCard = el("#translation-history-list").children[0];
  const jobState = jobCard?.children[0]?.children[1];
  check("A finished job says it is fully translated", jobState?.textContent === t("jobs.state.complete"), jobState?.textContent);
  const jobIdParts = descendants(jobCard).filter((node) => node.textContent === "job_t" || node.textContent === t("jobs.jobId"));
  check("The job id is hidden outside developer mode", jobIdParts.length === 2 && jobIdParts.every((node) => node.classList.contains("hidden") && node.getAttribute("data-developer-only") !== null), jobIdParts.map((node) => node.className).join(","));
  developerToggle.checked = true;
  for (const fn of developerToggle.listeners.get("change") || []) fn({ target: developerToggle });
  await settle();
  check("Developer mode shows the job id without rebuilding the list", jobIdParts.every((node) => !node.classList.contains("hidden")));
  developerToggle.checked = false;
  for (const fn of developerToggle.listeners.get("change") || []) fn({ target: developerToggle });
  await settle();
  check("Turning developer mode off hides the job id at once", jobIdParts.every((node) => node.classList.contains("hidden")));

  // ===== The local AI step: reasons, Check again and coming back to the window =====
  aiInstalled = false;
  await emit("runtime-setup-finished", null);
  await openLibrary();
  check("Without the AI Fresh Game continues its setup", cardButton("gp_new", "primary")?.dataset.cardAction === "continue_setup", cardButton("gp_new", "primary")?.dataset.cardAction);
  await click(cardButton("gp_new", "primary"));
  check("The AI step says why Next waits, linked to the button", stepTitle() === t("wizard.step.ai") && next.disabled && el("#wizard-primary-reason").textContent === t("wizard.ai.needsSetup") && shown("#wizard-primary-reason") && next.getAttribute("aria-describedby") === "wizard-primary-reason", `${stepTitle()} / ${el("#wizard-primary-reason").textContent}`);
  check("The missing AI is named plainly", el("#wizard-ai-state").textContent === t("wizard.ai.missing", { model: "Gemma 4 E4B" }));
  await click(el("#btn-wizard-ai-setup"));
  check("While the setup window is open, Check again stays offered", el("#wizard-ai-state").textContent === t("wizard.ai.waiting", { model: "Gemma 4 E4B" }) && shown("#btn-wizard-ai-check") && !el("#btn-wizard-ai-check").disabled, el("#wizard-ai-state").textContent);
  // The setup finished but its window was closed without Finish: no event reaches this window.
  aiInstalled = true;
  const gateReads = calls("get_k4_static_pipeline_status").length;
  await fireWindow("focus");
  check("Coming back to the window reads the AI state again and ends the wait", calls("get_k4_static_pipeline_status").length > gateReads && !next.disabled && wizardCompanionLine() === t("kotone.wizardAiReady"), `next disabled=${next.disabled} / ${wizardCompanionLine()}`);
  // A setup that failed: Check again asks for the setup again instead of waiting.
  aiInstalled = false;
  await emit("runtime-setup-finished", null);
  await click(el("#btn-wizard-ai-setup"));
  await click(el("#btn-wizard-ai-check"));
  check("Check again after a failed setup asks for the setup again", el("#wizard-ai-state").textContent === t("wizard.ai.missing", { model: "Gemma 4 E4B" }) && wizardCompanionLine() === t("kotone.wizardAiMissing") && shown("#btn-wizard-ai-setup") && !shown("#btn-wizard-ai-check"), `${el("#wizard-ai-state").textContent} / ${wizardCompanionLine()}`);
  check("Focus moves to the step heading when the pressed Check again goes away", document.activeElement === el("#wizard-step-title"), document.activeElement?.selector);
  aiInstalled = true;
  await emit("runtime-setup-finished", null);
  // Another game translates: Kotone does not ask to press a Start that waits.
  activeGeneration = { profile_id: "gp_upd", job_id: "job_x", game_name: "Update Game", completed: 5, total: 40, status: "running" };
  await click(next);
  await emit("k4-generation-progress", { profile_id: "gp_upd", job_id: "job_x", status: "running", checkpoint: "translation_in_progress", requested_unit_count: 40, completed_unit_count: 5 });
  await fireWindow("focus");
  check("A Start that waits for another game gets Kotone's waiting line and the reason", stepTitle() === t("wizard.step.translate") && next.disabled && el("#wizard-primary-reason").textContent === t("gameCard.reason.oneAtATime", { name: "Update Game" }) && wizardCompanionLine() === t("kotone.wizardWaiting"), `${next.disabled} / ${el("#wizard-primary-reason").textContent} / ${wizardCompanionLine()}`);
  activeGeneration = null;
  await click(el("#btn-wizard-close"));

  // ===== The game check: risk names in the UI language, engines Kotone cannot translate =====
  await openLibrary();
  analysisReport = (requested) => reportFor(requested, { signals: [{ level: "warning", name: "Launcher/service component", path: "launcher.exe", reason: "found" }] });
  await click(el("#btn-library-add-game"));
  await click(el("#btn-wizard-choose-exe"));
  check("An uncertain RPG Maker game continues with a warning", el("#wizard-check-verdict").textContent === t("wizard.check.caution") && !next.disabled, el("#wizard-check-verdict").textContent);
  check("A generic part is named in the UI language", el("#wizard-check-risk-list").children.map((item) => item.textContent).join(",") === t("wizard.check.risk.launcher"), el("#wizard-check-risk-list").children.map((item) => item.textContent).join(","));
  analysisReport = (requested) => reportFor(requested, { engine: "unity_mono", support: "engine_not_supported", signals: [{ level: "warning", name: "Launcher/service component", path: "launcher.exe", reason: "found" }] });
  await click(el("#btn-wizard-retry-check"));
  check("A Unity game with a launcher is not translatable and says why Next waits", el("#wizard-check-verdict").textContent === t("wizard.check.unsupported", { engine: "Unity Mono" }) && next.disabled && el("#wizard-primary-reason").textContent === t("wizard.check.cannotAdd") && next.getAttribute("aria-describedby") === "wizard-primary-reason", `${el("#wizard-check-verdict").textContent} / ${el("#wizard-primary-reason").textContent}`);
  await click(el("#btn-wizard-close"));
  if (dialogue.open) await answerDialogue("leave");

  // ===== A character analysis asked for while another game's characters load =====
  heldCharacterList = deferred();
  await openGame("gp_tr");
  await openLibrary();
  await click(cardButton("gp_chars", "primary"));
  check("Character Game continues at the characters step", wizardShown() && stepTitle() === t("wizard.step.characters"), stepTitle());
  const held = heldCharacterList;
  heldCharacterList = null;
  held.resolve();
  await settle();
  check("The analysis asked for during the other load still runs", calls("refresh_character_metadata_from_profile").some((c) => c.payload.profileId === "gp_chars") && !next.disabled, calls("refresh_character_metadata_from_profile").map((c) => c.payload.profileId).join(","));
  await click(el("#btn-wizard-close"));

  // ===== The fresh-window run =====
  const fresh = spawnSync(process.execPath, [fileURLToPath(import.meta.url), root, "--fresh"], { encoding: "utf8" });
  for (const line of fresh.stdout.trim().split(/\r?\n/).filter((item) => /^(PASS|FAIL) /.test(item))) {
    const ok = line.startsWith("PASS ");
    const [name, detail = ""] = line.slice(5).split(" :: ");
    check(name, ok, detail);
  }
  check("The fresh-window run passed", fresh.status === 0, fresh.stderr.slice(0, 400));
}

const prefix = freshMode ? "Fresh: " : "";
check(`${prefix}No inline style attribute is ever written`, styleWrites.length === 0, styleWrites.join(" | "));
const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection|TypeError|Missing UI text|Kotone dialogue/.test(line));
check(`${prefix}No reference errors, missing text or unhandled rejections`, referenceErrors.length === 0, referenceErrors.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
