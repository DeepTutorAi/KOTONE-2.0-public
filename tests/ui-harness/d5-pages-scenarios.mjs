// Drives src/control-center.js as a real ES module with a stubbed DOM and Tauri bridge to check
// the D5 pages: the AI page in each state with only the actions that apply, the setup window
// opened for the chosen model without any download, Start the AI now through the existing start
// path, the Developer page and its cloud cards only in developer mode, the Settings rows, version,
// clear cache and licenses dialog, and the language of every text these pages show. The Thai run
// also checks the carried-over fixes (a blocked install record, Analyze again and Locate game while
// a game translates, a character's Thai name and gender, the redraw after a language switch and
// the library-only removal question). It then starts the same pages flow in English (--english).
// Usage: node d5-pages-scenarios.mjs <repoRoot> [--english]
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = process.argv[2] || fileURLToPath(new URL("../..", import.meta.url));
const englishMode = process.argv.includes("--english");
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
const onceListeners = new WeakSet();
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
    this.open = false;
    this.pageTitles = [];
    // Elements the page markup holds are rooted; script-made ones count once appended under one.
    this.rooted = false;
    this.parentNode = null;
    this.container = null;
    this.isPage = false;
    this.isDialog = false;
    created.push(this);
  }
  set className(value) { this.classList = new FakeClassList(); String(value).split(/\s+/).filter(Boolean).forEach((name) => this.classList.add(name)); }
  get className() { return [...this.classList.values].join(" "); }
  get textContent() { return this.text; }
  set textContent(value) { this.text = String(value ?? ""); }
  get innerHTML() { return this.text; }
  set innerHTML(value) {
    if (/style\s*=/.test(String(value))) styleWrites.push(`${this.selector}: ${value}`);
    if (String(value) === "") this.replaceChildren();
    this.text = String(value ?? "");
  }
  get isConnected() { for (let node = this; node; node = node.parentNode) if (node.rooted) return true; return false; }
  addEventListener(type, fn, options) { if (!this.listeners.has(type)) this.listeners.set(type, []); this.listeners.get(type).push(fn); if (options?.once) onceListeners.add(fn); }
  removeEventListener() {}
  fire(type, event = {}) {
    for (const fn of [...(this.listeners.get(type) || [])]) {
      if (onceListeners.has(fn)) this.listeners.set(type, this.listeners.get(type).filter((item) => item !== fn));
      fn({ type, target: this, preventDefault() { this.defaultPrevented = true; }, ...event });
    }
  }
  setAttribute(n, v) { if (n === "style") styleWrites.push(`${this.selector}: ${v}`); this.attributes.set(n, String(v)); }
  getAttribute(n) { return this.attributes.has(n) ? this.attributes.get(n) : null; }
  removeAttribute(n) { this.attributes.delete(n); }
  adopt(child) { if (child instanceof FakeElement) child.parentNode = this; return child; }
  appendChild(c) { this.children.push(this.adopt(c)); return c; }
  append(...c) { this.children.push(...c.map((child) => this.adopt(child))); }
  prepend(...c) { this.children.unshift(...c.map((child) => this.adopt(child))); }
  replaceChildren(...c) { for (const old of this.children) if (old instanceof FakeElement) old.parentNode = null; this.children = c.map((child) => this.adopt(child)); }
  insertBefore(c) { this.children.push(this.adopt(c)); return c; }
  remove() { if (this.parentNode) this.parentNode.children = this.parentNode.children.filter((child) => child !== this); this.parentNode = null; }
  querySelector() { return null; }
  querySelectorAll(sel) { return sel === ".cc-page-title" ? this.pageTitles : []; }
  closest(selector) { return selector === "button[data-setup-action]" && this.dataset.setupAction ? this : null; }
  contains(node) { for (let item = node; item; item = item.container || item.parentNode) if (item === this) return true; return false; }
  // As in a browser: hidden elements, pages that are not shown, closed dialogs and everything
  // inside them are not visible, and neither is an element that is not in the page.
  checkVisibility() {
    if (this.classList.contains("hidden") || !this.isConnected) return false;
    if (this.isPage && !this.classList.contains("active")) return false;
    if (this.isDialog && !this.open) return false;
    const up = this.container || this.parentNode;
    return up ? up.checkVisibility() : true;
  }
  focus() { globalThis.document.activeElement = this; }
  blur() {}
  select() {}
  scrollIntoView() {}
  showModal() { this.open = true; }
  close() { if (!this.open) return; this.open = false; this.fire("close"); }
  get options() { return this.children; }
  get firstChild() { return this.children[0] || null; }
}

const elements = new Map();
const navPages = ["library", "game", "model", "settings", "developer"];
const navButtons = navPages.map((page) => { const b = new FakeElement(`nav:${page}`); b.rooted = true; b.dataset.page = page; return b; });
const pages = navPages.map((page) => { const p = new FakeElement(`page:${page}`); p.id = `page-${page}`; p.rooted = true; p.isPage = true; return p; });
const pageByName = (name) => pages.find((page) => page.id === `page-${name}`);
const docListeners = new Map();

