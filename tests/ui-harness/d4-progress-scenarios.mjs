// Drives src/control-center.js as a real ES module with a stubbed DOM and Tauri bridge to check
// the D4 Game page: the progress view, one-press install, update and removal through
// run_k4_translation_install, the recovery dialogue after a failure, reattaching to an install
// that is already running, developer-only patch steps, the Set up AI state, and a translation with
// Gemini or Google Colab instead of the local AI.
// Usage: node d4-progress-scenarios.mjs <repoRoot>
import fs from "node:fs";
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
// Progress that differs from a finished translation, by job.
const progressByJob = {};
let activeInstall = null;
let aiInstalled = true;
// The chosen AI as the backend reports it; a status without one counts as the local AI.
let translationEngine = null;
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
  translation_engine: translationEngine,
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
  get_translation_job_progress: ({ jobId }) => ({ job_id: jobId, total_unit_count: 40, attempted_unit_count: 40, completed_unit_count: 40, accepted_unit_count: 40, failed_unit_count: 0, review_unit_count: 0, ...progressByJob[jobId] }),
  get_k4_static_patch_artifact_status: ({ jobId }) => ({ job: { ...job("gp_x", jobId) }, artifact_ready: true, artifact_root: `C:\\Kotone\\artifacts\\${jobId}`, manifest_path: `C:\\Kotone\\artifacts\\${jobId}\\manifest.json`, manifest: null, blockers: [] }),
  list_character_metadata: () => [],
  refresh_character_metadata_from_profile: () => [],
  get_app_settings: () => settings(),
  set_app_settings: ({ update }) => {
    if ("developerMode" in update) developerMode = Boolean(update.developerMode);
    if ("translationEngine" in update) translationEngine = { gemini_key: null, gemini_key_error: null, gemini_model: "Gemini 4 Hydrogen", ...translationEngine, engine: update.translationEngine };
    return settings();
  },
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
  save_gemini_key: ({ apiKey }) => {
    if (apiKey !== "good-key") throw new Error("API key not valid [CLOUD_KEY_REJECTED]");
    translationEngine = { ...translationEngine, gemini_key: "good...-key" };
  },
  remove_cloud_provider_api_key: () => { translationEngine = { ...translationEngine, gemini_key: null }; },
  open_gemini_key_page: () => null,
  estimate_gemini_run: () => estimate.promise,
  export_colab_notebook: () => ({ path: "C:\\Users\\me\\Downloads\\Kotone-Game Gamma-job_c1.ipynb", file_name: "Kotone-Game Gamma-job_c1.ipynb", open_lines: 3100 }),
  open_colab: () => null,
  select_colab_result: () => "C:\\Users\\me\\Desktop\\result.json",
  import_colab_result: () => colabImport(),
};
// What the next look for a Colab result finds.
let colabImport = () => null;
let estimate = deferred();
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
const intervals = [];
globalThis.setInterval = (run, ms) => intervals.push({ run, ms });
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

// Library cards follow the shared game status: Install for a finished translation, Update for a
// game that holds an earlier one, Start for a game without a translation.
const primaryOf = (game) => cardElement(game, "primary");
check("A finished translation's card offers Install", primaryOf(gameA)?.textContent === t("gameCard.action.install") && primaryOf(gameA)?.dataset.cardAction === "install", primaryOf(gameA)?.textContent);
check("A game holding an earlier translation offers Update", primaryOf(gameB)?.textContent === t("gameCard.action.update") && inCard(gameB, "cc-chip")?.textContent === t("gameCard.state.updateAvailable"), `${primaryOf(gameB)?.textContent} / ${inCard(gameB, "cc-chip")?.textContent}`);
check("A game without a translation offers Start", primaryOf(gameC)?.textContent === t("gameCard.action.start"), primaryOf(gameC)?.textContent);

