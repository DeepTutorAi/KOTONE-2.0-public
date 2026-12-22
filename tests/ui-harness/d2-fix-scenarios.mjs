// Drives src/control-center.js with a stubbed DOM and Tauri bridge to check the D2 review fixes:
// scroll and focus on page change, Analyze again and Locate returning to the game, the Ctrl+digit
// guard while the dialogue box is open, the Library revisit reading only the open game, the job
// list and character review text, translatable error messages, the one-at-a-time hint on the
// Game page, the fix action, the changed-files companion line and the diagnostics notice.
// Usage: node d2-fix-scenarios.mjs <repoRoot>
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
    this.disabled = false;
    this.title = "";
    this.scrollTop = 0;
    this.scrolledIntoView = 0;
    this.pageTitles = [];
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
  querySelector(sel) { return sel === ".cc-section-heading h3" ? this.heading ?? null : null; }
  querySelectorAll(sel) { return sel === ".cc-page-title" ? this.pageTitles : []; }
  closest() { return null; }
  // A page holds the elements marked with its id as their page.
  contains(node) { return Boolean(node) && node.page === this.id; }
  // An element inside a hidden container is not visible either.
  checkVisibility() { return !this.classList.contains("hidden") && (!this.container || this.container.checkVisibility()); }
  focus() { globalThis.document.activeElement = this; }
  blur() {}
  select() {}
  scrollIntoView() { this.scrolledIntoView += 1; }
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
// An element found by an #id selector carries that id, like a real element.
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
// Page titles live on their pages; the Game page sections have headings.
for (const [name, titleSelector] of [["library", "#library-title"], ["game", "#game-title"]]) {
  const title = el(titleSelector);
  title.page = `page-${name}`;
  pageByName(name).pageTitles = [title];
}
// The Game title sits in #game-content, which is hidden while no game is open.
el("#game-title").container = el("#game-content");
for (const [section, heading] of [["#dashboard-k4-run", "run-heading"], ["#game-jobs-section", "#translation-history-title"], ["#game-characters-section", "#game-characters-title"]]) {
  el(section).heading = el(heading);
}