// Which page holds an element of the markup, by its selector.
const AI_PAGE_PATTERN = /^#(ai-|model-catalog-|model-selector-help|btn-open-setup|btn-reconnect|btn-stop-ai|btn-check-health)/;
const SETTINGS_PAGE_PATTERN = /^#(settings-|setting-|app-data-|btn-refresh-storage|btn-clear-cache|clear-cache-|btn-show-licenses|app-version-about|app-settings-error)/;
const DEVELOPER_FACT_IDS = ["runtime-status", "model-api-health", "model-name", "model-setup-selection", "model-state", "model-context", "model-keepalive", "active-ai-source"];
const DEVELOPER_PAGE_PATTERN = new RegExp(`^(#(developer-|chat-test-|cloud-chat-test-|btn-copy-diag|diagnostics-error|cloud-provider-error|${DEVELOPER_FACT_IDS.join("$|")}$)|\\[data-cloud-)`);
const TECHNICAL_ROW_IDS = ["app-data-models", "app-data-sqlite-path", "app-data-sqlite-status", "app-data-skipped"];
function containerFor(selector) {
  if (TECHNICAL_ROW_IDS.includes(selector.slice(1))) return el("#settings-technical-details");
  if (AI_PAGE_PATTERN.test(selector)) return pageByName("model");
  if (SETTINGS_PAGE_PATTERN.test(selector)) return pageByName("settings");
  if (DEVELOPER_PAGE_PATTERN.test(selector)) return pageByName("developer");
  if (/^#licenses-(?!dialog$)/.test(selector) || selector === "#btn-close-licenses") return el("#licenses-dialog");
  return null;
}
function el(sel) {
  if (/^#[\w-]+$/.test(sel)) {
    // An element a script made and gave this id, while it is in the page.
    const made = created.find((node) => !node.rooted && node.id === sel.slice(1) && node.isConnected);
    if (made) return made;
  }
  if (!elements.has(sel)) {
    const element = new FakeElement(sel);
    element.rooted = true;
    if (/^#[\w-]+$/.test(sel)) element.id = sel.slice(1);
    const attribute = sel.match(/^\[([\w-]+)="([^"]*)"\]$/);
    if (attribute) element.setAttribute(attribute[1], attribute[2]);
    elements.set(sel, element);
    element.container = containerFor(sel);
  }
  return elements.get(sel);
}

// The developer mode switch and the language choice in Settings, as in the HTML.
const developerToggle = el("#setting-developer-mode");
developerToggle.type = "checkbox";
developerToggle.dataset.appSetting = "developer_mode";
const languageSelect = el("#setting-ui-language");
languageSelect.type = "select-one";
languageSelect.dataset.appSetting = "ui_language";
// The Developer rail item and the Settings technical rows show only in developer mode.
const railDeveloperItem = new FakeElement("li:rail-developer");
railDeveloperItem.rooted = true;
railDeveloperItem.setAttribute("data-developer-only", "");
railDeveloperItem.classList.add("hidden");
navButtons.find((button) => button.dataset.page === "developer").container = railDeveloperItem;
const technicalDetails = el("#settings-technical-details");
technicalDetails.setAttribute("data-developer-only", "");
technicalDetails.classList.add("hidden");
el("#btn-reconnect").classList.add("hidden");
el("#btn-stop-ai").classList.add("hidden");
const licensesDialog = el("#licenses-dialog");
licensesDialog.isDialog = true;
el("#kotone-dialogue").isDialog = true;

globalThis.document = {
  querySelector(sel) {
    const active = pages.find((page) => page.classList.contains("active")) || null;
    if (sel === ".cc-page.active") return active;
    if (sel === ".cc-page.active .cc-page-title") return active?.pageTitles.find((title) => title.checkVisibility()) || null;
    return el(sel);
  },
  querySelectorAll(sel) {
    if (sel === ".cc-nav-btn") return navButtons;
    if (sel === ".cc-page") return pages;
    if (sel === "[data-app-setting]") return [developerToggle, languageSelect];
    const attribute = sel.match(/^\[([\w-]+)\]$/);
    if (attribute) return created.filter((node) => node.getAttribute(attribute[1]) !== null && node.isConnected);
    return [];
  },
  getElementById(id) { return el(`#${id}`); },
  createElement(tag) { return new FakeElement(tag); },
  createTextNode(text) { return { textContent: text }; },
  createDocumentFragment() { return new FakeElement("fragment"); },
  addEventListener(type, fn) { if (!docListeners.has(type)) docListeners.set(type, []); docListeners.get(type).push(fn); },
  activeElement: null,
  body: new FakeElement("body"),
  documentElement: { lang: englishMode ? "en" : "th", dataset: {} },
};
pageByName("library").classList.add("active");
for (const [name, titleSelector] of [["library", "#library-title"], ["game", "#game-title"], ["model", "#ai-title"], ["settings", "#settings-title"], ["developer", "#developer-title"]]) {
  const title = el(titleSelector);
  title.container = pageByName(name);
  pageByName(name).pageTitles = [title];
}
// The wizard sits outside the pages and the rail (.cc-layout); each is hidden while the other shows.
const wizardRoot = el("#add-game-wizard");
wizardRoot.classList.add("hidden");
const layout = el(".cc-layout");
for (const selector of ["#wizard-step-title", "#btn-wizard-next", "#btn-wizard-back", "#btn-wizard-finish"]) el(selector).container = wizardRoot;
for (const selector of ["#translation-title", "#btn-k4-primary"]) el(selector).container = layout;

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

// ===== Backend state =====
const GEMMA = "gemma-4-E4B-it-Q4_K_M";
const QWEN = "qwen3-4b-instruct-Q4_K_M";
const MODEL_FACTS = {
  [GEMMA]: { name: "Gemma 4 E4B", use: "recommended local VN translation: measured on 6-8 GB GPUs", bytes: 5100000000 },
  [QWEN]: { name: "Qwen3 4B Instruct", use: "general local translation", bytes: 2684354560 },
};
const installedModels = new Set();
let persistedModelId = GEMMA;
// The local AI: stopped, running and answering, or running without answering.
const runtime = { state: "stopped", model: GEMMA };
const STUB_VERSION = "7.3.9";
const DATA_DIR = "\\\\?\\D:\\KotoneData";
const KEY_FINGERPRINT = "1234...5678";
const CLOUD_ENDPOINT = "https://api.openai.com/v1/models";
const CLOUD_PROVIDER_KINDS = ["openai", "gemini", "deepseek", "qwen", "claude"];
const NOTICES = "Third-party notices for the test run";

const activeSelection = (modelId) => ({ model_id: modelId, display_name: `${MODEL_FACTS[modelId].name} Q4_K_M`, provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp", source: "persisted", fallback_reason: null });
const catalogModel = (modelId) => ({
  model_id: modelId,
  display_name: `${MODEL_FACTS[modelId].name} Q4_K_M`,
  provider_id: "local-llama-cpp",
  provider_kind: "local_llama_cpp",
  model_family: "test",
  artifact_format: "gguf",
  quantization: "Q4_K_M",
  recommended_use: MODEL_FACTS[modelId].use,
  capabilities: { text_generation: true, translation: true, local_only: true },
  download_size_bytes: MODEL_FACTS[modelId].bytes,
  installed_size_estimate_bytes: MODEL_FACTS[modelId].bytes,
  minimum_memory_mb: 6144,
  supported_target_languages: ["th"],
  context_window_tokens: 8192,
  min_recommended_context_for_vn: 4096,
  known_limitations: [],
  manifest_verification_state: "verified_production_manifest",
  installability_state: "existing_setup_flow_available",
  installation_state: installedModels.has(modelId) ? "installed" : "not_installed",
  artifact_manifest: { artifact_url: null, sha256: null, license: null, exact_artifact_verified: true, launch_parameters_verified: true, local_compatibility_verified: true },
  runtime_launch_parameters: [],
  notes: [],
});
const runtimeStatusFor = (modelId) => {
  const loaded = runtime.state !== "stopped" && runtime.model === modelId;
  const answering = loaded && runtime.state === "running";
  const installed = installedModels.has(modelId);
  return {
    active_model: activeSelection(modelId),
    provider_id: "local-llama-cpp",
    provider_kind: "local_llama_cpp",
    installed_state: installed ? "installed" : "not_installed",
    active_state: modelId === persistedModelId ? "active" : "inactive",
    loaded_state: loaded ? "loaded" : "not_loaded",
    running_state: loaded ? "running" : "not_running",
    health_state: loaded ? (answering ? "healthy" : "failed") : "unknown",
    provider_state: answering ? "provider_ready" : "provider_not_ready",
    status_detail: "test runtime",
    diagnostics: { installation_state: installed ? "installed" : "not_installed", owned_server_running: loaded, owned_server_identity_present: loaded, owned_server_model_matches_active: loaded, health_probe_attempted: loaded },
    compute_backend: loaded ? { kind: "gpu", device_name: "Test GPU", fallback_reason: null } : null,
  };
};
const k4Status = () => ({
  overall_status: "implemented_unverified", backend_status: "backend_tested", real_ai_model_runtime: "not_proven", real_game_e2e: "not_proven", real_game_write: "not_performed",
  model_runtime_gate: {
    status: "blocked", target_language: "th", active_model: activeSelection(persistedModelId),
    runtime_status: runtimeStatusFor(persistedModelId),
    generation_admission: {
      decision: "denied_runtime_not_loaded", admitted: false, active_model: activeSelection(persistedModelId), provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp",
      loaded_state: "not_loaded", running_state: "not_running", health_state: "unknown", provider_state: "provider_not_ready", generation_in_flight: false, status_detail: "No local runtime is loaded.",
    },
    supported_target_languages: ["th"], context_window_tokens: 8192, min_recommended_context_for_vn: 4096, limitations: [], reasons: [],
  },
  stages: [], operations: [], blockers: [],
});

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
  last_seen_at: "2026-11-16T00:00:00Z",
  revision: 1,
  warnings: [],
  ...extra,
});
// Installed Game holds its own verified translation; Blocked Game's final file check failed after
// its translation went in; Moved Game's folder is gone while it translates; Plain Game has no
// translation yet and two characters to check.
const profiles = [
  makeProfile("gp_inst", "Installed Game"),
  makeProfile("gp_blk", "Blocked Game"),
  makeProfile("gp_run", "Moved Game", { installation_status: "missing" }),
  makeProfile("gp_plain", "Plain Game"),
];
const job = (profileId, jobId) => ({ job_id: jobId, profile_id: profileId, job_state: "ready_for_translation", patch_build_state: "not_started", updated_at: "2026-11-16 10:00:00" });
const jobs = { gp_inst: [job("gp_inst", "job_i")], gp_blk: [job("gp_blk", "job_b")], gp_run: [job("gp_run", "job_r")] };
const progressFor = (jobId) => {
  const completed = jobId === "job_r" ? 10 : 40;
  return { job_id: jobId, total_unit_count: 40, completed_unit_count: completed, accepted_unit_count: completed, failed_unit_count: 0, review_unit_count: 0 };
};
const marker = (profileId, jobId, operationStatus) => ({
  profile_id: profileId,
  marker_path: "kotone-marker.json",
  state: "current",
  blockers: [],
  marker: { profile_id: profileId, job_id: jobId, operation_status: operationStatus, target_language: "th" },
});
const missingMarker = (profileId) => ({ profile_id: profileId, marker_path: "kotone-marker.json", state: "missing", blockers: [], marker: null });
const markers = { gp_inst: marker("gp_inst", "job_i", "verified"), gp_blk: marker("gp_blk", "job_b", "blocked") };
const characterRow = (profileId, speaker, extra = {}) => ({ profile_id: profileId, speaker_name: speaker, display_name_th: null, gender: "female", bio_th: "ประวัติ", personality_th: "ร่าเริง", analysis_confidence: "high", analysis_source: "ai_deep", evidence_count: 4, extract_source: "ai_proposed", user_verified: false, created_at: "x", updated_at: "x", ...extra });
const charactersByProfile = { gp_plain: [characterRow("gp_plain", "Luna", { evidence_count: 9 }), characterRow("gp_plain", "Sol")] };
let activeGeneration = null;
let startingGeneration = null;
let developerMode = false;
let uiLanguageSetting = englishMode ? "en" : "th";
let startCall = null;
const settings = () => ({ close_to_tray: true, keep_awake_during_translation: true, developer_mode: developerMode, ui_language: uiLanguageSetting, theme: "system" });
const reportFor = (requested) => ({
  analysis_id: "analysis-x",
  canonical_path: requested,
  identity: { root_dir: "C:\\Games\\Plain Game", name: "Plain Game" },
  engine: { detected_engine: "renpy", confidence: "high", evidence: [] },
  executable: { canonical_path: requested, filename: "Game.exe", architecture: "x64" },
  safety: { classification: "safe_offline", risk_signals: [] },
  capabilities: { static_patch: "candidate", game_bridge: "manual_review", overlay: "available" },
  translation_support: "ready",
  warnings: [],
});

const tauriListeners = new Map();
const invokeCalls = [];
const unknownCommands = [];
let versionReads = 0;
const responses = {
  get_app_settings: () => settings(),
  set_app_settings: ({ update }) => {
    if ("developerMode" in update) developerMode = Boolean(update.developerMode);
    if ("uiLanguage" in update) uiLanguageSetting = update.uiLanguage;
    return settings();
  },
  get_runtime_readiness: () => ({
    runtime_state: runtime.state === "running" ? "running" : runtime.state === "failed" ? "health_failed" : installedModels.has(persistedModelId) ? "installed_not_loaded" : "setup_required",
    model_state: runtime.state === "stopped" ? "not_loaded" : "loaded",
    api_health: runtime.state === "running" ? "healthy" : "unreachable",
    health_ok: runtime.state === "running",
    status_detail: "test readiness",
  }),
  get_active_ai_source: () => ({ source_kind: "none" }),
  clear_active_ai_source: () => ({ source_kind: "none" }),
  list_models: () => [GEMMA, QWEN].map(catalogModel),
  get_active_model: () => activeSelection(persistedModelId),
  set_active_model: ({ modelId }) => { persistedModelId = modelId; return activeSelection(modelId); },
  set_runtime_setup_model: ({ modelId }) => ({ selected_model: { model_id: modelId } }),
  open_runtime_setup_window: () => null,
  start_installed_runtime: () => { startCall = deferred(); return startCall.promise; },
  get_model_runtime_status: () => runtimeStatusFor(persistedModelId),
  get_model_runtime_status_for_model: ({ modelId }) => runtimeStatusFor(modelId),
  get_k4_static_pipeline_status: () => k4Status(),
  list_curated_cloud_models: () => [{ provider_kind: "openai", provider_label: "OpenAI", models: [{ provider_kind: "openai", model_id: "gpt-test", display_name: "GPT Test" }] }],
  list_configured_cloud_providers: () => CLOUD_PROVIDER_KINDS.map((kind) => ({ provider_kind: kind, configured: kind === "openai", key_fingerprint: kind === "openai" ? KEY_FINGERPRINT : null })),
  // The saved key's check, answered by the stub: nothing reaches a provider.
  refresh_saved_cloud_provider_models: ({ providerKind }) => ({ provider_kind: providerKind, auth_status: "passed", reachable: true, tested_endpoint_or_model: CLOUD_ENDPOINT, latency_ms: 120, usage_summary: null, sanitized_error_code: null, sanitized_error_message: null, key_fingerprint: KEY_FINGERPRINT, available_model_ids: ["gpt-test"] }),
  get_app_storage_stats: () => ({ app_local_data_dir: DATA_DIR, total_bytes: 1610612736, ai_runtime_bytes: 104857600, model_bytes: 1073741824, translation_cache_bytes: 2048, skipped_entries: 2 }),
  // The translation database has no file, as with an in-memory database.
  get_app_storage_diagnostics: () => ({ app_local_data_dir: DATA_DIR, cache: { database_path: null, integrity_check: "ok", connection_autocommit: true, profile_count: 4, translation_job_count: 3, character_metadata_count: 1, durable_profile_count: 4, durable_translation_job_count: 3, durable_character_metadata_count: 1, durable_read_error: null } }),
  clear_translation_cache: () => ({ removed_rows: 3 }),
  get_third_party_notices: () => NOTICES,
  get_active_k4_generation: ({ includeStarting } = {}) => (includeStarting ? activeGeneration || startingGeneration : activeGeneration),
  list_game_profiles: () => profiles,
  get_game_profile_patch_marker_status: ({ profileId }) => markers[profileId] || missingMarker(profileId),
  list_translation_jobs: ({ profileId } = {}) => jobs[profileId] || [],
  get_translation_job_progress: ({ jobId }) => progressFor(jobId),
  get_k4_static_patch_artifact_status: ({ jobId }) => ({ job: job("gp_x", jobId), artifact_ready: false, artifact_root: "C:\\Kotone\\artifacts", manifest_path: "C:\\Kotone\\artifacts\\manifest.json", manifest: null, blockers: [] }),
  get_k4_translation_install_status: () => ({ active: null, last_result: null }),
  list_character_metadata: ({ profileId }) => charactersByProfile[profileId] || [],
  upsert_character_metadata: ({ metadata }) => {
    charactersByProfile[metadata.profileId] = charactersByProfile[metadata.profileId].map((row) => (row.speaker_name === metadata.speakerName
      ? { ...row, display_name_th: metadata.displayNameTh, gender: metadata.gender, user_verified: metadata.userVerified }
      : row));
    return charactersByProfile[metadata.profileId];
  },
  get_game_setup_facts: ({ profileId }) => ({ profile_id: profileId, characters_analyzed_at: "2026-11-16 09:00:00", character_review: "reviewed" }),
  list_game_covers: () => [],
  ensure_game_cover: ({ profileId }) => ({ profile_id: profileId, file_path: null, source: "none_found", updated_at: "2026-11-16 10:00:00" }),
  analyze_game_path: ({ path: requested }) => reportFor(requested),
  cancel_game_analysis: () => null,
  // A translation of the game started in another window after the check began.
  relink_game_profile: () => { throw "Pause this game's translation before checking the game again [K4_GENERATION_ALREADY_RUNNING]"; },
};
const windowHandlers = new Map();
globalThis.window = {
  __TAURI__: {
    core: {
      invoke: async (cmd, payload = {}) => {
        invokeCalls.push({ cmd, payload });
        if (cmd in responses) return responses[cmd](payload);
        unknownCommands.push(cmd);
        throw new Error(`stub: ${cmd} not implemented`);
      },
      convertFileSrc: (p) => `http://asset.localhost/${encodeURIComponent(p)}`,
    },
    window: { getCurrentWindow: () => ({}) },
    event: { listen: async (name, fn) => { tauriListeners.set(name, fn); return () => {}; } },
    app: { getVersion: async () => { versionReads += 1; return STUB_VERSION; } },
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
// A disabled or hidden control cannot be pressed, as in a browser; pressing one gives it focus first.
const click = async (element) => {
  if (element.disabled || !element.checkVisibility()) return false;
  element.focus();
  element.fire("click");
  await settle();
  return true;
};
const pressCtrl = async (key) => {
  let prevented = false;
  for (const fn of docListeners.get("keydown") || []) fn({ key, ctrlKey: true, defaultPrevented: false, preventDefault() { prevented = true; } });
  await settle();
  return prevented;
};
const emit = async (event, payload) => { tauriListeners.get(event)({ payload }); await settle(); };
const calls = (cmd) => invokeCalls.filter((c) => c.cmd === cmd);
const activePage = () => pages.find((page) => page.classList.contains("active"))?.id;
const navButton = (page) => navButtons.find((button) => button.dataset.page === page);
const descendants = (node) => [node, ...node.children.flatMap((child) => (child instanceof FakeElement ? descendants(child) : []))];
const cardRoot = (id) => el("#game-library-list").children.find((item) => item.dataset.profileId === id);
const cardPart = (id, className) => (cardRoot(id) ? descendants(cardRoot(id)).find((node) => node.classList?.contains(className)) : undefined);
const cardButton = (id, action) => (cardRoot(id) ? descendants(cardRoot(id)).find((node) => node.dataset?.action === action) : undefined);
const openLibrary = async () => click(navButton("library"));
const openGame = async (id) => { await openLibrary(); await click(cardButton(id, "open")); };
const shown = (selector) => !el(selector).classList.contains("hidden");
const setDeveloperMode = async (enabled) => { developerToggle.checked = enabled; developerToggle.fire("change"); await settle(); };
const setLanguage = async (language) => { languageSelect.value = language; languageSelect.fire("change"); await settle(); };

const dialogue = el("#kotone-dialogue");
const dialogueChoices = () => el("#kotone-dialogue-choices").children;
const dialogueChoice = (id) => dialogueChoices().find((button) => button.dataset.choice === id);
const answerDialogue = async (id) => {
  const button = dialogueChoice(id);
  if (!dialogue.open || !button) throw new Error(`No open dialogue with the choice "${id}"`);
  button.fire("click");
  await settle();
};
// Esc on a modal dialog: the browser fires cancel and, unless a handler prevents it, closes it.
const pressDialogEscape = async (dialog) => {
  let prevented = false;
  dialog.fire("cancel", { preventDefault() { prevented = true; } });
  if (!prevented) dialog.close();
  await settle();
};

// The AI page's three actions that show now.
const AI_ACTION_BUTTONS = { setup: "#btn-open-setup", start: "#btn-reconnect", stop: "#btn-stop-ai", check: "#btn-check-health" };
const aiActions = () => Object.entries(AI_ACTION_BUTTONS).filter(([, selector]) => shown(selector)).map(([name]) => name).join(",");
const aiFacts = () => el("#ai-model-facts").children.map((item) => `${item.textContent}${item.classList.contains("cc-ai-badge") ? " [badge]" : ""}`).join(" | ");
const aiSays = () => `${el("#ai-state").textContent} (${el("#ai-state").dataset.tone}) / reason="${shown("#ai-state-reason") ? el("#ai-state-reason").textContent : ""}" / actions=${aiActions()}`;
const modelPicker = () => descendants(el("#model-catalog-list")).find((node) => node.id === "model-selector");
const modelOption = (modelId) => descendants(el("#model-catalog-list")).find((node) => node.dataset?.modelId === modelId);
const downloadCalls = () => invokeCalls.filter((c) => /download|start_runtime_setup/.test(c.cmd)).map((c) => c.cmd);

// Every text these pages show now, with the titles and labels people hear: the Thai run allows no
// English words, the English run no Thai. Model, provider and game names, paths and the version
// read the same in both. The Developer page's runtime facts and the SQLite check show the backend's
// own values for developers and are left out.
const LANGUAGE_PAGES = ["model", "settings", "developer"];
const TECHNICAL_VALUE_IDS = new Set([...DEVELOPER_FACT_IDS.filter((id) => id !== "model-context"), "app-data-sqlite-status"]);
const SHOWN_ATTRIBUTES = ["aria-label", "title", "placeholder", "aria-valuetext"];
const NAMES = [
  ...Object.values(MODEL_FACTS).flatMap((facts) => [`${facts.name} Q4_K_M`, facts.name]),
  "GPT Test", "OpenAI", "D:\\KotoneData", `v${STUB_VERSION}`, STUB_VERSION, KEY_FINGERPRINT, CLOUD_ENDPOINT,
];
const SHARED_NAMES = /\b(?:AI|API|CPU|GPU|Kotone|Windows|Credential|Manager|SQLite|OpenAI|Google|Gemini|Colab|Drive|DeepSeek|Qwen|Claude|[KMG]?B)\b/g;
const THAI = /[฀-๿]/;
const pageOf = (node) => { for (let item = node; item; item = item.container || item.parentNode) if (item.isPage) return item.id.slice("page-".length); return null; };
const languageProblems = [];
function probeLanguage(moment) {
  for (const node of created) {
    if (!LANGUAGE_PAGES.includes(pageOf(node)) || TECHNICAL_VALUE_IDS.has(node.id) || !node.checkVisibility()) continue;
    for (const text of [node.textContent, ...SHOWN_ATTRIBUTES.map((name) => node.getAttribute(name))]) {
      if (!text) continue;
      const wrong = englishMode
        ? THAI.test(text)
        : /[A-Za-z]/.test(NAMES.reduce((rest, name) => rest.split(name).join(" "), text).replace(SHARED_NAMES, " "));
      if (wrong) languageProblems.push(`${moment}: ${node.id || node.selector} "${text}"`);
    }
  }
}
const CLOUD_TEXT = /cloud|คลาวด์|OpenAI|Gemini|DeepSeek|Claude/i;
// The choice of the AI that translates games offers Gemini and Colab to everyone; keys and models
// of any other provider stay on the Developer page.
const insideEngineChoice = (node) => { for (let item = node; item; item = item.container || item.parentNode) if (item.id === "ai-engine") return true; return false; };
const visibleCloudUi = () => created.filter((node) => node.checkVisibility() && !insideEngineChoice(node) && (
  CLOUD_TEXT.test(node.textContent)
  || SHOWN_ATTRIBUTES.some((name) => CLOUD_TEXT.test(node.getAttribute(name) || ""))
  || [...node.attributes.keys()].some((name) => name.startsWith("data-cloud"))
)).map((node) => node.id || node.selector);

const { t } = await import(pathToFileURL(path.join(root, "src", "i18n.js")).href);
await import(pathToFileURL(path.join(root, "src", "control-center.js")).href);
for (const fn of windowHandlers.get("DOMContentLoaded") || []) await fn();
await settle();

const prefix = englishMode ? "English: " : "";
const named = (name) => `${prefix}${name}`;

// ===== Startup, without developer mode =====
check(named("The version shown comes from getVersion"), versionReads > 0 && el("#app-version-sidebar").textContent === STUB_VERSION && el("#app-version-about").textContent === `v${STUB_VERSION}`, `${el("#app-version-sidebar").textContent} / ${el("#app-version-about").textContent}`);
check(named("Without developer mode the Developer rail item and the Settings technical rows are hidden"), !navButton("developer").checkVisibility() && technicalDetails.classList.contains("hidden"));
for (const key of ["7", "8"]) {
  const prevented = await pressCtrl(key);
  check(named(`Ctrl+${key} is ignored without developer mode`), !prevented && activePage() === "page-library", `${prevented} / ${activePage()}`);
}
navButton("developer").fire("click");
await settle();
check(named("A Developer rail click is refused without developer mode"), activePage() === "page-library" && !pageByName("developer").checkVisibility(), activePage());

// ===== AI page: not installed =====
await click(navButton("model"));
check(named("The AI page opens"), activePage() === "page-model");
check(named("The AI page names the chosen model plainly with its size and the measured recommendation"), el("#ai-model-name").textContent === "Gemma 4 E4B" && aiFacts() === `${t("ai.size", { size: "4.7 GB" })} | ${t("ai.recommended")} [badge]`, `${el("#ai-model-name").textContent} / ${aiFacts()}`);
check(named("Not installed: the plain state, Set up as the main action and Check again"), el("#ai-state").textContent === t("ai.state.missing") && el("#ai-state").dataset.tone === "warning" && !shown("#ai-state-reason") && aiActions() === "setup,check" && el("#btn-open-setup").textContent === t("ai.action.setup") && el("#btn-open-setup").classList.contains("cc-btn-primary"), aiSays());
probeLanguage("AI page, not installed");
check(named("The AI page offers the AIs that translate games, and no other cloud provider"), descendants(el("#ai-engine")).filter((node) => node.type === "radio").map((node) => node.value).join(",") === "local,gemini,colab", descendants(el("#ai-engine")).map((node) => node.value || "").join(","));
check(named("No other cloud provider UI shows on the AI page without developer mode"), visibleCloudUi().length === 0, visibleCloudUi().join(", "));
await click(el("#btn-open-setup"));
check(named("Set up opens the setup window for the chosen model"), JSON.stringify(calls("set_runtime_setup_model").at(-1)?.payload) === JSON.stringify({ modelId: GEMMA }) && JSON.stringify(calls("open_runtime_setup_window").at(-1)?.payload) === JSON.stringify({ modelId: GEMMA }), JSON.stringify(calls("open_runtime_setup_window").at(-1)?.payload));

// The model list: choosing Qwen makes it the model translations use and the setup target.
await click(modelPicker());
const options = descendants(el("#model-catalog-list")).filter((node) => node.getAttribute("role") === "option");
check(named("The model list offers both models by plain name, the chosen one selected"), options.length === 2 && options.map((option) => option.children[0].textContent).join(",") === "Gemma 4 E4B,Qwen3 4B Instruct" && modelOption(GEMMA).getAttribute("aria-selected") === "true" && modelOption(QWEN).getAttribute("aria-selected") === "false", options.map((option) => option.children[0]?.textContent).join(","));
check(named("Each option says its size, the recommendation and whether it is installed"), descendants(modelOption(GEMMA)).filter((node) => node.parentNode?.classList.contains("cc-model-option-meta")).map((node) => node.textContent).join(" | ") === `${t("ai.size", { size: "4.7 GB" })} | ${t("ai.recommended")} | ${t("ai.notInstalled")}`, descendants(modelOption(GEMMA)).map((node) => node.textContent).join(" | "));
probeLanguage("AI page, model list open");
const switchCallsBefore = invokeCalls.length;
await click(modelOption(QWEN));
const switchCalls = invokeCalls.slice(switchCallsBefore).map((c) => `${c.cmd}${c.payload.modelId ? `:${c.payload.modelId}` : ""}`);
check(named("Choosing Qwen stops the cloud choice and sets the model and the setup target"), ["clear_active_ai_source", `set_active_model:${QWEN}`, `set_runtime_setup_model:${QWEN}`].every((call) => switchCalls.includes(call)) && !switchCalls.includes("start_installed_runtime"), switchCalls.join(","));
check(named("The page then shows Qwen, without the recommendation, as not installed"), el("#ai-model-name").textContent === "Qwen3 4B Instruct" && aiFacts() === t("ai.size", { size: "2.5 GB" }) && el("#ai-state").textContent === t("ai.state.missing") && aiActions() === "setup,check", `${el("#ai-model-name").textContent} / ${aiFacts()} / ${aiSays()}`);
await click(el("#btn-open-setup"));
check(named("Set up after choosing Qwen opens the setup window for Qwen"), JSON.stringify(calls("open_runtime_setup_window").at(-1)?.payload) === JSON.stringify({ modelId: QWEN }) && calls("set_runtime_setup_model").at(-1)?.payload.modelId === QWEN);
await click(modelPicker());
await click(modelOption(GEMMA));
check(named("Choosing Gemma again brings it back"), persistedModelId === GEMMA && el("#ai-model-name").textContent === "Gemma 4 E4B", persistedModelId);

// ===== Installed and stopped =====
installedModels.add(GEMMA);
await emit("runtime-setup-finished", null);
check(named("Installed and stopped: starts when needed, offers Start the AI now and Check again"), el("#ai-state").textContent === t("ai.state.installed") && el("#ai-state").dataset.tone === "success" && aiActions() === "start,check" && !shown("#ai-state-reason"), aiSays());
probeLanguage("AI page, installed");

// ===== Starting, then running =====
const startCallsBefore = calls("start_installed_runtime").length;
await click(el("#btn-reconnect"));
check(named("While the AI starts the page says so and offers no action"), el("#ai-state").textContent === t("ai.state.starting") && aiActions() === "", aiSays());
check(named("The pressed Start button went away, so focus moved to the AI section heading"), document.activeElement === el("#ai-current-title"), document.activeElement?.selector);
const startPath = invokeCalls.slice(invokeCalls.findLastIndex((c) => c.cmd === "set_active_model")).map((c) => c.cmd).slice(0, 3).join(",");
check(named("Start the AI now uses the existing start path once"), calls("start_installed_runtime").length === startCallsBefore + 1 && startPath === "set_active_model,set_runtime_setup_model,start_installed_runtime" && calls("set_active_model").at(-1).payload.modelId === GEMMA, startPath);
probeLanguage("AI page, starting");
runtime.state = "running";
startCall.resolve(null);
await settle();
check(named("Running: on the graphics card, with Stop and Check again"), el("#ai-state").textContent === t("ai.state.runningGpu") && el("#ai-state").dataset.tone === "success" && aiActions() === "stop,check", aiSays());
check(named("The start path ran once and nothing was downloaded"), calls("start_installed_runtime").length === startCallsBefore + 1 && downloadCalls().length === 0, downloadCalls().join(","));
probeLanguage("AI page, running");
const stopsBefore = calls("clear_active_ai_source").length;
runtime.state = "stopped";
await click(el("#btn-stop-ai"));
check(named("Stop AI now stops it and the page offers Start again"), calls("clear_active_ai_source").length === stopsBefore + 1 && aiActions() === "start,check", aiSays());

// ===== Problem: running without answering, and a start that failed =====
runtime.state = "failed";
await click(el("#btn-check-health"));
check(named("A running AI that does not answer is a problem with its plain reason and all three actions"), el("#ai-state").textContent === t("ai.state.problem") && el("#ai-state").dataset.tone === "danger" && el("#ai-state-reason").textContent === t("ai.reason.notResponding") && shown("#ai-state-reason") && aiActions() === "setup,start,check" && el("#btn-open-setup").textContent === t("ai.action.setupAgain") && !el("#btn-open-setup").classList.contains("cc-btn-primary"), aiSays());
probeLanguage("AI page, not answering");
runtime.state = "stopped";
await click(el("#btn-check-health"));
await click(el("#btn-reconnect"));
startCall.reject("Pause or finish the translation before changing the AI model. [AI_SOURCE_LOCKED_DURING_TRANSLATION]");
await settle();
check(named("A start that failed says why in plain words and offers set up, start and Check again"), el("#ai-state").textContent === t("ai.state.problem") && el("#ai-state-reason").textContent === t("ai.reason.startFailed", { reason: t("error.aiSourceLocked") }) && aiActions() === "setup,start,check", aiSays());
probeLanguage("AI page, start failed");
await click(el("#btn-check-health"));
check(named("Check again forgets the failed start"), el("#ai-state").textContent === t("ai.state.installed") && aiActions() === "start,check", aiSays());

// ===== Starting because a translation starts the AI =====
await openLibrary();
startingGeneration = { profile_id: "gp_plain", job_id: "", game_name: "Plain Game", completed: 0, total: 0, status: "starting" };
await click(el("#btn-refresh-game-library"));
await click(navButton("model"));
check(named("While a translation starts the AI the page says it starts, with Check again only"), el("#ai-state").textContent === t("ai.state.starting") && aiActions() === "check", aiSays());
startingGeneration = null;
await openLibrary();
await click(el("#btn-refresh-game-library"));
await click(navButton("model"));
check(named("After the translation start the page shows the AI as installed again"), el("#ai-state").textContent === t("ai.state.installed"), aiSays());
check(named("No step on the AI page asked for a download"), downloadCalls().length === 0, downloadCalls().join(","));

// ===== Settings without developer mode =====
await click(navButton("settings"));
check(named("Settings shows the data on disk in plain rows"), el("#app-data-total").textContent === "1.5 GB" && el("#app-data-runtime").textContent === "100.0 MB" && el("#app-data-cache").textContent === "2.0 KB" && el("#app-data-path").textContent === "D:\\KotoneData", ["#app-data-total", "#app-data-runtime", "#app-data-cache", "#app-data-path"].map((s) => el(s).textContent).join(" / "));
check(named("The technical rows stay hidden without developer mode"), technicalDetails.classList.contains("hidden") && TECHNICAL_ROW_IDS.every((id) => !el(`#${id}`).checkVisibility()));
check(named("No cloud provider UI shows on the Settings page"), visibleCloudUi().length === 0, visibleCloudUi().join(", "));
probeLanguage("Settings");
await click(el("#btn-clear-cache"));
check(named("Clear asks plainly first, with Cancel as the safe choice"), dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmClearCache") && dialogueChoices().map((b) => b.dataset.choice).join(",") === "clear,cancel" && document.activeElement === dialogueChoice("cancel"), el("#kotone-dialogue-message").textContent);
await answerDialogue("clear");
check(named("Clearing reports the plain result"), calls("clear_translation_cache").length === 1 && el("#clear-cache-result").textContent === t("settings.clearCacheResult", { count: 3 }) && shown("#clear-cache-result"), el("#clear-cache-result").textContent);
probeLanguage("Settings, cache cleared");
const licensesButton = el("#btn-show-licenses");
await click(licensesButton);
check(named("Licenses opens the notices"), licensesDialog.open && el("#licenses-text").textContent === NOTICES);
check(named("Ctrl+digit leaves the page alone while the licenses dialog is open"), !(await pressCtrl("1")) && activePage() === "page-settings", activePage());
el("#btn-close-licenses").focus();
await pressDialogEscape(licensesDialog);
check(named("Esc closes the licenses dialog and focus returns to its button"), !licensesDialog.open && document.activeElement === licensesButton, document.activeElement?.selector);
await click(licensesButton);
await click(el("#btn-close-licenses"));
check(named("Close also returns focus to the Licenses button"), !licensesDialog.open && document.activeElement === licensesButton, document.activeElement?.selector);

// ===== Developer mode =====
await setDeveloperMode(true);
check(named("Developer mode shows the Developer rail item and the technical rows"), navButton("developer").checkVisibility() && TECHNICAL_ROW_IDS.every((id) => el(`#${id}`).checkVisibility()) && el("#app-data-sqlite-path").textContent === t("settings.dataNoDatabaseFile") && el("#app-data-models").textContent === "1.0 GB", el("#app-data-sqlite-path").textContent);
probeLanguage("Settings, developer mode");
check(named("Ctrl+8 opens the Developer page at the cloud chat test"), (await pressCtrl("8")) && activePage() === "page-developer" && navButton("developer").classList.contains("active") && document.activeElement === el("#developer-cloud-chat-title"), `${activePage()} / ${document.activeElement?.selector}`);
check(named("Ctrl+7 opens it at the local chat test"), (await pressCtrl("7")) && activePage() === "page-developer" && document.activeElement === el("#developer-local-chat-title"), document.activeElement?.selector);
const badge = (kind) => el(`[data-cloud-status="${kind}"]`);
check(named("The cloud provider cards show on the Developer page in plain words"), badge("openai").checkVisibility() && badge("openai").textContent === t("developer.cloud.status.passed") && calls("refresh_saved_cloud_provider_models").every((c) => c.payload.providerKind === "openai") && CLOUD_PROVIDER_KINDS.slice(1).every((kind) => badge(kind).textContent === t("developer.cloud.notConfigured")) && el('[data-cloud-key-chip="openai"]').textContent === t("developer.cloud.savedKey", { fingerprint: KEY_FINGERPRINT }), CLOUD_PROVIDER_KINDS.map((kind) => badge(kind).textContent).join(" | "));
check(named("The technical runtime facts are on the Developer page"), el("#runtime-status").checkVisibility() && el("#runtime-status").textContent.startsWith("installed_not_loaded") && el("#model-setup-selection").textContent === "Gemma 4 E4B Q4_K_M" && el("#model-state").textContent === "not_loaded / not_running / unknown", `${el("#runtime-status").textContent} / ${el("#model-setup-selection").textContent} / ${el("#model-state").textContent}`);
probeLanguage("Developer page");
await click(navButton("model"));
check(named("Even in developer mode the AI page offers no other cloud provider"), visibleCloudUi().length === 0, visibleCloudUi().join(", "));
await click(navButton("developer"));
await setDeveloperMode(false);
check(named("Turning developer mode off on the Developer page leaves it for the Library"), activePage() === "page-library" && !navButton("developer").checkVisibility() && technicalDetails.classList.contains("hidden"), activePage());
check(named("Ctrl+8 is ignored again once developer mode is off"), !(await pressCtrl("8")) && activePage() === "page-library", activePage());

if (!englishMode) {
  // ===== A failed final file check counts as Kotone files with a problem =====
  await click(el("#btn-refresh-game-library"));
  check("A blocked install record's card says the install has a problem and offers Install", cardPart("gp_blk", "cc-chip")?.textContent === t("gameCard.state.installProblem") && cardPart("gp_blk", "cc-chip")?.dataset.tone === "warning" && cardButton("gp_blk", "primary")?.dataset.cardAction === "install", `${cardPart("gp_blk", "cc-chip")?.textContent} / ${cardPart("gp_blk", "cc-chip")?.dataset.tone} / ${cardButton("gp_blk", "primary")?.dataset.cardAction}`);
  await openGame("gp_blk");
  const blockedInstallRow = el("#game-setup-checklist").children.find((row) => row.dataset.item === "install");
  const rowValue = (row) => descendants(row).find((node) => node.classList.contains("cc-setup-value"))?.textContent;
  check("The Game page and its checklist say the same", el("#k4-run-state").textContent === t("gameCard.state.installProblem") && blockedInstallRow?.dataset.state === "problem" && rowValue(blockedInstallRow) === t("setup.install.partial"), `${el("#k4-run-state").textContent} / ${blockedInstallRow?.dataset.state} / ${rowValue(blockedInstallRow)}`);

  // ===== A character's Thai name and gender =====
  await openGame("gp_plain");
  const characterCard = (speaker) => descendants(el("#game-characters")).find((node) => node.classList.contains("cc-character-item") && node.getAttribute("aria-label") === speaker);
  const characterPart = (speaker, predicate) => descendants(characterCard(speaker)).find(predicate);
  const nameField = (speaker) => characterPart(speaker, (node) => node.dataset.characterField === "name");
  const genderField = (speaker) => characterPart(speaker, (node) => node.dataset.characterField === "gender");
  const cardButtonOf = (speaker, action) => characterPart(speaker, (node) => node.dataset.action === action);
  check("A character's card offers its Thai name and the gender that was found", nameField("Luna").value === "" && genderField("Luna").value === "female" && genderField("Luna").children.map((option) => option.value).join(",") === "unknown,male,female,narrator", `${nameField("Luna").value} / ${genderField("Luna").value}`);
  nameField("Luna").value = "ลูน่า ";
  nameField("Luna").fire("input");
  genderField("Luna").value = "male";
  genderField("Luna").fire("change");
  await setLanguage("en");
  await setLanguage("th");
  check("What the user typed survives a redraw", nameField("Luna").value === "ลูน่า " && genderField("Luna").value === "male", `${nameField("Luna").value} / ${genderField("Luna").value}`);
  await click(cardButtonOf("Luna", "confirm"));
  const savedCharacter = calls("upsert_character_metadata").at(-1)?.payload.metadata;
  check("Confirm saves the typed name and the chosen gender", savedCharacter?.speakerName === "Luna" && savedCharacter.displayNameTh === "ลูน่า" && savedCharacter.gender === "male" && savedCharacter.userVerified === true, JSON.stringify(savedCharacter));
  check("The saved card shows them as checked, and the next character has the focus", characterCard("Luna").dataset.verified === "true" && nameField("Luna").value === "ลูน่า" && document.activeElement === el(`[data-character-index="1"] [data-character-field="name"]`), `${characterCard("Luna").dataset.verified} / ${nameField("Luna").value}`);
  nameField("Luna").value = "";
  nameField("Luna").fire("input");
  await click(cardButtonOf("Luna", "confirm"));
  check("A cleared name is saved as no name", calls("upsert_character_metadata").at(-1)?.payload.metadata.displayNameTh === null);

  // ===== Removing a game whose translation is installed =====
  await openLibrary();
  await click(cardButton("gp_inst", "menu"));
  await click(cardButton("gp_inst", "remove"));
  check("The library-only removal says the game stays translated and its saved lines are deleted", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmRemoveGameInstalled", { name: "Installed Game" }) && el("#kotone-dialogue-message").textContent.includes("บรรทัดที่แปลไว้จะถูกลบ"), el("#kotone-dialogue-message").textContent);
  await answerDialogue("cancel");

  // ===== Analyze again and Locate game wait while the game translates =====
  activeGeneration = { profile_id: "gp_run", job_id: "job_r", game_name: "Moved Game", completed: 10, total: 40, status: "running" };
  await click(el("#btn-refresh-game-library"));
  check("The translating game's card shows its progress with a label", cardPart("gp_run", "cc-chip")?.textContent !== undefined && descendants(cardRoot("gp_run")).find((node) => node.getAttribute("aria-valuenow") !== null)?.getAttribute("aria-label") === t("gameCard.progress", { name: "Moved Game" }));
  await openGame("gp_run");
  await emit("k4-generation-progress", { profile_id: "gp_run", job_id: "job_r", status: "running", checkpoint: "translation_in_progress", requested_unit_count: 40, completed_unit_count: 10, accepted_unit_count: 10, failed_unit_count: 0 });
  const reanalyze = el("#btn-game-reanalyze");
  const locate = () => descendants(el("#game-setup-checklist")).find((node) => node.dataset?.setupAction === "locate");
  check("Analyze again waits with its plain reason linked to it while the game translates", reanalyze.disabled && reanalyze.getAttribute("aria-describedby") === "game-relink-reason" && shown("#game-relink-reason") && el("#game-relink-reason").textContent === t("game.relinkBlocked.translating"), `${reanalyze.disabled} / ${reanalyze.getAttribute("aria-describedby")} / ${el("#game-relink-reason").textContent}`);
  check("Locate game in the checklist waits with the same reason", locate()?.disabled && locate()?.getAttribute("aria-describedby") === "game-relink-reason", `${locate()?.disabled} / ${locate()?.getAttribute("aria-describedby")}`);

  // ===== A language switch draws every script-set text again =====
  const progressShell = el("#k4-run-progress-shell");
  const thaiValueText = progressShell.getAttribute("aria-valuetext");
  await setLanguage("en");
  const englishValueText = progressShell.getAttribute("aria-valuetext");
  check("The progress bar's spoken value switches to English", Boolean(thaiValueText) && THAI.test(thaiValueText) && Boolean(englishValueText) && !THAI.test(englishValueText), `${thaiValueText} -> ${englishValueText}`);
  const checklistTexts = descendants(el("#game-setup-checklist")).filter((node) => node.getAttribute("data-i18n"));
  check("Every checklist text switches to English", checklistTexts.length > 0 && checklistTexts.every((node) => node.textContent === t(node.getAttribute("data-i18n"), JSON.parse(node.getAttribute("data-i18n-params") || "{}")) && !THAI.test(node.textContent)), checklistTexts.map((node) => node.textContent).join(" | "));
  check("The waiting reason switches to English", el("#game-relink-reason").textContent === t("game.relinkBlocked.translating") && !THAI.test(el("#game-relink-reason").textContent), el("#game-relink-reason").textContent);
  const cardProgress = descendants(cardRoot("gp_run")).find((node) => node.getAttribute("aria-valuenow") !== null);
  check("The Library card's progress label switches to English", cardProgress?.getAttribute("aria-label") === t("gameCard.progress", { name: "Moved Game" }) && !THAI.test(cardProgress?.getAttribute("aria-label") || ""), cardProgress?.getAttribute("aria-label"));
  check("The AI page and Settings texts switch to English", el("#ai-state").textContent === t("ai.state.installed") && !THAI.test(el("#ai-state").textContent) && el("#clear-cache-result").textContent === t("settings.clearCacheResult", { count: 3 }) && !THAI.test(el("#clear-cache-result").textContent) && el("#app-data-sqlite-path").textContent === t("settings.dataNoDatabaseFile"), `${el("#ai-state").textContent} / ${el("#clear-cache-result").textContent} / ${el("#app-data-sqlite-path").textContent}`);

  // ===== Analyze again after the translation stops, and a refusal in plain words =====
  activeGeneration = null;
  await emit("k4-generation-progress", { profile_id: "gp_run", job_id: "job_r", status: "stopped", checkpoint: "translation_checkpoint_saved", requested_unit_count: 40, completed_unit_count: 10, accepted_unit_count: 10, failed_unit_count: 0 });
  check("Analyze again can run again once the translation stopped", !reanalyze.disabled && reanalyze.getAttribute("aria-describedby") === null && !shown("#game-relink-reason") && locate() && !locate().disabled && locate().getAttribute("aria-describedby") === null, `${reanalyze.disabled} / ${reanalyze.getAttribute("aria-describedby")} / locate ${locate()?.disabled}`);

  // ===== A translation stopped by a failure, seen only through its progress event =====
  // A window that reattached never receives the start request's rejection; the event carries the
  // backend's raw cause, which is not shown outside developer mode.
  const rawCause = "error sending request for url (http://127.0.0.1:8080/v1/chat/completions): connection closed before message completed";
  await emit("k4-generation-progress", { profile_id: "gp_run", job_id: "job_r", status: "stopped", checkpoint: "translation_checkpoint_saved", requested_unit_count: 40, completed_unit_count: 10, accepted_unit_count: 10, failed_unit_count: 0, last_error: rawCause });
  const runError = () => el("#status-last-error").textContent;
  check("An interrupted run seen only through its event says so plainly in English, without the raw cause", shown("#status-last-error") && runError() === t("error.translationInterrupted") && !THAI.test(runError()) && !runError().includes("127.0.0.1"), runError());
  await setLanguage("th");
  check("The interrupted run's explanation switches to Thai with the language", runError() === t("error.translationInterrupted") && THAI.test(runError()) && !runError().includes("127.0.0.1"), runError());
  await setLanguage("en");
  await openGame("gp_plain");
  await click(el("#btn-game-reanalyze"));
  check("A check refused because the game started translating says so in plain words", calls("relink_game_profile").length === 1 && el("#wizard-check-status").textContent === t("wizard.check.relinkFailed", { reason: t("error.translationAlreadyRunning") }) && !/\[|K4_/.test(el("#wizard-check-status").textContent), el("#wizard-check-status").textContent);
  await click(el("#btn-wizard-close"));
  if (dialogue.open) await answerDialogue("leave");
  await openLibrary();
  await click(cardButton("gp_inst", "menu"));
  await click(cardButton("gp_inst", "remove"));
  check("In English the library-only removal says the same", el("#kotone-dialogue-message").textContent === t("kotone.confirmRemoveGameInstalled", { name: "Installed Game" }) && /stays in Thai, but the saved lines are deleted/.test(el("#kotone-dialogue-message").textContent), el("#kotone-dialogue-message").textContent);
  await answerDialogue("cancel");

  // ===== The same pages, started in English =====
  const english = spawnSync(process.execPath, [fileURLToPath(import.meta.url), root, "--english"], { encoding: "utf8" });
  for (const line of english.stdout.trim().split(/\r?\n/).filter((item) => /^(PASS|FAIL) /.test(item))) {
    const ok = line.startsWith("PASS ");
    const [name, detail = ""] = line.slice(5).split(" :: ");
    check(name, ok, detail);
  }
  check("The English run passed", english.status === 0, english.stderr.slice(0, 400));
}

check(named(englishMode ? "The AI, Settings and Developer pages show no Thai in English" : "The AI, Settings and Developer pages show no English chrome in Thai"), languageProblems.length === 0, languageProblems.slice(0, 8).join(" || "));
check(named("Every backend command the pages used has a stub"), unknownCommands.length === 0, [...new Set(unknownCommands)].join(","));
check(named("No inline style attribute is ever written"), styleWrites.length === 0, styleWrites.join(" | "));
const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection|TypeError|Missing UI text|Kotone dialogue/.test(line));
check(named("No reference errors, missing text or unhandled rejections"), referenceErrors.length === 0, referenceErrors.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
