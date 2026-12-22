// Drives src/control-center.js as a real ES module with a stubbed DOM and Tauri bridge to check
// the D2 Library and Game pages: startup reattach while the library loads, cards built from
// list_game_profiles, the one-translation-at-a-time rule, covers, the empty library, opening a
// game from its card, starting from a card, rename with the profile revision, and remove.
// Usage: node d2-library-scenarios.mjs <repoRoot>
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
    this.html = "";
    this.value = "";
    this.checked = false;
    this.disabled = false;
    this.title = "";
    created.push(this);
  }
  set className(value) { this.classList = new FakeClassList(); String(value).split(/\s+/).filter(Boolean).forEach((name) => this.classList.add(name)); }
  get className() { return [...this.classList.values].join(" "); }
  get textContent() { return this.text; }
  set textContent(value) { this.text = String(value ?? ""); this.html = this.text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;"); }
  get innerHTML() { return this.html; }
  set innerHTML(value) { this.html = String(value ?? ""); this.text = ""; }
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
const navPages = ["library", "game", "add-game", "model", "settings", "chat-test", "cloud-chat-test"];
const navButtons = navPages.map((page) => { const b = new FakeElement(`nav:${page}`); b.dataset.page = page; return b; });
const pages = navPages.map((page) => { const p = new FakeElement(`page:${page}`); p.id = `page-${page}`; return p; });
const docListeners = new Map();
const el = (sel) => { if (!elements.has(sel)) elements.set(sel, new FakeElement(sel)); return elements.get(sel); };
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
const gameA = profile("gp_a", "Game Alpha");
let gameB = profile("gp_b", "Game Beta", { source_language_override: "ja", user_notes: "Route A first", revision: 3 });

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
      installed_state: "installed", active_state: "active", loaded_state: "not_loaded", running_state: "not_running",
      health_state: "unknown", provider_state: "provider_not_ready", status_detail: "Runtime is not running.",
      diagnostics: { installation_state: "installed", active_model_verified_for_provider: true, owned_server_running: false, owned_server_identity_present: false, owned_server_model_matches_active: false, health_probe_attempted: false },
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

const tauriListeners = new Map();
const invokeCalls = [];
let libraryProfiles = [gameA, gameB];
const startupLibraryList = deferred();
let firstLibraryList = startupLibraryList;
let activeGeneration = { profile_id: "gp_a", job_id: "job_a1", game_name: "Game Alpha", completed: 5, total: 40, status: "running" };
const jobA = { job_id: "job_a1", profile_id: "gp_a", job_state: "ready_for_translation", patch_build_state: "not_started" };
let coverRows = [{ profile_id: "gp_b", file_path: null, source: "none_found", updated_at: "2026-11-15 10:00:00" }];
// Like the backend, a filled-in cover is stored, so the next list_game_covers returns it. The
// first fill-in waits until the scenario releases it, so the Game page opens before it answers.
const startupEnsure = deferred();
const coverPath = (profileId) => `C:\\Kotone\\covers\\${profileId}-1a2b3c4d.png`;
const coverUrl = (profileId) => `http://asset.localhost/${encodeURIComponent(coverPath(profileId))}`;
let ensureCover = async ({ profileId }) => {
  await startupEnsure.promise;
  const cover = { profile_id: profileId, file_path: coverPath(profileId), source: "auto", updated_at: "2026-11-15 10:00:01" };
  coverRows = [...coverRows.filter((row) => row.profile_id !== profileId), cover];
  return cover;
};
let updateGameProfile = null;
let generationCall = null;
const responses = {
  get_runtime_readiness: () => ({ runtime_state: "stopped", model_state: "not_loaded", api_health: "unknown", health_ok: false, status_detail: "Runtime stopped" }),
  get_active_ai_source: () => ({ source_kind: "local", model_id: activeModel.model_id, display_name: activeModel.display_name }),
  get_active_k4_generation: () => activeGeneration,
  list_game_profiles: () => {
    if (firstLibraryList) {
      const pending = firstLibraryList;
      firstLibraryList = null;
      return pending.promise;
    }
    return libraryProfiles;
  },
  get_game_profile_patch_marker_status: ({ profileId }) => ({ profile_id: profileId, marker_path: "marker.json", state: "missing", blockers: [], marker: null }),
  get_k4_static_pipeline_status: () => k4Status(),
  list_translation_jobs: ({ profileId } = {}) => (profileId === "gp_a" ? [jobA] : []),
  get_translation_job_progress: ({ jobId }) => ({ job_id: jobId, total_unit_count: 40, completed_unit_count: 5, accepted_unit_count: 5, failed_unit_count: 0, review_unit_count: 0 }),
  get_k4_static_patch_artifact_status: ({ jobId }) => ({ job: { ...jobA, job_id: jobId }, artifact_ready: false, artifact_root: "C:\\Kotone\\artifacts\\job_a1", manifest_path: "C:\\Kotone\\artifacts\\job_a1\\manifest.json", manifest: null, blockers: [{ code: "artifact_manifest_missing", reason: "No manifest." }] }),
  list_character_metadata: () => [],
  refresh_character_metadata_from_profile: () => [],
  get_app_settings: () => ({ close_to_tray: true, keep_awake_during_translation: true, developer_mode: false, ui_language: "th", theme: "system" }),
  list_configured_cloud_providers: () => [],
  list_game_covers: () => coverRows,
  ensure_game_cover: (payload) => ensureCover(payload),
  update_game_profile: (payload) => updateGameProfile(payload),
  generate_k4_static_patch_artifact: () => { generationCall = deferred(); return generationCall.promise; },
  control_k4_static_generation: () => ({ job_id: "job_a1", action: "pause", was_active: true, status: "stop_requested", message: "Pause requested." }),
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
Object.defineProperty(globalThis, "navigator", { value: { clipboard: { writeText: async () => {} } }, configurable: true });
globalThis.alert = () => {};
globalThis.confirm = () => true;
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

const { t } = await import(pathToFileURL(path.join(root, "src", "i18n.js")).href);
await import(pathToFileURL(path.join(root, "src", "control-center.js")).href);

// Startup: the Library is the start page and its first load is still running when the
// reattach check finds Game Alpha translating; the reattach waits for that same load.
const startup = Promise.all((window.handlers.get("DOMContentLoaded") || []).map((fn) => fn()));
await settle();
check("Startup opens the Library first", calls("list_game_profiles").length === 1 && calls("get_active_k4_generation").length >= 1, `${calls("list_game_profiles").length} list calls`);
startupLibraryList.resolve([gameA, gameB]);
await startup;
await settle();
check("Reattach waits for the running library load", calls("list_game_profiles").length === 1, `${calls("list_game_profiles").length} list calls`);
check("Reattach opens the running game's page", activePage() === "page-game" && el("#game-title").textContent === "Game Alpha", `${activePage()} / ${el("#game-title").textContent}`);
// D4: the "saved game could not be loaded" message is a Library notice now.
check("No false 'could not be loaded' message", el("#game-library-error").getAttribute("data-i18n") !== "library.runningGameMissing" && !el("#k4-run-step").textContent.includes("could not be loaded"), el("#game-library-error").textContent);
check("Reattached run offers Pause", el("#btn-k4-primary").textContent === t("gameCard.action.pause") && !el("#btn-k4-primary").disabled, `${el("#btn-k4-primary").textContent} disabled=${el("#btn-k4-primary").disabled}`);
const headerCover = el("#game-cover");
check("Game page shows the placeholder while its cover is filled in", headerCover.children[0]?.classList.contains("cc-game-cover-initial") && headerCover.children[0].textContent === "G", headerCover.children[0]?.className);
startupEnsure.resolve();
await settle();
check("The filled-in cover reaches the open Game page", headerCover.children[0]?.classList.contains("cc-game-cover-image") && headerCover.children[0].src === coverUrl("gp_a"), headerCover.children[0]?.src);

// Library cards come from list_game_profiles; Game Alpha translates, so Game Beta waits.
await openLibrary();
const list = el("#game-library-list");
check("Library renders one card per saved game", list.children.length === 2 && list.children.map((card) => card.dataset.profileId).join(",") === "gp_a,gp_b", list.children.map((card) => card.dataset.profileId).join(","));
check("Card names come from the profiles", inCard(gameA, "cc-game-card-name")?.textContent === "Game Alpha" && inCard(gameB, "cc-game-card-name")?.textContent === "Game Beta");
check("Card engine badge", inCard(gameB, "cc-badge")?.textContent === "Ren'Py", inCard(gameB, "cc-badge")?.textContent);
const primaryA = cardElement(gameA, "primary");
const primaryB = cardElement(gameB, "primary");
const reasonB = inCard(gameB, "cc-game-card-reason");
check("Running game card says translating with its percent", inCard(gameA, "cc-chip")?.textContent === t("gameCard.state.translating", { percent: 12 }), inCard(gameA, "cc-chip")?.textContent);
check("Running game card offers Pause", primaryA.textContent === t("gameCard.action.pause") && !primaryA.disabled, `${primaryA.textContent} disabled=${primaryA.disabled}`);
check("Running game shows its progress line", !inCard(gameA, "cc-game-progress").classList.contains("hidden") && inCard(gameA, "cc-game-progress").getAttribute("aria-valuenow") === "12");
check("Other game's Start is disabled while one translates", primaryB.textContent === t("gameCard.action.start") && primaryB.disabled, `${primaryB.textContent} disabled=${primaryB.disabled}`);
check("Disabled Start says why, in plain words", !reasonB.classList.contains("hidden") && reasonB.textContent === t("gameCard.reason.oneAtATime", { name: "Game Alpha" }) && primaryB.getAttribute("aria-describedby") === reasonB.id, reasonB.textContent);
const bubble = el("#library-companion").children[1];
check("Kotone talks about the running translation", bubble?.textContent === t("kotone.libraryTranslating", { name: "Game Alpha", percent: 12 }), bubble?.textContent);

// Covers: a stored none_found keeps the placeholder and is not scanned again; a game without a
// stored row is filled in once and shown through the asset URL.
check("ensure_game_cover only for the game without a stored cover", calls("ensure_game_cover").map((c) => c.payload.profileId).join(",") === "gp_a", calls("ensure_game_cover").map((c) => c.payload.profileId).join(","));
const coverA = inCard(gameA, "cc-game-cover");
const coverB = inCard(gameB, "cc-game-cover");
check("none_found shows the placeholder initial", coverB.children[0]?.classList.contains("cc-game-cover-initial") && coverB.children[0].textContent === "G" && coverB.children[0].getAttribute("aria-hidden") === "true", coverB.children[0]?.className);
check("A copied cover shows through convertFileSrc", coverA.children[0]?.classList.contains("cc-game-cover-image") && coverA.children[0].src === coverUrl("gp_a") && coverA.children[0].alt === "", coverA.children[0]?.src);

// A pause from the card opens the game and pauses that run.
await click(primaryA);
check("Pause from the card opens the game and pauses it", activePage() === "page-game" && calls("control_k4_static_generation").at(-1)?.payload.jobId === "job_a1", JSON.stringify(calls("control_k4_static_generation").at(-1)?.payload));

// The game folder cannot be read: the placeholder stays and the scan is not retried in a loop.
activeGeneration = null;
coverRows = [];
ensureCover = () => { throw new Error("The game folder could not be read [COVER_GAME_FOLDER_UNREADABLE]"); };
const ensureBefore = calls("ensure_game_cover").length;
await openLibrary();
// A return to the Library reads only the open game again; covers are read by a full load, which
// the Library's Refresh button runs.
await click(el("#btn-refresh-game-library"));
const ensureDuringLoad = calls("ensure_game_cover").slice(ensureBefore).map((c) => c.payload.profileId);
check("An unreadable folder is asked once per game in one load", ensureDuringLoad.join(",") === "gp_a,gp_b", ensureDuringLoad.join(","));
check("An unreadable folder shows the placeholder", inCard(gameB, "cc-game-cover").children[0]?.classList.contains("cc-game-cover-initial"), inCard(gameB, "cc-game-cover").children[0]?.className);

// With nothing running, Game Beta can start; Start on its card opens the game and starts it.
check("Start enabled once nothing translates", !primaryB.disabled && reasonB.classList.contains("hidden"), `disabled=${primaryB.disabled}`);
check("Paused game card offers Resume with its percent", inCard(gameA, "cc-chip")?.textContent === t("gameCard.state.paused", { percent: 12 }) && primaryA.textContent === t("gameCard.action.resume"), `${inCard(gameA, "cc-chip")?.textContent} / ${primaryA.textContent}`);
const pipelineCallsBefore = calls("get_k4_static_pipeline_status").length;
await click(primaryB);
check("Start from the card opens that game", activePage() === "page-game" && el("#game-title").textContent === "Game Beta" && calls("get_k4_static_pipeline_status").length > pipelineCallsBefore, `${activePage()} / ${el("#game-title").textContent}`);
check("Start from the card starts that game", calls("generate_k4_static_patch_artifact").at(-1)?.payload.profileId === "gp_b", JSON.stringify(calls("generate_k4_static_patch_artifact").at(-1)?.payload));
check("The Game page lists that game's jobs", calls("list_translation_jobs").some((c) => c.payload.profileId === "gp_b"));
generationCall.reject("Translation stopped before any line was translated [K4_GENERATION_STOPPED]");
await settle();

// Opening a card loads that game through the shared path.
await openLibrary();
await click(cardElement(gameA, "open"));
check("Opening a card loads that game", activePage() === "page-game" && el("#game-title").textContent === "Game Alpha" && el("#game-install-path").textContent === "C:\\Games\\Game Alpha", `${activePage()} / ${el("#game-title").textContent}`);

// Rename from the card menu sends the revision and the current language and notes back.
await openLibrary();
await click(cardElement(gameB, "rename"));
check("Rename from the card opens the game in rename mode", el("#game-title").textContent === "Game Beta" && !el("#game-rename-form").classList.contains("hidden") && el("#game-rename-input").value === "Game Beta");
const submitRename = async () => { for (const fn of el("#game-rename-form").listeners.get("submit") || []) fn({ preventDefault() {} }); await settle(); };
el("#game-rename-input").value = "   ";
await submitRename();
check("A blank name is refused before the backend", calls("update_game_profile").length === 0 && el("#game-rename-error").textContent === t("game.renameEmpty"), el("#game-rename-error").textContent);

updateGameProfile = () => { throw new Error("Game profile changed before this operation completed [PROFILE_STALE]"); };
libraryProfiles = [gameA, { ...gameB, revision: 7 }];
el("#game-rename-input").value = "  Beta Remastered  ";
const listsBeforeStale = calls("list_game_profiles").length;
await submitRename();
check("A stale rename reloads the game and says so", calls("list_game_profiles").length > listsBeforeStale && el("#game-rename-error").textContent === t("game.renameStale") && !el("#game-rename-form").classList.contains("hidden"), el("#game-rename-error").textContent);

updateGameProfile = ({ request }) => {
  gameB = { ...gameB, display_name: request.displayName, revision: request.expectedRevision + 1 };
  libraryProfiles = [gameA, gameB];
  return { profile: gameB, settings: {}, match_result: null };
};
await submitRename();
const renameCall = calls("update_game_profile").at(-1)?.payload.request;
check("Rename sends update_game_profile with the reloaded revision", JSON.stringify(renameCall) === JSON.stringify({
  profileId: "gp_b",
  expectedRevision: 7,
  displayName: "Beta Remastered",
  sourceLanguageOverride: "ja",
  userNotes: "Route A first",
}), JSON.stringify(renameCall));
check("The new name shows on the Game page and closes the form", el("#game-title").textContent === "Beta Remastered" && el("#game-rename-form").classList.contains("hidden"), el("#game-title").textContent);
await openLibrary();
check("The new name shows on the card", inCard(gameB, "cc-game-card-name")?.textContent === "Beta Remastered", inCard(gameB, "cc-game-card-name")?.textContent);

// A game that is translating cannot be removed; the Library says why and nothing is deleted.
activeGeneration = { profile_id: "gp_a", job_id: "job_a1", game_name: "Game Alpha", completed: 20, total: 40, status: "running" };
await openLibrary();
await click(cardElement(gameA, "remove"));
check("Remove is refused while that game translates", !el("#kotone-dialogue").open && !calls("delete_game_profile").length && el("#game-library-error").textContent === t("gameCard.reason.removeWhileTranslating"), el("#game-library-error").textContent);

// An empty library shows the empty state with Kotone's empty pose, never cards.
activeGeneration = null;
libraryProfiles = [];
await openLibrary();
const companionImage = el("#library-companion").children[0]?.children[0];
check("Empty library shows the empty state", !el("#library-empty").classList.contains("hidden") && list.children.length === 0, `${el("#library-empty").className} / ${list.children.length}`);
check("Empty library shows Kotone's empty pose and invitation", companionImage?.src === "assets/ui/kotone-empty-no-game.webp" && el("#library-companion").children[1]?.textContent === t("kotone.libraryEmpty"), companionImage?.src);
check("Empty library count", el("#game-library-status").textContent === t("library.statusCount", { count: 0 }), el("#game-library-status").textContent);

const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection|TypeError/.test(line));
check("No reference errors or unhandled rejections", referenceErrors.length === 0, referenceErrors.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
