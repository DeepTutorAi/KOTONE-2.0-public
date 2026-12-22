// Drives src/control-center.js as a real ES module with a stubbed DOM and Tauri bridge to check
// the D3 add-game wizard: the full path from choosing a game to playing it, an existing game
// found by the check, cancelling the check, a game Kotone cannot translate, the cover invitation,
// skipping characters, waiting for the local AI setup, the relink mode, Esc and Back, the Ctrl+digit
// guard and that no inline style attribute is ever written. With --reload it starts a fresh
// window over saved games and checks that Continue setup resumes at the step the facts give.
// Usage: node d3-wizard-scenarios.mjs <repoRoot> [--reload]
import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = process.argv[2] || fileURLToPath(new URL("../..", import.meta.url));
const reloadMode = process.argv.includes("--reload");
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
  closest() { return null; }
  contains(node) { return Boolean(node) && node.page === this.id; }
  checkVisibility() { return !this.classList.contains("hidden") && (!this.container || this.container.checkVisibility()); }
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
globalThis.document = {
  querySelector: el,
  querySelectorAll(sel) { if (sel === ".cc-nav-btn") return navButtons; if (sel === ".cc-page") return pages; return []; },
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
// The wizard sits outside the pages; its parts are visible only while it shows.
const wizardRoot = el("#add-game-wizard");
wizardRoot.classList.add("hidden");
el("#wizard-step-title").container = wizardRoot;

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const MOON_EXE = "\\\\?\\C:\\Games\\Moon Story\\MoonStory.exe";
const STAR_EXE = "C:\\Games\\Star Tale\\StarTale.exe";
const ONLINE_EXE = "C:\\Games\\Arena Online\\Arena.exe";
const UNREAL_FOLDER = "C:\\Games\\Unreal Thing";
const MOVED_FOLDER = "D:\\Moved\\Star Tale";
// The saved game that the backend recognizes in the checked folder, when its own folder is gone.
let movedFrom = null;
let relinkFails = false;

const makeProfile = (id, fields) => ({
  profile_id: id,
  display_name: fields.name,
  canonical_installation_path: fields.root,
  canonical_executable_path: fields.exe,
  executable_filename: "Game.exe",
  engine: fields.engine || "renpy",
  safety_classification: "safe_offline",
  capability_static_patch: "candidate",
  capability_game_bridge: "manual_review",
  capability_overlay: "available",
  preferred_delivery_mode: "auto",
  installation_status: "available",
  source_language_override: null,
  user_notes: null,
  last_seen_at: "2026-11-15T00:00:00Z",
  revision: fields.revision ?? 1,
  warnings: [],
});
const folderOf = (exe) => exe.slice(0, exe.lastIndexOf("\\"));
const reportFor = (requested) => {
  const base = (name, { engine = "rpg_maker", classification = "safe_offline", support = "ready", signals = [] } = {}) => ({
    analysis_id: `analysis-${name}`,
    canonical_path: requested,
    identity: { root_dir: requested.endsWith(".exe") ? folderOf(requested) : requested, name },
    engine: { detected_engine: engine, confidence: "high", evidence: [] },
    executable: { canonical_path: requested.endsWith(".exe") ? requested : `${requested}\\Game.exe`, filename: "Game.exe", architecture: "x64" },
    safety: { classification, risk_signals: signals },
    capabilities: { static_patch: "candidate", game_bridge: "manual_review", overlay: "available" },
    translation_support: support,
    warnings: [],
  });
  if (requested === ONLINE_EXE) {
    return base("Arena Online", { classification: "online_or_anti_cheat_risk", support: "unsafe_game", signals: [{ level: "blocking", name: "EasyAntiCheat", path: "EasyAntiCheat/eac.sys", reason: "found" }] });
  }
  if (requested === UNREAL_FOLDER) return base("Unreal Thing", { engine: "unreal", support: "engine_not_supported" });
  if (requested === STAR_EXE) return base("Star Tale");
  return base("Moon Story");
};

// Backend state.
let profiles = [];
const setupFacts = {};
const charactersByProfile = {};
const jobs = {};
const progressByJob = {};
const markers = {};
const covers = {};
const lastResults = {};
let aiInstalled = true;
let coverMode = "none_found";
let pickedExe = MOON_EXE;
let pickedFolder = UNREAL_FOLDER;
let activeGeneration = null;
let generationCall = null;
let installCall = null;
const analysisCalls = [];

// The model gate names the model as the catalog does, with its quantization tag; the wizard shows
// the plain name the AI page shows.
const activeModel = { model_id: "gemma-4-E4B-it-Q4_K_M", display_name: "Gemma 4 E4B Q4_K_M", provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp", source: "default", fallback_reason: null };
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
const job = (profileId, jobId) => ({ job_id: jobId, profile_id: profileId, job_state: "ready_for_translation", patch_build_state: "not_started", updated_at: "2026-11-15 10:00:00" });
const missingMarker = (profileId) => ({ profile_id: profileId, marker_path: "kotone-marker.json", state: "missing", blockers: [], marker: null });
const installedMarker = (profileId, jobId) => ({ profile_id: profileId, marker_path: "kotone-marker.json", state: "current", blockers: [], marker: { profile_id: profileId, job_id: jobId, operation_status: "verified", target_language: "th" } });
const coverFor = (profileId, source, filePath = null) => ({ profile_id: profileId, file_path: filePath, source, updated_at: "2026-11-15 10:00:00" });
const settings = () => ({ close_to_tray: true, keep_awake_during_translation: true, developer_mode: false, ui_language: "th", theme: "system" });

const tauriListeners = new Map();
const invokeCalls = [];
const responses = {
  get_runtime_readiness: () => ({ runtime_state: "stopped", model_state: "not_loaded", api_health: "unknown", health_ok: false, status_detail: "Runtime stopped" }),
  get_active_ai_source: () => ({ source_kind: "local", model_id: activeModel.model_id, display_name: activeModel.display_name }),
  get_active_k4_generation: () => activeGeneration,
  list_game_profiles: () => profiles,
  get_game_profile_patch_marker_status: ({ profileId }) => markers[profileId] || missingMarker(profileId),
  get_k4_static_pipeline_status: () => k4Status(),
  list_translation_jobs: ({ profileId } = {}) => jobs[profileId] || [],
  get_translation_job_progress: ({ jobId }) => progressByJob[jobId],
  get_k4_static_patch_artifact_status: ({ jobId }) => ({ job: job("gp_x", jobId), artifact_ready: false, artifact_root: "C:\\Kotone\\artifacts", manifest_path: "C:\\Kotone\\artifacts\\manifest.json", manifest: null, blockers: [] }),
  list_character_metadata: ({ profileId }) => charactersByProfile[profileId] || [],
  refresh_character_metadata_from_profile: ({ profileId }) => {
    setupFacts[profileId] = { ...setupFacts[profileId], characters_analyzed_at: "2026-11-15 10:00:00" };
    charactersByProfile[profileId] = charactersByProfile[profileId] || [characterRow(profileId, "Luna"), characterRow(profileId, "Sol")];
    return charactersByProfile[profileId];
  },
  get_game_setup_facts: ({ profileId }) => ({ profile_id: profileId, characters_analyzed_at: null, character_review: null, ...setupFacts[profileId] }),
  finish_character_review: ({ profileId, review }) => {
    setupFacts[profileId] = { ...setupFacts[profileId], character_review: review };
    return responses.get_game_setup_facts({ profileId });
  },
  get_app_settings: () => settings(),
  list_configured_cloud_providers: () => [],
  list_game_covers: () => Object.values(covers),
  ensure_game_cover: ({ profileId }) => {
    covers[profileId] = coverMode === "auto" ? coverFor(profileId, "auto", `C:\\Kotone\\covers\\${profileId}-auto.png`) : coverFor(profileId, "none_found");
    return covers[profileId];
  },
  choose_game_cover_file: ({ profileId }) => { covers[profileId] = coverFor(profileId, "user", `C:\\Kotone\\covers\\${profileId}-user.png`); return covers[profileId]; },
  reset_game_cover: ({ profileId }) => { covers[profileId] = coverFor(profileId, "none_found"); return covers[profileId]; },
  select_game_executable: () => pickedExe,
  select_game_directory: () => pickedFolder,
  analyze_game_path: ({ analysisId, path: requested }) => {
    const call = deferred();
    analysisCalls.push({ analysisId, path: requested, call });
    return call.promise.then(() => reportFor(requested));
  },
  cancel_game_analysis: ({ analysisId }) => {
    analysisCalls.find((item) => item.analysisId === analysisId)?.call.reject("Game analysis was canceled [ANALYSIS_CANCELED]");
    return null;
  },
  match_game_profile: ({ request }) => {
    if (movedFrom) return { kind: "relink_required", profile_id: movedFrom, reason: "The saved folder is gone and the same game is in this one" };
    const existing = profiles.find((item) => item.canonical_installation_path === request.canonicalInstallationPath);
    return existing ? { kind: "exact_match", profile_id: existing.profile_id, reason: "Canonical installation and executable paths match" } : { kind: "no_match", profile_id: null, reason: "No existing profile matched" };
  },
  create_game_profile: ({ request }) => {
    const id = request.displayName === "Star Tale" ? "gp_star" : "gp_moon";
    const profile = makeProfile(id, { name: request.displayName, root: request.canonicalInstallationPath, exe: request.canonicalExecutablePath, engine: request.engine });
    profiles = [...profiles, profile];
    setupFacts[id] = { characters_analyzed_at: null, character_review: null };
    return { profile, settings: {}, match_result: null };
  },
  upsert_character_metadata: ({ metadata }) => {
    charactersByProfile[metadata.profileId] = charactersByProfile[metadata.profileId].map((row) => (row.speaker_name === metadata.speakerName
      ? { ...row, display_name_th: metadata.displayNameTh, gender: metadata.gender, user_verified: metadata.userVerified }
      : row));
    return charactersByProfile[metadata.profileId];
  },
  relink_game_profile: ({ request }) => {
    if (relinkFails) throw "The saved game changed [PROFILE_REVISION_CONFLICT]";
    const index = profiles.findIndex((item) => item.profile_id === request.profileId);
    const relinked = { ...profiles[index], canonical_installation_path: request.target.canonicalInstallationPath, revision: request.expectedRevision + 1 };
    profiles = profiles.map((item, position) => (position === index ? relinked : item));
    return { profile: relinked, settings: {}, match_result: null };
  },
  set_runtime_setup_model: ({ modelId }) => ({ selected_model: { model_id: modelId } }),
  open_runtime_setup_window: () => null,
  generate_k4_static_patch_artifact: () => { generationCall = deferred(); return generationCall.promise; },
  control_k4_static_generation: ({ jobId, action }) => ({ job_id: jobId, action, was_active: true, status: "stop_requested", message: "Pause requested." }),
  get_k4_translation_install_status: ({ profileId } = {}) => ({ active: null, last_result: profileId ? lastResults[profileId] || null : null }),
  run_k4_translation_install: () => { installCall = deferred(); return installCall.promise; },
  launch_game_profile: () => null,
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

const settle = async () => { for (let i = 0; i < 60; i += 1) await new Promise((r) => setImmediate(r)); };
// A disabled button cannot be pressed, as in a browser.
const click = async (element) => { if (element.disabled) return; element.focus(); for (const fn of element.listeners.get("click") || []) fn({ target: element, preventDefault() {} }); await settle(); };
const pressKey = async (target, key, extra = {}) => { let prevented = false; for (const fn of target.listeners.get("keydown") || []) fn({ key, ...extra, preventDefault() { prevented = true; } }); await settle(); return prevented; };
// Esc reaches the wizard through the document, wherever focus is (a key event bubbles there).
const pressDocumentKey = async (key) => { let prevented = false; for (const fn of docListeners.get("keydown") || []) fn({ key, defaultPrevented: false, preventDefault() { prevented = true; } }); await settle(); return prevented; };
const ctrlKey = (key) => { let prevented = false; for (const fn of docListeners.get("keydown") || []) fn({ ctrlKey: true, key, preventDefault() { prevented = true; } }); return prevented; };
const calls = (cmd) => invokeCalls.filter((c) => c.cmd === cmd);
const activePage = () => pages.find((page) => page.classList.contains("active"))?.id;
const descendants = (node) => [node, ...node.children.flatMap((child) => (child instanceof FakeElement ? descendants(child) : []))];
const cardRoot = (id) => el("#game-library-list").children.find((item) => item.dataset.profileId === id);
const cardPart = (id, className) => descendants(cardRoot(id)).find((node) => node.classList?.contains(className));
const cardButton = (id, action) => descendants(cardRoot(id)).find((node) => node.dataset?.action === action);
const emit = async (event, payload) => { tauriListeners.get(event)({ payload }); await settle(); };

const dialogue = el("#kotone-dialogue");
let dialoguesShown = 0;
dialogue.showModal = function showModal() { this.open = true; dialoguesShown += 1; };
const dialogueChoice = (id) => el("#kotone-dialogue-choices").children.find((button) => button.dataset.choice === id);
const answerDialogue = async (id) => {
  const button = dialogueChoice(id);
  if (!dialogue.open || !button) throw new Error(`No open dialogue with the choice "${id}"`);
  await click(button);
};

// Wizard parts.
const wizardShown = () => !wizardRoot.classList.contains("hidden");
const shown = (selector) => !el(selector).classList.contains("hidden");
const stepTitle = () => el("#wizard-step-title").textContent;
const next = el("#btn-wizard-next");
const back = el("#btn-wizard-back");
const stepRows = () => el("#wizard-steps").children.map((row) => [row.dataset.status, row.getAttribute("aria-current")]);
const companionImage = () => el("#wizard-companion").children[0]?.children[0]?.src;
const companionLine = () => el("#wizard-companion").children[1]?.textContent;

const { t } = await import(pathToFileURL(path.join(root, "src", "i18n.js")).href);
const { kotonePoseSource } = await import(pathToFileURL(path.join(root, "src", "control-center", "kotone-companion.js")).href);
const kotoneShows = (pose, key, params = {}) => companionImage() === kotonePoseSource(pose) && companionLine() === t(key, params);

if (reloadMode) {
  // A fresh window over saved games: Star Tale was analyzed but its characters not reviewed, and
  // Comet Run has its characters done while the local AI is missing.
  profiles = [
    makeProfile("gp_star", { name: "Star Tale", root: folderOf(STAR_EXE), exe: STAR_EXE }),
    makeProfile("gp_comet", { name: "Comet Run", root: "C:\\Games\\Comet Run", exe: "C:\\Games\\Comet Run\\Comet.exe" }),
  ];
  setupFacts.gp_star = { characters_analyzed_at: "2026-11-15 09:00:00", character_review: null };
  charactersByProfile.gp_star = [characterRow("gp_star", "Luna")];
  setupFacts.gp_comet = { characters_analyzed_at: "2026-11-15 09:00:00", character_review: "skipped" };
  aiInstalled = false;
}

await import(pathToFileURL(path.join(root, "src", "control-center.js")).href);
for (const fn of window.handlers.get("DOMContentLoaded") || []) await fn();
await settle();

if (reloadMode) {
  check("Reload: the saved games' cards offer Continue setup", cardButton("gp_star", "primary")?.dataset.cardAction === "continue_setup" && cardButton("gp_comet", "primary")?.dataset.cardAction === "continue_setup", `${cardButton("gp_star", "primary")?.dataset.cardAction} / ${cardButton("gp_comet", "primary")?.dataset.cardAction}`);
  await click(cardButton("gp_star", "primary"));
  check("Reload: Continue setup resumes at the characters step from the facts", wizardShown() && stepTitle() === t("wizard.step.characters") && JSON.stringify(stepRows().map(([status]) => status)) === JSON.stringify(["done", "done", "done", "current", "upcoming", "upcoming", "upcoming"]), `${stepTitle()} ${JSON.stringify(stepRows())}`);
  check("Reload: the wizard names the saved game", el("#wizard-title").textContent === t("wizard.setupTitle", { name: "Star Tale" }), el("#wizard-title").textContent);
  check("Reload: the character review shows in the wizard and the analysis is not run again", descendants(el("#wizard-characters")).some((node) => node.dataset?.action === "confirm") && calls("refresh_character_metadata_from_profile").length === 0, calls("refresh_character_metadata_from_profile").length);
  check("Reload: Next and Skip are offered for an analyzed game", !next.disabled && shown("#btn-wizard-skip"));
  await click(el("#btn-wizard-close"));
  await click(navButtons.find((b) => b.dataset.page === "library"));
  await click(cardButton("gp_comet", "primary"));
  check("Reload: a game whose AI is missing resumes at the AI step", wizardShown() && stepTitle() === t("wizard.step.ai") && el("#wizard-ai-state").textContent === t("wizard.ai.missing", { model: "Gemma 4 E4B" }), stepTitle());
  check("Reload: no wizard step is stored in the browser", [...localStorage.m.keys()].every((key) => !/wizard|step/i.test(key)), [...localStorage.m.keys()].join(","));
} else {
  // ===== Full path from step 1 to step 7 =====
  check("An empty library offers Add game", shown("#library-empty"));
  await click(el("#btn-library-empty-add-game"));
  check("Add game opens the full-window wizard and hides the rail and pages", wizardShown() && el(".cc-layout").classList.contains("hidden"));
  check("Step 1 shows its heading and takes focus", stepTitle() === t("wizard.step.choose") && document.activeElement === el("#wizard-step-title"), `${stepTitle()} / ${document.activeElement?.selector}`);
  check("The step indicator lists the 7 steps with the first current", JSON.stringify(stepRows()) === JSON.stringify([["current", "step"], ["upcoming", null], ["upcoming", null], ["upcoming", null], ["upcoming", null], ["upcoming", null], ["upcoming", null]]), JSON.stringify(stepRows()));
  check("Each step mark carries a status word, not colour only", el("#wizard-steps").children.every((row) => row.children[2]?.textContent === t(`wizard.stepStatus.${row.dataset.status}`)) && el("#wizard-steps").children[0].children[1].textContent === t("wizard.step.choose"));
  check("Kotone welcomes the user in her bubble", kotoneShows("welcome", "kotone.wizardChoose"), `${companionImage()} / ${companionLine()}`);
  check("Step 1: Next waits for a chosen game and Back is not offered", next.disabled && !shown("#btn-wizard-back"), `next disabled=${next.disabled}`);
  check("Ctrl+1 does not switch pages behind the wizard", !ctrlKey("1") && wizardShown() && activePage() === "page-library", activePage());

  // Esc with nothing chosen leaves without asking.
  const dialoguesBeforeEsc = dialoguesShown;
  check("Esc is handled by the wizard", await pressDocumentKey("Escape"));
  check("Esc with nothing chosen closes without a question", !wizardShown() && !el(".cc-layout").classList.contains("hidden") && dialoguesShown === dialoguesBeforeEsc, `${wizardShown()} dialogues=${dialoguesShown - dialoguesBeforeEsc}`);

  // Choose the game: the check starts at once on step 2.
  await click(el("#btn-library-add-game"));
  await click(el("#btn-wizard-choose-exe"));
  check("Choosing the .exe starts the check on step 2", stepTitle() === t("wizard.step.check") && analysisCalls.length === 1 && analysisCalls[0].path === MOON_EXE && document.activeElement === el("#wizard-step-title"), `${stepTitle()} ${analysisCalls.length}`);
  check("The chosen path shows without the Windows long-path prefix", el("#wizard-check-path").textContent === "C:\\Games\\Moon Story\\MoonStory.exe", el("#wizard-check-path").textContent);
  check("Checking shows the scanning pose, a plain status and Cancel", kotoneShows("scanning", "kotone.wizardChecking") && el("#wizard-check-status").textContent === t("wizard.check.running") && shown("#wizard-check-progress") && shown("#btn-wizard-cancel-check") && next.disabled, el("#wizard-check-status").textContent);

  // Cancel the check, then check again.
  await click(el("#btn-wizard-cancel-check"));
  check("Cancel stops the backend check", calls("cancel_game_analysis").length === 1 && calls("cancel_game_analysis")[0].payload.analysisId === analysisCalls[0].analysisId);
  check("A cancelled check says so and offers Check again", el("#wizard-check-status").textContent === t("wizard.check.cancelled") && shown("#btn-wizard-retry-check") && !shown("#btn-wizard-cancel-check") && next.disabled && kotoneShows("idle", "kotone.wizardCheckCancelled"), el("#wizard-check-status").textContent);
  await click(el("#btn-wizard-retry-check"));
  check("Check again runs a new check", analysisCalls.length === 2 && el("#wizard-check-status").textContent === t("wizard.check.running"));
  analysisCalls[1].call.resolve();
  await settle();
  check("A translatable game is explained in plain words", el("#wizard-check-verdict").textContent === t("wizard.check.supported") && el("#wizard-check-name").textContent === "Moon Story" && el("#wizard-check-engine").textContent === "RPG Maker", `${el("#wizard-check-verdict").textContent} / ${el("#wizard-check-engine").textContent}`);
  check("The check looks for the game among saved games", calls("match_game_profile").length === 1);
  check("Kotone says she can translate it and Next is enabled", kotoneShows("idle", "kotone.wizardCheckOk") && !next.disabled && next.textContent === t("wizard.next"), `${companionLine()} next disabled=${next.disabled}`);

  // Esc with a chosen game that is not saved asks first; Stay keeps everything.
  await pressDocumentKey("Escape");
  check("Esc with an unsaved game asks in the dialogue box", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.wizardLeave") && dialogueChoice("leave")?.className === "cc-btn cc-btn-danger", el("#kotone-dialogue-message").textContent);
  await answerDialogue("stay");
  check("Stay keeps the wizard on its step", wizardShown() && stepTitle() === t("wizard.step.check") && !next.disabled);

  // Step 3, then Back to step 2 and forward again without checking again.
  await click(next);
  check("Step 3 shows the game and the target language before saving", stepTitle() === t("wizard.step.language") && el("#wizard-language-game").textContent === "Moon Story" && shown("#wizard-language-note") && !shown("#wizard-cover-area") && next.textContent === t("wizard.language.save") && shown("#btn-wizard-back") && document.activeElement === el("#wizard-step-title"), `${stepTitle()} / ${next.textContent}`);
  check("Nothing is saved before step 3's button", calls("create_game_profile").length === 0);
  await click(back);
  check("Back returns to the check result without checking again", stepTitle() === t("wizard.step.check") && analysisCalls.length === 2 && !next.disabled, `${stepTitle()} ${analysisCalls.length}`);
  await click(next);
  await click(next);
  check("Add to library saves the game once", calls("create_game_profile").length === 1 && calls("create_game_profile")[0].payload.request.canonicalInstallationPath === "\\\\?\\C:\\Games\\Moon Story", JSON.stringify(calls("create_game_profile")[0]?.payload.request.canonicalInstallationPath));
  check("A saved game cannot go back to choosing or checking", !shown("#btn-wizard-back") && next.textContent === t("wizard.next") && !next.disabled);
  check("The new game's card is in the Library", cardRoot("gp_moon") !== undefined);
  check("Saving starts the character analysis", calls("refresh_character_metadata_from_profile").length === 1 && calls("refresh_character_metadata_from_profile")[0].payload.profileId === "gp_moon");
  check("No cover found invites the user to choose an image", shown("#wizard-cover-area") && el("#wizard-cover-status").textContent === t("wizard.cover.notFound") && shown("#btn-wizard-cover-choose") && !shown("#btn-wizard-cover-auto") && kotoneShows("idle", "kotone.wizardCoverNotFound"), el("#wizard-cover-status").textContent);
  await click(el("#btn-wizard-cover-choose"));
  check("A chosen image becomes the cover and Use automatic is offered", calls("choose_game_cover_file").length === 1 && el("#wizard-cover-status").textContent === t("wizard.cover.user") && shown("#btn-wizard-cover-auto") && el("#wizard-cover").children[0]?.src?.includes("gp_moon-user.png"), el("#wizard-cover-status").textContent);

  // Step 4: the character review shows in the wizard.
  await click(next);
  const wizardCharacters = descendants(el("#wizard-characters"));
  check("Step 4 shows the character review in the wizard", stepTitle() === t("wizard.step.characters") && wizardCharacters.some((node) => node.dataset?.action === "confirm") && wizardCharacters.some((node) => node.textContent === "Luna"), stepTitle());
  check("The wizard's own buttons finish or skip the review", !wizardCharacters.some((node) => node.dataset?.review) && shown("#btn-wizard-skip") && !next.disabled && kotoneShows("idle", "kotone.wizardCharacters"));
  check("The Game page's review is not drawn twice", el("#game-characters").children.length === 0);
  const solName = wizardCharacters.filter((node) => node.dataset?.characterField === "name")[1];
  solName.value = "โซล";
  for (const listener of solName.listeners.get("input")) listener({ target: solName });
  await click(next);
  const typedName = calls("upsert_character_metadata").at(-1)?.payload.metadata;
  check("Next saves a name that was typed but not confirmed, and only that one", calls("upsert_character_metadata").length === 1 && typedName.speakerName === "Sol" && typedName.displayNameTh === "โซล" && typedName.userVerified === true, JSON.stringify(typedName));
  check("Next records the review as finished, once", calls("finish_character_review").length === 1 && calls("finish_character_review")[0].payload.review === "reviewed" && calls("finish_character_review")[0].payload.profileId === "gp_moon");

  // Step 5: the local AI is ready.
  check("Step 5 shows the local model and lets the user continue", stepTitle() === t("wizard.step.ai") && el("#wizard-ai-model").textContent === "Gemma 4 E4B" && el("#wizard-ai-state").textContent === t("setup.ai.startsWhenNeeded", { model: "Gemma 4 E4B" }) && !next.disabled && !shown("#btn-wizard-ai-setup") && kotoneShows("idle", "kotone.wizardAiReady"), el("#wizard-ai-state").textContent);
  const html = fs.readFileSync(path.join(root, "src", "control-center.html"), "utf8");
  const aiStepHtml = html.slice(html.indexOf('id="wizard-step-ai"'), html.indexOf('id="wizard-step-run"'));
  check("Step 5 offers no cloud choice", aiStepHtml.length > 0 && !/cloud/i.test(aiStepHtml) && !descendants(el("#wizard-step-ai")).some((node) => /cloud/i.test(node.textContent)), aiStepHtml.length);
  await click(next);

  // Step 6: translate with the Game page's progress view.
  check("Step 6 offers Start translation and explains closing to the tray", stepTitle() === t("wizard.step.translate") && next.textContent === t("gameCard.action.start") && !next.disabled && el("#wizard-tray-note").textContent === t("wizard.translate.trayOn") && shown("#wizard-tray-note") && kotoneShows("idle", "kotone.wizardTranslate"), `${next.textContent} / ${el("#wizard-tray-note").textContent}`);
  await click(next);
  check("Start translates the new game", calls("generate_k4_static_patch_artifact").length === 1 && calls("generate_k4_static_patch_artifact")[0].payload.profileId === "gp_moon");
  const bar = el("#wizard-run-progress-shell");
  check("While the AI starts the bar has no value", shown("#wizard-run-progress-shell") && bar.classList.contains("cc-progress-shell--indeterminate") && bar.getAttribute("aria-valuenow") === null, bar.className);
  activeGeneration = { profile_id: "gp_moon", job_id: "job_moon", game_name: "Moon Story", completed: 13, total: 40, status: "running" };
  await emit("k4-generation-progress", { profile_id: "gp_moon", job_id: "job_moon", status: "running", checkpoint: "unit_completed", requested_unit_count: 40, completed_unit_count: 13 });
  check("The bar shows the backend's percent with the plain phase", bar.getAttribute("aria-valuenow") === "32" && el("#wizard-run-progress").style.width === "32%" && el("#wizard-run-phase").textContent === t("progress.phase.translating", { completed: 13, total: 40 }) && bar.getAttribute("aria-valuetext") === t("progress.phase.translating", { completed: 13, total: 40 }), `${bar.getAttribute("aria-valuenow")} ${el("#wizard-run-phase").textContent}`);
  check("Translating offers Pause as the one control that stops it, with Kotone translating", next.textContent === t("gameCard.action.pause") && !next.disabled && !html.includes('id="btn-wizard-stop"') && kotoneShows("translating", "kotone.progressTranslating"), next.textContent);
  // The backend finishes the translation.
  jobs.gp_moon = [job("gp_moon", "job_moon")];
  progressByJob.job_moon = { job_id: "job_moon", total_unit_count: 40, completed_unit_count: 40, accepted_unit_count: 40, failed_unit_count: 0, review_unit_count: 0 };
  activeGeneration = null;
  await emit("k4-generation-progress", { profile_id: "gp_moon", job_id: "job_moon", status: "completed", checkpoint: "translation_completed", requested_unit_count: 40, completed_unit_count: 40, accepted_unit_count: 40 });
  generationCall.resolve({ build_result: { job: job("gp_moon", "job_moon"), can_build: true, blockers: [], artifact: {} }, requested_unit_count: 40, accepted_unit_count: 40, unit_results: [] });
  await settle();
  check("A finished translation moves on with Next", next.textContent === t("wizard.next") && !next.disabled && kotoneShows("success", "kotone.wizardTranslated"), `${next.textContent} / ${companionLine()}`);
  await click(next);

  // Step 7: one-press install, then Play.
  check("Step 7 offers Install translation", stepTitle() === t("wizard.step.install") && next.textContent === t("gameCard.action.install") && !next.disabled && kotoneShows("success", "kotone.wizardInstall"), `${stepTitle()} / ${next.textContent}`);
  await click(next);
  check("Install asks once in the dialogue box", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmInstall", { name: "Moon Story" }));
  await answerDialogue("confirm");
  check("Install runs the one-press command once", calls("run_k4_translation_install").length === 1 && JSON.stringify(calls("run_k4_translation_install")[0].payload) === JSON.stringify({ profileId: "gp_moon", mode: "install", targetLanguage: "th" }));
  await emit("k4-translation-install-progress", { profile_id: "gp_moon", mode: "install", step: "build", status: "running", code: null });
  check("Installing shows the live steps in the wizard", el("#wizard-install-steps").children.length === 4 && el("#wizard-install-steps").children[0].getAttribute("aria-current") === "step" && next.classList.contains("hidden"), `${el("#wizard-install-steps").children.length} hidden=${next.classList.contains("hidden")}`);
  markers.gp_moon = installedMarker("gp_moon", "job_moon");
  lastResults.gp_moon = { profile_id: "gp_moon", mode: "install", code: "INSTALL_DONE", succeeded: true, game_folder: "translated", failed_step: null, job_id: "job_moon", detail: null };
  installCall.resolve(lastResults.gp_moon);
  await settle();
  check("An installed game offers Play with Kotone's success pose", next.textContent === t("gameCard.action.play") && !next.disabled && kotoneShows("success", "kotone.progressInstalled") && shown("#btn-wizard-finish"), `${next.textContent} / ${companionLine()}`);
  await click(next);
  check("Play starts the game", calls("launch_game_profile").length === 1 && calls("launch_game_profile")[0].payload.profileId === "gp_moon");
  await click(el("#btn-wizard-finish"));
  check("Done closes the wizard on the new game's page", !wizardShown() && activePage() === "page-game" && el("#game-title").textContent === "Moon Story", `${wizardShown()} ${activePage()}`);
  check("The full path made one game, one review mark, one translation and one install", calls("create_game_profile").length === 1 && calls("finish_character_review").length === 1 && calls("generate_k4_static_patch_artifact").length === 1 && calls("run_k4_translation_install").length === 1 && calls("launch_game_profile").length === 1);

  // ===== An existing game found by the check =====
  await click(navButtons.find((b) => b.dataset.page === "library"));
  await click(el("#btn-library-add-game"));
  check("Add game starts again from an empty step 1", stepTitle() === t("wizard.step.choose") && !shown("#wizard-path-row") && next.disabled);
  await click(el("#btn-wizard-choose-exe"));
  analysisCalls.at(-1).call.resolve();
  await settle();
  check("A saved game is found and offered instead", el("#wizard-check-status").textContent === t("wizard.check.alreadyAdded", { name: "Moon Story" }) && shown("#btn-wizard-open-existing") && next.disabled && kotoneShows("idle", "kotone.wizardAlreadyAdded"), el("#wizard-check-status").textContent);
  await click(el("#btn-wizard-open-existing"));
  check("Open this game shows the saved game's page and saves nothing", !wizardShown() && activePage() === "page-game" && el("#game-title").textContent === "Moon Story" && calls("create_game_profile").length === 1, activePage());

  // ===== A game Kotone cannot translate stops at step 2 =====
  await click(navButtons.find((b) => b.dataset.page === "library"));
  await click(el("#btn-library-add-game"));
  const matchesBefore = calls("match_game_profile").length;
  await click(el("#btn-wizard-choose-folder"));
  analysisCalls.at(-1).call.resolve();
  await settle();
  check("An unsupported engine stops at step 2 with a plain reason", stepTitle() === t("wizard.step.check") && el("#wizard-check-verdict").textContent === t("wizard.check.unsupported", { engine: "Unreal" }) && next.disabled && kotoneShows("error", "kotone.wizardCheckStop") && calls("match_game_profile").length === matchesBefore, el("#wizard-check-verdict").textContent);
  // Back during a running check stops it and returns to step 1.
  await click(back);
  check("Back from a finished check returns to step 1 with the choice kept", stepTitle() === t("wizard.step.choose") && shown("#wizard-path-row") && el("#wizard-path").textContent === UNREAL_FOLDER && !next.disabled && document.activeElement === el("#wizard-step-title"));
  pickedExe = ONLINE_EXE;
  await click(el("#btn-wizard-choose-exe"));
  const cancelsBefore = calls("cancel_game_analysis").length;
  await click(back);
  check("Back during a check stops it and returns to step 1", stepTitle() === t("wizard.step.choose") && calls("cancel_game_analysis").length === cancelsBefore + 1);
  await click(next);
  analysisCalls.at(-1).call.resolve();
  await settle();
  check("An anti-cheat game stops with a safety warning that names the part", el("#wizard-check-verdict").textContent === t("wizard.check.unsafe") && shown("#wizard-check-risks") && el("#wizard-check-risk-list").children.map((item) => item.textContent).join(",") === "EasyAntiCheat" && next.disabled, el("#wizard-check-verdict").textContent);
  check("Nothing was saved for games that stop", calls("create_game_profile").length === 1);
  await click(el("#btn-wizard-close"));
  check("Close with an unsaved game asks first", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.wizardLeave"));
  await answerDialogue("leave");
  check("Leave closes the wizard and saves nothing", !wizardShown() && activePage() === "page-library" && profiles.length === 1, activePage());

  // ===== Skip characters; the card then shows the next step =====
  aiInstalled = false;
  coverMode = "auto";
  pickedExe = STAR_EXE;
  await emit("runtime-setup-finished", null);
  await click(el("#btn-library-add-game"));
  await click(el("#btn-wizard-choose-exe"));
  analysisCalls.at(-1).call.resolve();
  await settle();
  await click(next);
  await click(next);
  check("A cover found in the game folder is used automatically", el("#wizard-cover-status").textContent === t("wizard.cover.auto") && !shown("#btn-wizard-cover-auto") && kotoneShows("idle", "kotone.wizardCoverFound"), el("#wizard-cover-status").textContent);
  await click(next);
  await click(el("#btn-wizard-skip"));
  check("Skip records the review as skipped", calls("finish_character_review").at(-1)?.payload.review === "skipped" && calls("finish_character_review").at(-1)?.payload.profileId === "gp_star" && stepTitle() === t("wizard.step.ai"), JSON.stringify(calls("finish_character_review").at(-1)?.payload));

  // Step 5 with the model missing: setup opens and Next waits for it.
  check("A missing model offers Set up AI and Next waits", el("#wizard-ai-state").textContent === t("wizard.ai.missing", { model: "Gemma 4 E4B" }) && shown("#btn-wizard-ai-setup") && next.disabled && kotoneShows("idle", "kotone.wizardAiMissing"), el("#wizard-ai-state").textContent);
  await click(next);
  check("A disabled Next does not move on", stepTitle() === t("wizard.step.ai"));
  await click(el("#btn-wizard-ai-setup"));
  check("Set up AI opens the existing setup window for the recommended model", calls("open_runtime_setup_window").length === 1 && calls("open_runtime_setup_window")[0].payload.modelId === "gemma-4-E4B-it-Q4_K_M" && calls("set_runtime_setup_model").at(-1)?.payload.modelId === "gemma-4-E4B-it-Q4_K_M");
  check("While it installs Kotone waits with the installing pose", el("#wizard-ai-state").textContent === t("wizard.ai.waiting", { model: "Gemma 4 E4B" }) && kotoneShows("model-installing", "kotone.wizardAiInstalling") && next.disabled, el("#wizard-ai-state").textContent);

  // Leaving a saved game's wizard keeps the game; its card shows the same next step.
  const dialoguesBeforeSavedClose = dialoguesShown;
  await pressDocumentKey("Escape");
  check("Esc after the game is saved closes without a question", !wizardShown() && dialoguesShown === dialoguesBeforeSavedClose);
  await click(navButtons.find((b) => b.dataset.page === "library"));
  check("The card shows the next step after Skip: Continue setup for the AI", cardPart("gp_star", "cc-chip")?.textContent === t("gameCard.state.setupAi") && cardButton("gp_star", "primary")?.textContent === t("gameCard.action.continueSetup"), `${cardPart("gp_star", "cc-chip")?.textContent} / ${cardButton("gp_star", "primary")?.textContent}`);
  await click(cardButton("gp_star", "primary"));
  check("Continue setup opens the wizard at the derived step", wizardShown() && stepTitle() === t("wizard.step.ai") && el("#wizard-title").textContent === t("wizard.setupTitle", { name: "Star Tale" }) && JSON.stringify(stepRows().map(([status]) => status)) === JSON.stringify(["done", "done", "done", "done", "current", "upcoming", "upcoming"]), `${stepTitle()} ${JSON.stringify(stepRows())}`);
  aiInstalled = true;
  await emit("runtime-setup-finished", null);
  check("The finished setup lets the user continue", !next.disabled && kotoneShows("idle", "kotone.wizardAiReady"), `next disabled=${next.disabled}`);
  await click(next);
  check("Next after the AI goes to the translate step", stepTitle() === t("wizard.step.translate") && next.textContent === t("gameCard.action.start"));
  // A start that fails is explained in plain words and can be tried again from the wizard.
  await click(next);
  generationCall.reject("The local AI could not load the model [K4_MODEL_RUNTIME_NOT_READY]");
  await settle();
  check("A failed start explains itself and keeps Start", shown("#wizard-run-error") && el("#wizard-run-error").textContent === t("error.aiCouldNotStart", { reason: "The local AI could not load the model" }) && next.textContent === t("gameCard.action.start") && !next.disabled && kotoneShows("error", "kotone.progressProblem"), el("#wizard-run-error").textContent);
  await click(next);
  check("Start again starts the translation again", calls("generate_k4_static_patch_artifact").length === 3 && calls("generate_k4_static_patch_artifact").at(-1).payload.profileId === "gp_star" && !shown("#wizard-run-error"), calls("generate_k4_static_patch_artifact").length);
  generationCall.reject("Translation stopped before every line was translated [K4_GENERATION_STOPPED]");
  await settle();
  await click(el("#btn-wizard-close"));

  // ===== Relink mode: Analyze again returns to the game's page =====
  check("Closing a saved game's wizard shows its page", !wizardShown() && activePage() === "page-game" && el("#game-title").textContent === "Star Tale", activePage());
  await click(el("#btn-game-reanalyze"));
  check("Analyze again checks the saved game in relink mode", wizardShown() && el("#wizard-title").textContent === t("wizard.relinkTitle", { name: "Star Tale" }) && JSON.stringify(stepRows()) === JSON.stringify([["done", null], ["current", "step"]]) && analysisCalls.at(-1).path === STAR_EXE && next.classList.contains("hidden"), JSON.stringify(stepRows()));
  analysisCalls.at(-1).call.resolve();
  await settle();
  check("Relink mode saves the game where it is and returns to its page", calls("relink_game_profile").length === 1 && calls("relink_game_profile")[0].payload.request.profileId === "gp_star" && calls("relink_game_profile")[0].payload.request.expectedRevision === 1 && !wizardShown() && activePage() === "page-game" && el("#game-title").textContent === "Star Tale", `${calls("relink_game_profile").length} ${activePage()}`);
  check("Relink mode says it finished", el("#toast-region").children.at(-1)?.children[0]?.textContent === t("toast.gameReanalyzed", { name: "Star Tale" }));
  check("Relink mode never adds a game", calls("create_game_profile").length === 2 && profiles.length === 2);

  // ===== A saved game whose folder was moved =====
  movedFrom = "gp_star";
  pickedFolder = MOVED_FOLDER;
  const openMovedCheck = async () => {
    await click(navButtons.find((b) => b.dataset.page === "library"));
    await click(el("#btn-library-add-game"));
    await click(el("#btn-wizard-choose-folder"));
    analysisCalls.at(-1).call.resolve();
    await settle();
  };
  await openMovedCheck();
  relinkFails = true;
  await click(el("#btn-wizard-use-moved"));
  relinkFails = false;
  const failedRelinks = calls("relink_game_profile").length;
  await click(back);
  movedFrom = null;
  pickedFolder = "D:\\Other\\Another Game";
  await click(el("#btn-wizard-choose-folder"));
  analysisCalls.at(-1).call.resolve();
  await settle();
  check("After a failed move, another picked game never replaces the saved one", calls("relink_game_profile").length === failedRelinks && wizardShown(), `${calls("relink_game_profile").length} / ${failedRelinks}`);
  await click(el("#btn-wizard-close"));
  await answerDialogue("leave");
  movedFrom = "gp_star";
  pickedFolder = MOVED_FOLDER;
  await openMovedCheck();
  check("A moved game is recognized, and both answers stay open", el("#wizard-check-status").textContent === t("wizard.check.moved", { name: "Star Tale" }) && shown("#btn-wizard-use-moved") && !next.disabled && !shown("#btn-wizard-open-existing"), el("#wizard-check-status").textContent);
  const relinksBefore = calls("relink_game_profile").length;
  await click(el("#btn-wizard-use-moved"));
  check("Use this place moves the saved game instead of adding a second one", calls("relink_game_profile").length === relinksBefore + 1 && calls("relink_game_profile").at(-1).payload.request.profileId === "gp_star" && calls("relink_game_profile").at(-1).payload.request.target.canonicalInstallationPath === MOVED_FOLDER && profiles.length === 2 && !wizardShown() && el("#game-title").textContent === "Star Tale", JSON.stringify(calls("relink_game_profile").at(-1)?.payload.request.target?.canonicalInstallationPath));
  await openMovedCheck();
  await click(next);
  check("Next adds it as a new game instead", stepTitle() === t("wizard.step.language") && calls("relink_game_profile").length === relinksBefore + 1, stepTitle());
  await click(el("#btn-wizard-close"));
  await answerDialogue("leave");
  movedFrom = null;

  // ===== A fresh window over the saved games resumes from facts only =====
  const reload = spawnSync(process.execPath, [fileURLToPath(import.meta.url), root, "--reload"], { encoding: "utf8" });
  for (const line of reload.stdout.trim().split(/\r?\n/).filter((item) => /^(PASS|FAIL) /.test(item))) {
    const ok = line.startsWith("PASS ");
    const [name, detail = ""] = line.slice(5).split(" :: ");
    check(name, ok, detail);
  }
  check("The reload run passed", reload.status === 0, reload.stderr.slice(0, 400));
}

const prefix = reloadMode ? "Reload: " : "";
check(`${prefix}No inline style attribute is ever written`, styleWrites.length === 0, styleWrites.join(" | "));
const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection|TypeError|Missing UI text|Kotone dialogue/.test(line));
check(`${prefix}No reference errors, missing text or unhandled rejections`, referenceErrors.length === 0, referenceErrors.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