// Install happy path: one press on the card opens the game, asks once, and runs the backend's
// one-press command once; its steps come from the progress events.
await click(primaryOf(gameA));
check("Install from the card opens the game", activePage() === "page-game" && el("#game-title").textContent === "Game Alpha", `${activePage()} / ${el("#game-title").textContent}`);
check("The game folder is shown without the Windows long-path prefix", el("#game-install-path").textContent === "C:\\Games\\Game Alpha", el("#game-install-path").textContent);
check("Install asks once in the dialogue box", dialogue.open && dialoguesShown === 1 && el("#kotone-dialogue-message").textContent === t("kotone.confirmInstall", { name: "Game Alpha" }) && calls("run_k4_translation_install").length === 0, el("#kotone-dialogue-message").textContent);
await answerDialogue("confirm");
check("Install runs the one-press command once", calls("run_k4_translation_install").length === 1 && JSON.stringify(calls("run_k4_translation_install")[0].payload) === JSON.stringify({ profileId: "gp_a", mode: "install", targetLanguage: "th" }), JSON.stringify(calls("run_k4_translation_install").map((c) => c.payload)));
check("Install runs no separate patch step", calls("run_static_patch_operation").length === 0 && calls("build_k4_static_patch").length === 0, invokeCalls.map((c) => c.cmd).filter((cmd) => /patch/.test(cmd)).join(","));
await emitInstallStep("gp_a", "install", "build", "done");
await emitInstallStep("gp_a", "install", "dry_run", "running");
check("Installing shows the live steps", JSON.stringify(stepRows()) === JSON.stringify([["done", null], ["running", "step"], ["pending", null], ["pending", null]]), JSON.stringify(stepRows()));
check("Installing headline and phase", headline.textContent === t("gameCard.state.installing") && el("#k4-run-step").textContent === t("install.step.check"), `${headline.textContent} / ${el("#k4-run-step").textContent}`);
check("Kotone says she is installing", !el("#translation-companion").classList.contains("hidden") && companionBubble() === t("kotone.progressInstalling"), companionBubble());
check("The main button cannot start a second run meanwhile", primary.disabled, `disabled=${primary.disabled}`);
check("Closing to the tray is explained while installing", !el("#translation-tray-note").classList.contains("hidden"));
await emitInstallStep("gp_a", "install", "dry_run", "done");
await emitInstallStep("gp_a", "install", "apply", "done");
await emitInstallStep("gp_a", "install", "verify", "done");
markers.gp_a = installedMarker("gp_a", "job_a1");
lastResults.gp_a = result("gp_a", "install", "INSTALL_DONE", { job_id: "job_a1" });
// The backend sends the finished event before the command returns; one result is shown.
await emit("k4-translation-install-finished", lastResults.gp_a);
installCall.resolve(lastResults.gp_a);
await settle();
check("A finished install says so once", toastTexts().filter((text) => text === t("toast.installDone", { name: "Game Alpha" })).length === 1, toastTexts().join(" | "));
check("A finished install asks nothing more", dialoguesShown === 1 && !dialogue.open, `dialogues=${dialoguesShown}`);
check("A finished install offers Play", primary.dataset.action === "play" && primary.textContent === t("gameCard.action.play") && !primary.disabled && !primary.classList.contains("hidden"), `${primary.dataset.action}: ${primary.textContent}`);
check("A finished install shows Kotone's success pose", companionImage() === kotonePoseSource("success") && companionBubble() === t("kotone.progressInstalled"), `${companionImage()} / ${companionBubble()}`);
check("The steps list closes after the install", el("#install-steps").classList.contains("hidden"));
await click(primary);
check("Play starts the game", calls("launch_game_profile").length === 1 && calls("launch_game_profile")[0].payload.profileId === "gp_a", JSON.stringify(calls("launch_game_profile").map((c) => c.payload)));