function deferred() {
  let resolve;
  let reject;
  const promise = new Promise((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const profile = (id, name, extra = {}) => ({
  profile_id: id,
  display_name: name,
  canonical_installation_path: `C:\\Games\\${name}`,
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
  ...extra,
});
let gameA = profile("gp_a", "Game Alpha");
let gameB = profile("gp_b", "Game Beta");
const gameC = profile("gp_c", "Game Gamma");

const activeModel = { model_id: "gemma-4-E4B-it-Q4_K_M", display_name: "Gemma 4 E4B", provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp", source: "default", fallback_reason: null };
const k4Status = () => ({
  overall_status: "implemented_unverified", backend_status: "backend_tested", real_ai_model_runtime: "not_proven", real_game_e2e: "not_proven", real_game_write: "not_performed",
  model_runtime_gate: {
    status: "model_ready", target_language: "th", active_model: activeModel,
    runtime_status: {
      active_model: activeModel, provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp",
      installed_state: "installed", active_state: "active", loaded_state: "not_loaded", running_state: "not_running",
      health_state: "unknown", provider_state: "provider_not_ready", status_detail: "Runtime is not running.",
      diagnostics: { installation_state: "installed", active_model_verified_for_provider: true, owned_server_running: false, owned_server_identity_present: false, owned_server_model_matches_active: false, health_probe_attempted: false },
    },
    generation_admission: {
      decision: "model_ready", admitted: true, active_model: activeModel, provider_id: "local-llama-cpp", provider_kind: "local_llama_cpp",
      loaded_state: "not_loaded", running_state: "not_running", health_state: "unknown", provider_state: "provider_not_ready", generation_in_flight: false, status_detail: "Ready.",
    },
    supported_target_languages: ["th"], context_window_tokens: 8192, min_recommended_context_for_vn: 4096, limitations: [], reasons: [],
  },
  stages: [], operations: [], blockers: [],
});

const tauriListeners = new Map();
const invokeCalls = [];
let libraryProfiles = [gameA, gameB, gameC];
let activeGeneration = null;
const jobsByProfile = {
  gp_a: [
    { job_id: "job_a2", profile_id: "gp_a", job_state: "ready_for_translation", patch_build_state: "not_started", model_identity: "Gemma 4 E4B", updated_at: "2026-11-15 10:00:00" },
    { job_id: "job_a1", profile_id: "gp_a", job_state: "interrupted", patch_build_state: "not_started", model_identity: null, updated_at: "2026-11-14 09:00:00" },
  ],
  gp_b: [],
  gp_c: [{ job_id: "job_c1", profile_id: "gp_c", job_state: "stale_source_changed", patch_build_state: "not_started", updated_at: "2026-11-13 08:00:00" }],
};
const characters = [
  { profile_id: "gp_a", speaker_name: "Alice", display_name_th: "อลิซ", gender: "female", bio_th: null, personality_th: "ร่าเริง", analysis_confidence: "high", analysis_source: "ai_deep", evidence_count: 3, extract_source: "ai_proposed", user_verified: false, created_at: "x", updated_at: "x" },
];
let relinkCall = null;
let analysisCall = null;
let chooseCover = null;
const analysisReport = (rootDir) => ({
  analysis_id: "analysis-1",
  canonical_path: rootDir,
  identity: { root_dir: rootDir, name: "Game Alpha" },
  engine: { detected_engine: "renpy", confidence: "high", evidence: [] },
  executable: { canonical_path: `${rootDir}\\Game.exe`, filename: "Game.exe", architecture: "x64" },
  safety: { classification: "safe_offline", risk_signals: [] },
  capabilities: { static_patch: "candidate", game_bridge: "manual_review", overlay: "recommended_fallback" },
  translation_support: "ready",
  warnings: [],
});
const responses = {
  get_runtime_readiness: () => ({ runtime_state: "stopped", model_state: "not_loaded", api_health: "unknown", health_ok: false, status_detail: "Runtime stopped" }),
  get_active_ai_source: () => ({ source_kind: "local", model_id: activeModel.model_id, display_name: activeModel.display_name }),
  get_active_k4_generation: () => activeGeneration,
  list_game_profiles: () => libraryProfiles,
  get_game_profile_patch_marker_status: ({ profileId }) => ({ profile_id: profileId, marker_path: "marker.json", state: "missing", blockers: [], marker: null }),
  get_k4_static_pipeline_status: () => k4Status(),
  list_translation_jobs: ({ profileId } = {}) => jobsByProfile[profileId] ?? [],
  get_translation_job_progress: ({ jobId }) => {
    if (jobId === "job_a1") throw new Error("Progress could not be read");
    return { job_id: jobId, total_unit_count: 40, completed_unit_count: 18, accepted_unit_count: 17, failed_unit_count: 1, review_unit_count: 0 };
  },
  get_k4_static_patch_artifact_status: ({ jobId }) => ({ job: { ...jobsByProfile.gp_a[0], job_id: jobId }, artifact_ready: false, artifact_root: "C:\\Kotone\\artifacts", manifest_path: "C:\\Kotone\\artifacts\\manifest.json", manifest: null, blockers: [] }),
  list_character_metadata: ({ profileId }) => (profileId === "gp_a" ? characters : []),
  refresh_character_metadata_from_profile: ({ profileId }) => (profileId === "gp_a" ? characters : []),
  get_app_settings: () => ({ close_to_tray: true, keep_awake_during_translation: true, developer_mode: false, ui_language: "th", theme: "system" }),
  list_configured_cloud_providers: () => [],
  list_game_covers: () => [],
  ensure_game_cover: ({ profileId }) => ({ profile_id: profileId, file_path: null, source: "none_found", updated_at: "2026-11-15 10:00:00" }),
  choose_game_cover_file: () => chooseCover(),
  analyze_game_path: ({ path: selected }) => { analysisCall = deferred(); return analysisCall.promise.then(() => analysisReport(selected)); },
  relink_game_profile: ({ request }) => { relinkCall = request; const relinked = { ...gameA, canonical_installation_path: request.target.canonicalInstallationPath, revision: request.expectedRevision + 1 }; gameA = relinked; libraryProfiles = [gameA, gameB, gameC]; return { profile: relinked, settings: {}, match_result: null }; },
  select_game_directory: () => "D:\\Moved\\Game Alpha",
  cancel_game_analysis: () => null,
  // D4: every game's setup facts and install status are part of its status.
  get_game_setup_facts: ({ profileId }) => ({ profile_id: profileId, characters_analyzed_at: "2026-11-15 10:00:00", character_review: null }),
  get_k4_translation_install_status: () => ({ active: null, last_result: null }),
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
let clipboardFails = true;
Object.defineProperty(globalThis, "navigator", { value: { clipboard: { writeText: async () => { if (clipboardFails) throw new Error("clipboard denied"); } } }, configurable: true });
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
const click = async (element) => { element.focus(); for (const fn of element.listeners.get("click") || []) fn({ target: element, preventDefault() {} }); await settle(); };
const calls = (cmd) => invokeCalls.filter((c) => c.cmd === cmd);
const activePage = () => pages.find((page) => page.classList.contains("active"))?.id;
const cardElement = (game, action) => [...created].reverse().find((item) => item.dataset.action === action && item.dataset.profileId === game.profile_id);
const cardRoot = (game) => el("#game-library-list").children.find((item) => item.dataset.profileId === game.profile_id);
const descendants = (node) => [node, ...node.children.flatMap((child) => (child instanceof FakeElement ? descendants(child) : []))];
const inCard = (game, className) => descendants(cardRoot(game)).find((node) => node.classList?.contains(className));
const openLibrary = async () => click(navButtons.find((b) => b.dataset.page === "library"));
// Every part of a card lives on the Library page.
const libraryCard = (game, action) => {
  for (const node of descendants(cardRoot(game))) node.page = "page-library";
  return cardElement(game, action);
};
const key = (k) => { let prevented = false; for (const fn of docListeners.get("keydown") || []) fn({ ctrlKey: true, key: k, preventDefault() { prevented = true; } }); return prevented; };

const { t, setUiLanguage, applyTranslations } = await import(pathToFileURL(path.join(root, "src", "i18n.js")).href);
await import(pathToFileURL(path.join(root, "src", "control-center.js")).href);
for (const fn of window.handlers.get("DOMContentLoaded") || []) await fn();
await settle();

// Kotone names a changed game by what happened to its files.
const bubble = el("#library-companion").children[1];
check("Kotone says the files changed for a changed game", bubble?.textContent === t("kotone.libraryGameChanged", { name: "Game Gamma" }), bubble?.textContent);

// A page switch starts at the top, and focus left on the hidden Library moves to the Game title.
const main = el(".cc-main");
main.scrollTop = 817;
check("No game is open before the first card is opened", el("#game-content").classList.contains("hidden"));
await click(libraryCard(gameA, "open"));
check("Opening a game from a scrolled Library starts at the top", activePage() === "page-game" && main.scrollTop === 0, `${activePage()} scrollTop=${main.scrollTop}`);
check("Focus moves from the hidden card to the Game title", document.activeElement === el("#game-title"), document.activeElement?.selector);

// The job list and character review speak the UI language, without internal ids.
const jobList = el("#translation-history-list");
const jobCards = jobList.children;
const jobText = (card) => descendants(card).map((node) => node.textContent).join(" | ");
// The job id is kept only in hidden developer-mode parts, which developer mode shows and hides.
const shownJobText = (card) => descendants(card).filter((node) => !node.classList?.contains("hidden")).map((node) => node.textContent).join(" | ");
const jobIdParts = (jobCards[0] ? descendants(jobCards[0]) : []).filter((node) => node.textContent === "job_a2" || node.textContent === t("jobs.jobId"));
check("Jobs are numbered, newest first, with no job id", jobCards.length === 2
  && jobCards[0].children[0].children[0].textContent === t("jobs.title", { number: 2 })
  && jobCards[1].children[0].children[0].textContent === t("jobs.title", { number: 1 })
  && !shownJobText(jobCards[0]).includes("job_a2")
  && jobIdParts.length === 2 && jobIdParts.every((node) => node.classList.contains("hidden") && node.getAttribute("data-developer-only") !== null), jobCards.map(jobText).join(" || "));
check("A job state shows in Thai", jobCards[0].children[0].children[1].textContent === t("jobs.state.ready") && jobCards[1].children[0].children[1].textContent === t("jobs.state.interrupted"));
check("Job progress uses lines, not units", jobText(jobCards[0]).includes(t("jobs.progressValue", { percent: 45, completed: 18, total: 40, accepted: 17, failed: 1, review: 0 })), jobText(jobCards[0]));
check("A job whose progress could not be read says so instead of 0%", jobText(jobCards[1]).includes(t("jobs.progressUnknown")) && !jobText(jobCards[1]).includes("0%"), jobText(jobCards[1]));
check("A job without a model says it was not recorded", jobText(jobCards[1]).includes(t("jobs.modelNotRecorded")));
check("The patch placeholder row is gone", !jobText(jobCards[0]).toLowerCase().includes("not started") && !jobText(jobCards[0]).includes("Patch"));
check("The job count is translated", el("#translation-history-status").textContent === t("jobs.statusCount", { count: 2 }), el("#translation-history-status").textContent);
const characterPanel = descendants(el("#game-characters")).map((node) => node.textContent).join(" | ");
check("Character review is in Thai", characterPanel.includes(t("character.analyze")) && characterPanel.includes(t("character.female")) && characterPanel.includes(t("character.thaiName"))
  && characterPanel.includes(t("character.needsReview")) && characterPanel.includes(t("character.confirm")) && characterPanel.includes(t("character.unknown"))
  && !/Refresh Proposals|Needs review|Confidence|No Thai display name/.test(characterPanel), characterPanel);
check("Character count is translated", el("#character-metadata-status").textContent === t("character.statusCount", { count: 1 }), el("#character-metadata-status").textContent);

// A language switch translates the job list and an error message that is on screen.
chooseCover = () => { throw new Error("The image is larger than 15 MB [COVER_FILE_TOO_LARGE]"); };
await click(el("#btn-game-cover-choose"));
check("A cover error shows on the Game page", el("#game-page-error").textContent === t("cover.errorTooLarge") && !el("#game-page-error").classList.contains("hidden"), el("#game-page-error").textContent);
const translatedElements = () => created.filter((node) => node.getAttribute("data-i18n") !== null);
const fakeRoot = { querySelectorAll: (sel) => {
  const match = /^\[([\w-]+)\]$/.exec(sel);
  return match ? [...new Set([...created, ...elements.values()])].filter((node) => node.getAttribute(match[1]) !== null) : [];
} };
setUiLanguage("en");
applyTranslations(fakeRoot);
check("The cover error switches language", el("#game-page-error").textContent === t("cover.errorTooLarge") && /15 MB/.test(el("#game-page-error").textContent) && /Choose/.test(el("#game-page-error").textContent), el("#game-page-error").textContent);
check("The job heading switches language", jobCards[0].children[0].children[0].textContent === "Translation 2", jobCards[0].children[0].children[0].textContent);
setUiLanguage("th");
applyTranslations(fakeRoot);
check("Translated elements exist", translatedElements().length > 0);

// A plain backend error replaces a translated one and is not overwritten by a language switch.
chooseCover = () => { throw new Error("Cover worker failed [COVER_WORKER_FAILED]"); };
await click(el("#btn-game-cover-choose"));
check("An unknown cover error keeps the backend reason", el("#game-page-error").textContent === t("cover.errorGeneric", { reason: "Cover worker failed" }), el("#game-page-error").textContent);

// Ctrl+digit leaves the page alone while the dialogue box asks a question.
await click(el("#btn-game-remove"));
check("Remove asks in the dialogue box", el("#kotone-dialogue").open === true);
key("1");
check("Ctrl+1 does not switch pages behind the dialogue", activePage() === "page-game", activePage());
const cancel = el("#kotone-dialogue-choices").children.find((button) => button.dataset.choice === "cancel");
await click(cancel);
check("Ctrl+1 works again after the dialogue closes", key("1") && activePage() === "page-library", activePage());
await settle();

// A return to the Library reads only the open game again; Refresh reads every game.
invokeCalls.length = 0;
await click(libraryCard(gameA, "open"));
invokeCalls.length = 0;
await click(el("#btn-game-back"));
await settle();
const markerIds = calls("get_game_profile_patch_marker_status").map((c) => c.payload.profileId).sort().join(",");
const jobIds = calls("list_translation_jobs").map((c) => c.payload.profileId).sort().join(",");
check("Back to Library re-lists the games once", calls("list_game_profiles").length === 1, calls("list_game_profiles").length);
check("Back to Library re-reads only the open game", markerIds === "gp_a" && jobIds === "gp_a" && calls("list_game_covers").length === 0, `${markerIds} / ${jobIds} / covers ${calls("list_game_covers").length}`);
check("Back to Library checks the running translation", calls("get_active_k4_generation").length >= 1);
invokeCalls.length = 0;
await click(el("#btn-refresh-game-library"));
await settle();
check("Refresh reads every game and the covers", calls("get_game_profile_patch_marker_status").length === 3 && calls("list_translation_jobs").length === 3 && calls("list_game_covers").length === 1,
  `${calls("get_game_profile_patch_marker_status").length} markers, ${calls("list_translation_jobs").length} jobs, ${calls("list_game_covers").length} covers`);

// Analyze again (D3: the add-game wizard in relink mode): the wizard says which game, offers no
// way to add it as a new game, and returns to the game.
const wizardShown = () => !el("#add-game-wizard").classList.contains("hidden");
await click(libraryCard(gameA, "open"));
await click(el("#btn-game-reanalyze"));
check("Analyze again names the game in the wizard", wizardShown() && el("#wizard-title").textContent === t("wizard.relinkTitle", { name: "Game Alpha" }) && el(".cc-layout").classList.contains("hidden"), `${wizardShown()} / ${el("#wizard-title").textContent}`);
check("A saved game being checked again is never offered as a new game", el("#btn-wizard-next").classList.contains("hidden") && calls("match_game_profile").length === 0 && calls("create_game_profile").length === 0);
check("The relink shows its two steps with the check current", JSON.stringify(el("#wizard-steps").children.map((row) => [row.dataset.status, row.getAttribute("aria-current")])) === JSON.stringify([["done", null], ["current", "step"]]), JSON.stringify(el("#wizard-steps").children.map((row) => row.dataset.status)));
analysisCall.resolve();
await settle();
check("The relink keeps the revision", relinkCall?.profileId === "gp_a" && relinkCall.expectedRevision === 1, JSON.stringify(relinkCall));
check("After Analyze again the game page opens", activePage() === "page-game" && el("#game-title").textContent === "Game Alpha" && !wizardShown(), activePage());
check("Analyze again says it finished", el("#toast-region").children.at(-1)?.children[0]?.textContent === t("toast.gameReanalyzed", { name: "Game Alpha" }));
check("The wizard closes after the relink and the pages show again", !wizardShown() && !el(".cc-layout").classList.contains("hidden"));

// Locate from a card for a game that is not open: the game page opens with its status loaded.
gameB = { ...gameB, installation_status: "missing" };
libraryProfiles = [gameA, gameB, gameC];
await openLibrary();
await click(el("#btn-refresh-game-library"));
check("A missing game offers Locate", cardElement(gameB, "primary")?.dataset.cardAction === "locate", cardElement(gameB, "primary")?.dataset.cardAction);
responses.relink_game_profile = ({ request }) => { relinkCall = request; gameB = { ...gameB, installation_status: "available", canonical_installation_path: request.target.canonicalInstallationPath, revision: request.expectedRevision + 1 }; libraryProfiles = [gameA, gameB, gameC]; return { profile: gameB, settings: {}, match_result: null }; };
const pipelineBefore = calls("get_k4_static_pipeline_status").length;
await click(libraryCard(gameB, "primary"));
check("Locate analyzes the chosen folder for that game", wizardShown() && el("#wizard-title").textContent === t("wizard.relinkTitle", { name: "Game Beta" }) && calls("analyze_game_path").at(-1)?.payload.path === "D:\\Moved\\Game Alpha", el("#wizard-title").textContent);
// Closing before the check ends returns to that game's page and stops the check (D3: the
// wizard's Close replaces the Add game page's Back).
const cancelsBefore = calls("cancel_game_analysis").length;
await click(el("#btn-wizard-close"));
check("Closing during a relink opens that game's page", !wizardShown() && activePage() === "page-game" && el("#game-title").textContent === "Game Beta" && calls("get_k4_static_pipeline_status").length > pipelineBefore && calls("cancel_game_analysis").length === cancelsBefore + 1, activePage());
const relinksBefore = calls("relink_game_profile").length;
analysisCall.resolve();
await settle();
check("A check stopped by closing neither relinks nor moves the user", activePage() === "page-game" && calls("relink_game_profile").length === relinksBefore && !wizardShown(), activePage());
// Locate again; the user closes the wizard while the relink is being saved.
const locateRelink = deferred();
const relinkWithoutWait = responses.relink_game_profile;
responses.relink_game_profile = async (payload) => { await locateRelink.promise; return relinkWithoutWait(payload); };
await click(libraryCard(gameB, "primary"));
analysisCall.resolve();
await settle();
check("Locate saves the game at the chosen folder", wizardShown() && el("#wizard-check-status").textContent === t("wizard.check.relinking"), el("#wizard-check-status").textContent);
await click(el("#btn-wizard-close"));
locateRelink.resolve();
await settle();
check("A relink finished after leaving does not move the user", activePage() === "page-game" && relinkCall.profileId === "gp_b" && !wizardShown(), activePage());
check("The relinked game's card is read again", cardElement(gameB, "primary")?.dataset.cardAction !== "locate", cardElement(gameB, "primary")?.dataset.cardAction);

// Analyze again pressed twice: only the newer re-analysis relinks the game, once.
const analysisCalls = [];
responses.analyze_game_path = ({ path: selected }) => { const call = deferred(); analysisCalls.push(call); return call.promise.then(() => analysisReport(selected)); };
let relinkGate = deferred();
const relinkRequests = [];
responses.relink_game_profile = async ({ request }) => {
  relinkRequests.push(request);
  await relinkGate.promise;
  gameA = { ...gameA, revision: request.expectedRevision + 1 };
  libraryProfiles = [gameA, gameB, gameC];
  return { profile: gameA, settings: {}, match_result: null };
};
await openLibrary();
await click(libraryCard(gameA, "open"));
await click(el("#btn-game-reanalyze"));
await click(el("#btn-wizard-close"));
await click(libraryCard(gameA, "open"));
await click(el("#btn-game-reanalyze"));
analysisCalls[1].resolve();
await settle();
analysisCalls[0].resolve();
await settle();
relinkGate.resolve();
await settle();
check("Analyze again twice relinks the game once", relinkRequests.length === 1 && activePage() === "page-game", `${relinkRequests.length} relinks, ${activePage()}`);

// Add game after a relink starts an empty add-game wizard.
await openLibrary();
await click(el("#btn-library-add-game"));
check("Add game opens the wizard for a new game", wizardShown() && el("#wizard-title").textContent === t("library.addGame") && el("#wizard-step-title").textContent === t("wizard.step.choose") && el("#wizard-path-row").classList.contains("hidden") && el("#wizard-steps").children.length === 7, el("#wizard-title").textContent);
await click(el("#btn-wizard-close"));
check("Closing an empty Add game returns to the Library", !wizardShown() && activePage() === "page-library", activePage());

// The fix action on a game whose job needs attention shows the job list.
jobsByProfile.gp_b = [{ job_id: "job_b1", profile_id: "gp_b", job_state: "blocked_needs_font_plan", patch_build_state: "not_started", updated_at: "2026-11-15 11:00:00" }];
await click(el("#btn-refresh-game-library"));
check("A blocked job gives the fix action", cardElement(gameB, "primary")?.dataset.cardAction === "fix", cardElement(gameB, "primary")?.dataset.cardAction);
const jobsSectionScrolls = el("#game-jobs-section").scrolledIntoView;
await click(libraryCard(gameB, "primary"));
check("Fix opens the game at its job list", activePage() === "page-game" && el("#game-jobs-section").scrolledIntoView === jobsSectionScrolls + 1 && document.activeElement === el("#translation-history-title"), document.activeElement?.selector);
check("The blocked job says what it needs", jobText(el("#translation-history-list").children[0]).includes(t("jobs.state.needsFont")));

// While another game translates, the Game page says why Start is disabled, in visible text.
activeGeneration = { profile_id: "gp_c", job_id: "job_c1", game_name: "Game Gamma", completed: 5, total: 40, status: "running" };
await openLibrary();
await click(libraryCard(gameA, "open"));
const primary = el("#btn-k4-primary");
const reason = el("#k4-primary-reason");
check("Start is disabled while another game translates", primary.disabled, `${primary.textContent} disabled=${primary.disabled}`);
check("The reason is visible text tied to the button", !reason.classList.contains("hidden") && reason.textContent === t("gameCard.reason.oneAtATime", { name: "Game Gamma" }) && primary.getAttribute("aria-describedby") === "k4-primary-reason", reason.textContent);
activeGeneration = null;
await openLibrary();
await click(libraryCard(gameA, "open"));
check("The reason goes away when nothing translates", reason.classList.contains("hidden") && reason.textContent === "" && primary.getAttribute("aria-describedby") === null, `${reason.textContent} / ${primary.getAttribute("aria-describedby")}`);

// Copy Diagnostics: a later success hides the earlier failure notice, and only that notice.
// D5: the copy notice lives with Copy Diagnostics on the Developer page (#diagnostics-error);
// the AI page keeps its own model notice, which a copy must not touch.
const notice = el("#diagnostics-error");
const modelNotice = el("#model-catalog-error");
await click(el("#btn-copy-diag"));
check("A failed copy shows its notice", !notice.classList.contains("hidden") && notice.textContent.includes("clipboard denied"), notice.textContent);
clipboardFails = false;
await click(el("#btn-copy-diag"));
check("A later successful copy hides the failure notice", notice.classList.contains("hidden"));
clipboardFails = true;
await click(el("#btn-copy-diag"));
modelNotice.textContent = "The model list could not be read.";
modelNotice.classList.remove("hidden");
clipboardFails = false;
await click(el("#btn-copy-diag"));
check("A successful copy leaves another notice in place", !modelNotice.classList.contains("hidden") && modelNotice.textContent === "The model list could not be read." && notice.classList.contains("hidden"), modelNotice.textContent);

const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection|TypeError|Missing UI text/.test(line));
check("No reference errors, missing text or unhandled rejections", referenceErrors.length === 0, referenceErrors.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