// Remove translation from game: a secondary action with a danger confirmation.
const uninstall = el("#btn-game-uninstall");
check("Remove translation is offered for an installed game", !uninstall.classList.contains("hidden") && !uninstall.disabled);
await click(uninstall);
check("Remove asks with a danger choice", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmUninstall", { name: "Game Alpha" }) && dialogueChoice("confirm")?.className === "cc-btn cc-btn-danger", `${el("#kotone-dialogue-message").textContent} / ${dialogueChoice("confirm")?.className}`);
await answerDialogue("confirm");
check("Remove runs the one-press command in uninstall mode", calls("run_k4_translation_install").at(-1)?.payload.mode === "uninstall" && calls("run_k4_translation_install").length === 2, JSON.stringify(calls("run_k4_translation_install").at(-1)?.payload));
markers.gp_a = missingMarker("gp_a");
lastResults.gp_a = result("gp_a", "uninstall", "REMOVE_DONE", { job_id: "job_a1" });
installCall.resolve(lastResults.gp_a);
await settle();
check("A removal says so and offers Install again", toastTexts().includes(t("toast.removeDone", { name: "Game Alpha" })) && primary.dataset.action === "install" && uninstall.classList.contains("hidden"), `${primary.dataset.action} / hidden=${uninstall.classList.contains("hidden")}`);

// Update from the update_available card.
await openLibrary();
await click(primaryOf(gameB));
check("Update from the card asks once", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmUpdate", { name: "Game Beta" }), el("#kotone-dialogue-message").textContent);
await answerDialogue("confirm");
check("Update runs the one-press command in update mode", JSON.stringify(calls("run_k4_translation_install").at(-1)?.payload) === JSON.stringify({ profileId: "gp_b", mode: "update", targetLanguage: "th" }), JSON.stringify(calls("run_k4_translation_install").at(-1)?.payload));
await emitInstallStep("gp_b", "update", "remove", "running");
check("Updating shows the removal of the old translation first", headline.textContent === t("gameCard.state.updating") && JSON.stringify(stepRows()) === JSON.stringify([["running", "step"], ["pending", null], ["pending", null], ["pending", null], ["pending", null]]), `${headline.textContent} ${JSON.stringify(stepRows())}`);
markers.gp_b = installedMarker("gp_b", "job_b2");
lastResults.gp_b = result("gp_b", "update", "INSTALL_DONE", { job_id: "job_b2" });
installCall.resolve(lastResults.gp_b);
await settle();
check("A finished update says so and offers Play", toastTexts().includes(t("toast.updateDone", { name: "Game Beta" })) && primary.dataset.action === "play", `${primary.dataset.action} / ${toastTexts().at(-1)}`);

// Failures: a refusal with a retry, a refusal with nothing to choose, and a failure whose files
// only a removal puts back.
await openLibrary();
await click(primaryOf(gameD));
await answerDialogue("confirm");
const shownBeforeRefusal = dialoguesShown;
installCall.resolve(result("gp_d", "install", "ANOTHER_INSTALL_RUNNING", { game_folder: "unchanged" }));
await settle();
check("A refusal explains itself in the dialogue box", dialogue.open && dialoguesShown === shownBeforeRefusal + 1 && el("#kotone-dialogue-message").textContent === `${t("kotone.installRefused")} ${t("install.result.anotherInstallRunning")}`, el("#kotone-dialogue-message").textContent);
check("A refusal offers Try again and Close", dialogueChoices().map((b) => b.dataset.choice).join(",") === "retry,close", dialogueChoices().map((b) => b.dataset.choice).join(","));
await answerDialogue("close");
check("A refusal changes nothing and keeps Install", primary.dataset.action === "install" && headline.textContent === t("gameCard.state.translated") && !toastTexts().includes(t("toast.installDone", { name: "Game Delta" })), `${primary.dataset.action} / ${headline.textContent}`);

await click(primary);
await answerDialogue("confirm");
const shownBeforeMissing = dialoguesShown;
installCall.resolve(result("gp_d", "install", "GAME_FOLDER_MISSING", { game_folder: "unchanged" }));
await settle();
check("A refusal with nothing to choose is a plain toast, not a question", !dialogue.open && dialoguesShown === shownBeforeMissing && toastTexts().at(-1) === t("install.result.gameFolderMissing"), `${dialoguesShown} / ${toastTexts().at(-1)}`);

await click(primary);
await answerDialogue("confirm");
// D5: the backend no longer produces APPLY_FAILED_NEEDS_REMOVE; the result whose files only a
// removal puts back is a final check that failed (VERIFY_FAILED, files written).
await emitInstallStep("gp_d", "install", "build", "done");
await emitInstallStep("gp_d", "install", "dry_run", "done");
await emitInstallStep("gp_d", "install", "apply", "done");
await emitInstallStep("gp_d", "install", "verify", "failed");
const failedInstall = result("gp_d", "install", "VERIFY_FAILED", { game_folder: "translated", failed_step: "verify", job_id: "job_d1", detail: "verify: hash mismatch" });
lastResults.gp_d = failedInstall;
installCall.resolve(failedInstall);
await settle();
check("A failure explains itself in the dialogue box", dialogue.open && el("#kotone-dialogue-message").textContent === `${t("kotone.installFailed")} ${t("install.result.verifyFailed")}`, el("#kotone-dialogue-message").textContent);
check("Half-changed files offer Remove translation and Close, no details outside developer mode", dialogueChoices().map((b) => b.dataset.choice).join(",") === "remove,close" && dialogueChoice("remove").textContent === t("run.uninstall"), dialogueChoices().map((b) => b.dataset.choice).join(","));
check("A failure shows no success text", !toastTexts().includes(t("toast.installDone", { name: "Game Delta" })) && headline.textContent === t("gameCard.state.installProblem") && primary.dataset.action !== "play", `${headline.textContent} / ${primary.dataset.action}`);
check("A failure's note explains the game folder in plain words", !el("#install-result-note").classList.contains("hidden") && el("#install-result-note").textContent === t("install.result.verifyFailed"), el("#install-result-note").textContent);
const runsBeforeRemove = calls("run_k4_translation_install").length;
const shownBeforeRemove = dialoguesShown;
await answerDialogue("remove");
check("Remove translation from the failure runs the removal without asking again", calls("run_k4_translation_install").length === runsBeforeRemove + 1 && calls("run_k4_translation_install").at(-1).payload.mode === "uninstall" && dialoguesShown === shownBeforeRemove, JSON.stringify(calls("run_k4_translation_install").at(-1)?.payload));
lastResults.gp_d = result("gp_d", "uninstall", "REMOVE_DONE", { job_id: "job_d1" });
installCall.resolve(lastResults.gp_d);
await settle();
check("After the removal the game offers Install again", toastTexts().includes(t("toast.removeDone", { name: "Game Delta" })) && primary.dataset.action === "install" && headline.textContent === t("gameCard.state.translated"), `${primary.dataset.action} / ${headline.textContent}`);

// Reattach: an install of Game Alpha already runs (started elsewhere) when the Library loads.
activeInstall = { profile_id: "gp_a", game_name: "Game Alpha", mode: "install", step: "apply" };
await openLibrary();
await click(el("#btn-refresh-game-library"));
check("The card of a game being installed says so", inCard(gameA, "cc-chip")?.textContent === t("gameCard.state.installing"), inCard(gameA, "cc-chip")?.textContent);
check("Kotone talks about the running install", el("#library-companion").children[1]?.textContent === t("kotone.libraryInstalling", { name: "Game Alpha" }), el("#library-companion").children[1]?.textContent);
check("Other games cannot install meanwhile", primaryOf(gameD)?.disabled && inCard(gameD, "cc-game-card-reason")?.textContent === t("gameCard.reason.anotherInstall", { name: "Game Alpha" }), inCard(gameD, "cc-game-card-reason")?.textContent);
const dialoguesBeforeReattach = dialoguesShown;
await click(cardElement(gameA, "open"));
check("Opening the game shows the running install's steps", JSON.stringify(stepRows()) === JSON.stringify([["passed", null], ["passed", null], ["running", "step"], ["pending", null]]) && headline.textContent === t("gameCard.state.installing"), JSON.stringify(stepRows()));
check("The main button is hidden while the install runs", primary.classList.contains("hidden"), primary.className);
await emitInstallStep("gp_a", "install", "apply", "done");
await emitInstallStep("gp_a", "install", "verify", "running");
check("Reattached steps follow the events", JSON.stringify(stepRows()) === JSON.stringify([["passed", null], ["passed", null], ["done", null], ["running", "step"]]), JSON.stringify(stepRows()));
activeInstall = null;
markers.gp_a = installedMarker("gp_a", "job_a1");
lastResults.gp_a = result("gp_a", "install", "INSTALL_DONE", { job_id: "job_a1" });
await emit("k4-translation-install-finished", lastResults.gp_a);
check("A reattached install shows its finish and offers Play", toastTexts().filter((text) => text === t("toast.installDone", { name: "Game Alpha" })).length === 2 && primary.dataset.action === "play" && headline.textContent === t("gameCard.state.installed"), `${primary.dataset.action} / ${headline.textContent}`);
check("Reattaching asked nothing", dialoguesShown === dialoguesBeforeReattach, `${dialoguesShown - dialoguesBeforeReattach} dialogues`);
check("Only the window's own runs called the command", calls("run_k4_translation_install").length === 7, calls("run_k4_translation_install").length);

// Progress percent is the backend's own count, never a milestone number.
await openLibrary();
await click(primaryOf(gameC));
check("Start from the card starts the translation", calls("generate_k4_static_patch_artifact").at(-1)?.payload.profileId === "gp_c", JSON.stringify(calls("generate_k4_static_patch_artifact").at(-1)?.payload));
check("While the AI starts the bar has no value", !bar.classList.contains("hidden") && bar.classList.contains("cc-progress-shell--indeterminate") && bar.getAttribute("aria-valuenow") === null && el("#k4-run-progress-label").classList.contains("hidden"), `${bar.className} now=${bar.getAttribute("aria-valuenow")}`);
check("The progressbar keeps its range", bar.getAttribute("aria-valuemin") === null || bar.getAttribute("aria-valuemin") === "0", bar.getAttribute("aria-valuemin"));
activeGeneration = { profile_id: "gp_c", job_id: "job_c1", game_name: "Game Gamma", completed: 0, total: 40, status: "running" };
await emitGeneration({ profile_id: "gp_c", job_id: "job_c1", status: "running", checkpoint: "translation_started", requested_unit_count: 40, completed_unit_count: 0 });
activeGeneration = { ...activeGeneration, completed: 13 };
await emitGeneration({ profile_id: "gp_c", job_id: "job_c1", status: "running", checkpoint: "unit_completed", requested_unit_count: 40, completed_unit_count: 13 });
check("The bar's value is the real percent (13 of 40)", bar.getAttribute("aria-valuenow") === "32" && !bar.classList.contains("cc-progress-shell--indeterminate") && el("#k4-run-progress").style.width === "32%" && el("#k4-run-progress-label").textContent === "32%", `now=${bar.getAttribute("aria-valuenow")} width=${el("#k4-run-progress").style.width}`);
check("The bar's text is the plain phase", bar.getAttribute("aria-valuetext") === t("progress.phase.translating", { completed: 13, total: 40 }) && el("#k4-run-step").textContent === t("progress.phase.translating", { completed: 13, total: 40 }), bar.getAttribute("aria-valuetext"));
check("The headline carries the same percent", headline.textContent === t("gameCard.state.translating", { percent: 32 }), headline.textContent);
check("Translating offers Pause as the one control that stops it", primary.dataset.action === "pause" && !primary.disabled && !fs.readFileSync(path.join(root, "src", "control-center.html"), "utf8").includes('id="btn-k4-cancel"'), primary.dataset.action);
check("Closing to the tray is explained while translating", !el("#translation-tray-note").classList.contains("hidden"));
check("Kotone's translating line does not repeat the percent", companionBubble() === t("kotone.progressTranslating"), companionBubble());
activeGeneration = null;
generationCall.reject("Translation stopped before every line was translated [K4_GENERATION_STOPPED]");
await settle();

// Developer-only patch steps: hidden (so not reachable by keyboard) until developer mode is on.
check("Advanced patch steps are hidden without developer mode", developerArea.classList.contains("hidden"), developerArea.className);
developerToggle.checked = true;
for (const fn of developerToggle.listeners.get("change") || []) fn({ target: developerToggle });
await settle();
check("Advanced patch steps show in developer mode", developerMode && !developerArea.classList.contains("hidden"), developerArea.className);

// Set up AI: with the local model missing, a game without a translation asks for the AI first.
// D3: the card and the Game page continue that setup in the add-game wizard (Continue setup).
aiInstalled = false;
await openLibrary();
await click(cardElement(gameC, "open"));
check("The Game page offers the AI setup when the model is missing", primary.dataset.action === "continue_setup" && primary.textContent === t("gameCard.action.continueSetup") && headline.textContent === t("gameCard.state.setupAi"), `${primary.dataset.action}: ${primary.textContent}`);
const setupWindowsBefore = calls("open_runtime_setup_window").length;
const aiItem = el("#game-setup-checklist").children.find((row) => row.dataset.item === "ai");
const aiButton = aiItem?.children.find((child) => child.dataset?.setupAction === "setup_ai");
check("The setup checklist marks the AI as needing action", aiItem?.dataset.state === "action" && aiButton?.textContent === t("gameCard.action.setupAi"), `${aiItem?.dataset.state} / ${aiButton?.textContent}`);
await openLibrary();
check("The card shows the AI setup when the model is missing", inCard(gameC, "cc-chip")?.textContent === t("gameCard.state.setupAi") && primaryOf(gameC)?.textContent === t("gameCard.action.continueSetup"), `${inCard(gameC, "cc-chip")?.textContent} / ${primaryOf(gameC)?.textContent}`);
check("Translated games do not need the AI to install or play", primaryOf(gameD)?.dataset.cardAction === "install" && primaryOf(gameA)?.dataset.cardAction === "play", `${primaryOf(gameD)?.dataset.cardAction} / ${primaryOf(gameA)?.dataset.cardAction}`);
await click(primaryOf(gameC));
check("Continue setup on the card opens the wizard at its AI step", !el("#add-game-wizard").classList.contains("hidden") && el("#wizard-step-title").textContent === t("wizard.step.ai") && !el("#btn-wizard-ai-setup").classList.contains("hidden") && activePage() === "page-game", `${el("#wizard-step-title").textContent} / ${activePage()}`);
await click(el("#btn-wizard-close"));
await click(cardElement(gameC, "open"));
for (const fn of el("#game-setup-checklist").listeners.get("click") || []) fn({ target: aiButton, preventDefault() {} });
await settle();
check("Set up AI in the checklist opens the Local AI Setup window for the recommended model", calls("open_runtime_setup_window").length === setupWindowsBefore + 1 && calls("open_runtime_setup_window").at(-1).payload.modelId === "gemma-4-E4B-it-Q4_K_M" && calls("set_runtime_setup_model").at(-1)?.payload.modelId === "gemma-4-E4B-it-Q4_K_M" && activePage() === "page-game" && el("#game-page-error").classList.contains("hidden"), `${activePage()} / ${calls("open_runtime_setup_window").length - setupWindowsBefore}`);

// ===== A finished translation some of whose lines did not pass =====
aiInstalled = true;
const translateRest = el("#btn-translate-rest");
progressByJob.job_d1 = { completed_unit_count: 37, accepted_unit_count: 37, failed_unit_count: 3 };
await click(cardElement(gameD, "open"));
check("Lines that did not pass do not hold the install back", headline.textContent === t("gameCard.state.translatedPartly", { count: 3 }) && primary.dataset.action === "install" && el("#install-result-note").textContent === t("progress.note.untranslated", { count: 3 }), `${headline.textContent} / ${primary.dataset.action} / ${el("#install-result-note").textContent}`);
check("Those lines can be tried again", !translateRest.classList.contains("hidden") && !translateRest.disabled && translateRest.textContent === t("run.translateRest", { count: 3 }), translateRest.textContent);
await click(primary);
check("The install question names the lines that stay in the game's language", el("#kotone-dialogue-message").textContent === `${t("kotone.untranslatedLines", { count: 3 })} ${t("kotone.confirmInstall", { name: "Game Delta" })}`, el("#kotone-dialogue-message").textContent);
await answerDialogue("cancel");
const startsBeforeRest = calls("generate_k4_static_patch_artifact").length;
await click(translateRest);
check("Trying them again starts the translation", calls("generate_k4_static_patch_artifact").length === startsBeforeRest + 1 && calls("generate_k4_static_patch_artifact").at(-1).payload.profileId === "gp_d");

// Another game is opened while this one translates: its end is said in a toast, once.
activeGeneration = { profile_id: "gp_d", job_id: "job_d1", game_name: "Game Delta", completed: 37, total: 40, status: "running" };
await emitGeneration({ profile_id: "gp_d", job_id: "job_d1", status: "running", checkpoint: "translation_in_progress", requested_unit_count: 40, completed_unit_count: 37 });
await openLibrary();
await click(cardElement(gameA, "open"));
activeGeneration = null;
await emitGeneration({ profile_id: "gp_d", job_id: "job_d1", status: "completed", checkpoint: "translation_completed", requested_unit_count: 40, completed_unit_count: 40 });
check("A translation that ends behind another game's page is announced", toastTexts().filter((text) => text === t("toast.translationDone", { name: "Game Delta" })).length === 1, toastTexts().join(" | "));
generationCall.reject("late answer for a page that is closed [K4_GENERATION_STOPPED]");
await settle();

// ===== The publisher updated the game =====
jobsByProfile.gp_d = [{ ...job("gp_d", "job_d1"), job_state: "stale_source_changed" }];
markers.gp_d = installedMarker("gp_d", "job_d1");
await openLibrary();
await click(el("#btn-refresh-game-library"));
check("An updated game that is still translated asks to remove the old translation first", primaryOf(gameD)?.dataset.cardAction === "uninstall" && inCard(gameD, "cc-chip")?.textContent === t("gameCard.state.changed"), `${primaryOf(gameD)?.dataset.cardAction} / ${inCard(gameD, "cc-chip")?.textContent}`);
await click(primaryOf(gameD));
check("The card's button runs the removal after its question", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmUninstall", { name: "Game Delta" }), el("#kotone-dialogue-message").textContent);
await answerDialogue("confirm");
delete markers.gp_d;
installCall.resolve(result("gp_d", "uninstall", "REMOVE_DONE", { job_id: "job_d1" }));
await settle();
check("Then the game goes on with its new lines", primary.dataset.action === "resume" && el("#install-result-note").textContent === t("progress.note.changed"), `${primary.dataset.action} / ${el("#install-result-note").textContent}`);

// ===== A double click on a card's Play =====
markers.gp_a = installedMarker("gp_a", "job_a1");
await openLibrary();
await click(el("#btn-refresh-game-library"));
const launchesBefore = calls("launch_game_profile").length;
const playButton = primaryOf(gameA);
await Promise.all([click(playButton), click(playButton)]);
check("Two quick presses of Play start the game once", calls("launch_game_profile").length === launchesBefore + 1, `${calls("launch_game_profile").length - launchesBefore} starts`);

// ===== Another AI than the local one =====
// The cards on the AI page choose it; the local AI's own panels leave with it.
aiInstalled = false;
delete markers.gp_c;
await click(navButtons.find((b) => b.dataset.page === "model"));
const engineHost = el("#ai-engine");
const engineNode = (match) => descendants(engineHost).find(match);
const engineRadio = (value) => engineNode((node) => node.type === "radio" && node.value === value);
const engineButton = (key) => engineNode((node) => node.selector === "button" && node.textContent === t(key));
const keyInput = () => engineNode((node) => node.type === "password");
const choose = async (value) => { for (const fn of engineRadio(value).listeners.get("change") || []) fn({ target: engineRadio(value) }); await settle(); };
const typeKey = (value) => { keyInput().value = value; for (const fn of keyInput().listeners.get("input") || []) fn({ target: keyInput() }); };
const submitKey = async () => { for (const fn of engineNode((node) => node.selector === "form").listeners.get("submit") || []) fn({ preventDefault() {} }); await settle(); };
const engineError = () => engineNode((node) => node.classList?.contains("cc-analysis-error"));
check("The AI page starts with the AI on this computer", engineRadio("local").checked && !el("#ai-local").classList.contains("hidden"), engineHost.children.length);
await choose("gemini");
check("Choosing Gemini saves the choice and asks for a key", JSON.stringify(calls("set_app_settings").at(-1).payload) === JSON.stringify({ update: { translationEngine: "gemini" } }) && engineRadio("gemini").checked && !keyInput().readOnly && !engineNode((node) => node.selector === "form").classList.contains("hidden"), JSON.stringify(calls("set_app_settings").at(-1).payload));
check("The local AI's panels leave with the choice", el("#ai-local").classList.contains("hidden"));
check("A key is asked for before it can be saved", engineButton("engine.gemini.save").disabled);

// Without a key the game asks for the AI first, and the list leads to the AI page.
await openLibrary();
await click(cardElement(gameC, "open"));
check("Gemini without a key asks to set up the AI", primary.dataset.action === "continue_setup", `${primary.dataset.action}: ${primary.textContent}`);
const geminiItem = el("#game-setup-checklist").children.find((row) => row.dataset.item === "ai");
const geminiButton = geminiItem?.children.find((child) => child.dataset?.setupAction === "setup_ai");
check("The checklist names the missing key", descendants(geminiItem).some((node) => node.textContent === t("setup.ai.geminiMissing")) && Boolean(geminiButton), geminiItem?.children.map((node) => node.textContent).join(" / "));
const setupWindowsSoFar = calls("open_runtime_setup_window").length;
for (const fn of el("#game-setup-checklist").listeners.get("click") || []) fn({ target: geminiButton, preventDefault() {} });
await settle();
check("Its button opens the AI page, not the local AI's setup", activePage() === "page-model" && calls("open_runtime_setup_window").length === setupWindowsSoFar, activePage());

typeKey("wrong-key");
await submitKey();
check("A key Google does not accept says so and stays in its field", engineError().textContent === t("error.cloudKeyRejected") && !engineError().classList.contains("hidden") && keyInput().value === "wrong-key", engineError().textContent);
typeKey("good-key");
await submitKey();
check("A working key is saved, named in short and cleared from its field", calls("save_gemini_key").at(-1).payload.apiKey === "good-key" && keyInput().value === "" && engineNode((node) => node.textContent === t("engine.gemini.saved", { key: "good...-key" })) && engineError().classList.contains("hidden"), engineError().textContent);

// The start tells what leaves the computer and what it takes.
await openLibrary();
await click(cardElement(gameC, "open"));
check("With a key the game can start, without a local AI", primary.dataset.action === "start" && !primary.disabled, `${primary.dataset.action} / ${primary.disabled}`);
const startsBeforeGemini = calls("generate_k4_static_patch_artifact").length;
await click(primary);
check("Counting the lines shows at once, and a second press starts nothing more", el("#k4-run-step").textContent === t("progress.phase.preparingAi") && primary.disabled && !dialogue.open, `${el("#k4-run-step").textContent} / ${primary.disabled}`);
await click(primary);
estimate.resolve({ lines: 3258, requests: 41, paid_cost_usd: 1.5 });
await settle();
check("The lines are counted once", calls("estimate_gemini_run").length === 1, calls("estimate_gemini_run").length);
check("Gemini asks before the text goes to Google", dialogue.open && el("#kotone-dialogue-message").textContent === t("kotone.confirmGemini", { name: "Game Gamma", lines: 3258, requests: 41, cost: "1.50" }) && calls("generate_k4_static_patch_artifact").length === startsBeforeGemini, el("#kotone-dialogue-message").textContent);
await answerDialogue("cancel");
check("Cancel sends nothing and leaves the game ready to start", calls("generate_k4_static_patch_artifact").length === startsBeforeGemini && primary.dataset.action === "start" && !primary.disabled, `${primary.dataset.action} / ${primary.disabled}`);
await click(primary);
await answerDialogue("start");
check("The answer starts the translation", calls("generate_k4_static_patch_artifact").length === startsBeforeGemini + 1, calls("generate_k4_static_patch_artifact").length);
activeGeneration = { profile_id: "gp_c", job_id: "job_c1", game_name: "Game Gamma", completed: 80, total: 200, status: "running" };
await emitGeneration({ profile_id: "gp_c", job_id: "job_c1", status: "running", checkpoint: "cloud_waiting", last_error: "41", requested_unit_count: 200, completed_unit_count: 80 });
check("A wait for Google's limit is told with its seconds, not as an error", el("#k4-run-step").textContent === t("progress.phase.cloudWaiting", { seconds: "41" }) && el("#status-last-error").classList.contains("hidden") && primary.dataset.action === "pause", `${el("#k4-run-step").textContent} / ${el("#status-last-error").textContent}`);
await emitGeneration({ profile_id: "gp_c", job_id: "job_c1", status: "running", checkpoint: "cloud_model_changed", last_error: "Gemini 3.8 Flash", requested_unit_count: 200, completed_unit_count: 80 });
check("A change of the model is told", el("#k4-run-step").textContent === t("progress.phase.cloudModelChanged", { model: "Gemini 3.8 Flash" }), el("#k4-run-step").textContent);
await emitGeneration({ profile_id: "gp_c", job_id: "job_c1", status: "running", checkpoint: "translation_in_progress", requested_unit_count: 200, completed_unit_count: 160 });
check("The next lines bring the plain phase back", el("#k4-run-step").textContent === t("progress.phase.translating", { completed: 160, total: 200 }), el("#k4-run-step").textContent);
activeGeneration = null;
jobsByProfile.gp_c = [job("gp_c", "job_c1")];
jobsByProfile.gp_c[0].patch_build_state = "not_started";
progressByJob.job_c1 = { total_unit_count: 200, attempted_unit_count: 160, completed_unit_count: 160, accepted_unit_count: 160 };
generationCall.reject("K4 generation stopped after 160/200 units; translated lines are saved for resume: You exceeded your current quota [CLOUD_DAILY_LIMIT] [K4_GENERATION_INTERRUPTED]");
await settle();
const dailyText = el("#status-last-error").textContent;
check("The end of the free day says when it goes on", !el("#status-last-error").classList.contains("hidden") && /\d{2}[:.]\d{2}/.test(dailyText) && dailyText.startsWith(t("error.cloudDailyLimit", { time: "|" }).split("|")[0]), dailyText);

// Colab: the start opens the steps instead of a translation.
await click(navButtons.find((b) => b.dataset.page === "model"));
await choose("colab");
await openLibrary();
await click(cardElement(gameC, "open"));
const startsBeforeColab = calls("generate_k4_static_patch_artifact").length;
await click(primary);
check("Colab opens its steps and starts nothing here", el("#colab-dialog").open && calls("generate_k4_static_patch_artifact").length === startsBeforeColab && el("#colab-title").textContent === t("colab.title", { name: "Game Gamma" }), `${primary.dataset.action} / ${el("#colab-title").textContent}`);
await click(el("#btn-colab-create"));
check("The notebook is written, then Colab opens with it", calls("export_colab_notebook").at(-1)?.payload.profileId === "gp_c" && calls("open_colab").at(-1)?.payload.notebookPath.endsWith(".ipynb") && el("#colab-file").textContent === t("colab.file", { file: "Kotone-Game Gamma-job_c1.ipynb", count: 3100 }) && el("#btn-colab-create").textContent === t("colab.createAgain"), el("#colab-file").textContent);
const colabCheck = intervals.find((item) => item.ms === 6000);
await colabCheck.run();
await settle();
check("A look into Downloads that finds nothing stays quiet", calls("import_colab_result").at(-1)?.payload.profileId === "gp_c" && calls("import_colab_result").at(-1).payload.path === null && el("#colab-dialog").open && el("#colab-error").classList.contains("hidden"));
colabImport = () => { throw new Error("The file is not a Kotone result [COLAB_RESULT_INVALID]"); };
await click(el("#btn-colab-import"));
check("A wrong file picked by hand says so", calls("import_colab_result").at(-1).payload.path === "C:\\Users\\me\\Desktop\\result.json" && el("#colab-error").textContent === t("error.colabResultInvalid") && !el("#colab-error").classList.contains("hidden"), el("#colab-error").textContent);
colabImport = () => null;
await click(el("#btn-colab-import"));
check("A file without new lines says so", el("#colab-error").textContent === t("colab.nothingNew"), el("#colab-error").textContent);
colabImport = () => ({ translated: 3098, rejected: 2 });
await colabCheck.run();
await settle();
check("A found result closes the steps and is announced once", !el("#colab-dialog").open && toastTexts().filter((text) => text === t("toast.colabImportedPartly", { name: "Game Gamma", count: 3098, rejected: 2 })).length === 1, toastTexts().join(" | "));
await click(navButtons.find((b) => b.dataset.page === "model"));
// Arrow keys pass a card before its choice is saved.
for (const value of ["gemini", "local"]) for (const fn of engineRadio(value).listeners.get("change") || []) fn({ target: engineRadio(value) });
await settle();
check("The last of two quick choices wins", translationEngine.engine === "local" && engineRadio("local").checked && !el("#ai-local").classList.contains("hidden"), translationEngine.engine);
const looksBefore = calls("import_colab_result").length;
await colabCheck.run();
check("No look into Downloads while another AI is chosen", calls("import_colab_result").length === looksBefore);

const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection|TypeError|Kotone dialogue/.test(line));
check("No reference errors or unhandled rejections", referenceErrors.length === 0, referenceErrors.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
