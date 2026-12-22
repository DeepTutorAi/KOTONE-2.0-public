// Drives src/control-center.js as a real ES module with a stubbed DOM and Tauri bridge to check
// the frontend fix-up behaviour: Pause during the local AI start, the K4 gate refresh after
// setup, unreadable cloud keys, and the correction form reset on a game switch.
// Usage: node fe-fixup-scenarios.mjs <repoRoot>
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
    this.html = "";
    this.value = "";
    this.checked = false;
    this.disabled = false;
    this.title = "";
    created.push(this);
  }
  get textContent() { return this.text; }
  set textContent(value) { this.text = String(value ?? ""); this.html = this.text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;"); }
  get innerHTML() { return this.html; }
  set innerHTML(value) { this.html = String(value ?? ""); this.text = ""; this.actionButtons = null; }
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
  querySelectorAll(sel) {
    if (sel !== "button[data-action]") return [];
    if (!this.actionButtons) {
      this.actionButtons = [...String(this.innerHTML).matchAll(/data-action="([a-z]+)"/g)].map((m) => {
        const button = new FakeElement("button");
        button.dataset.action = m[1];
        return button;
      });
    }
    return this.actionButtons;
  }
  closest() { return null; }
  contains() { return false; }
  focus() {}
  blur() {}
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

const profile = (id, name) => ({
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
  last_seen_at: "2026-11-15T00:00:00Z",
  revision: 1,
  warnings: [],
});
const gameA = profile("gp_a", "Game Alpha");
const gameB = profile("gp_b", "Game Beta");

const activeModel = {
  model_id: "gemma-4-E4B-it-Q4_K_M",
  display_name: "Gemma 4 E4B",
  provider_id: "local-llama-cpp",
  provider_kind: "local_llama_cpp",
  source: "default",
  fallback_reason: null,
};
let installedState = "not_installed";
// Empty until the Finish Patch scenario, which needs the backend's patch operations.
let k4Operations = [];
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
      active_model: activeModel,
      provider_id: "local-llama-cpp",
      provider_kind: "local_llama_cpp",
      installed_state: installedState,
      active_state: "active",
      loaded_state: "not_loaded",
      running_state: "not_running",
      health_state: "unknown",
      provider_state: "provider_not_ready",
      status_detail: "Runtime is not running.",
      diagnostics: {
        installation_state: installedState,
        active_model_verified_for_provider: true,
        owned_server_running: false,
        owned_server_identity_present: false,
        owned_server_model_matches_active: false,
        health_probe_attempted: false,
      },
    },
    generation_admission: {
      decision: "denied_runtime_not_loaded",
      admitted: false,
      active_model: activeModel,
      provider_id: "local-llama-cpp",
      provider_kind: "local_llama_cpp",
      loaded_state: "not_loaded",
      running_state: "not_running",
      health_state: "unknown",
      provider_state: "provider_not_ready",
      generation_in_flight: false,
      status_detail: "No local runtime is loaded.",
    },
    supported_target_languages: ["th"],
    context_window_tokens: 8192,
    min_recommended_context_for_vn: 4096,
    limitations: [],
    reasons: [],
  },
  stages: [],
  operations: k4Operations,
  blockers: [],
});

const tauriListeners = new Map();
const invokeCalls = [];
let generationCall = null;
let controlResult = null;
let correctionCall = null;
const responses = {
  resolve_asset_path: () => null,
  get_runtime_readiness: () => ({ runtime_state: "stopped", model_state: "not_loaded", api_health: "unknown", health_ok: false, status_detail: "Runtime stopped" }),
  get_active_ai_source: () => ({ source_kind: "local", model_id: activeModel.model_id, display_name: activeModel.display_name }),
  get_active_k4_generation: () => null,
  list_game_profiles: () => [gameA, gameB],
  get_game_profile_patch_marker_status: ({ profileId }) => ({ profile_id: profileId, marker_path: "marker.json", state: "missing", blockers: [], marker: null }),
  get_k4_static_pipeline_status: () => k4Status(),
  list_translation_jobs: () => [],
  list_character_metadata: () => [],
  refresh_character_metadata_from_profile: () => [],
  get_app_settings: () => ({ close_to_tray: true, keep_awake_during_translation: true, developer_mode: true, ui_language: "th", theme: "system" }),
  list_configured_cloud_providers: () => { throw new Error("Could not read the saved key from Windows Credential Manager"); },
  generate_k4_static_patch_artifact: () => { generationCall = deferred(); return generationCall.promise; },
  control_k4_static_generation: () => controlResult,
  save_manual_correction: () => { correctionCall = deferred(); return correctionCall.promise; },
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
      convertFileSrc: (p) => p,
    },
    window: { getCurrentWindow: () => ({}) },
    event: { listen: async (name, fn) => { tauriListeners.set(name, fn); return () => {}; } },
    app: { getVersion: async () => "0.1.5" },
  },
  addEventListener(type, fn) { if (!this.handlers.has(type)) this.handlers.set(type, []); this.handlers.get(type).push(fn); },
  handlers: new Map(),
};
globalThis.localStorage = { m: new Map(), getItem(k) { return this.m.has(k) ? this.m.get(k) : null; }, setItem(k, v) { this.m.set(k, String(v)); } };
let clipboardText = "";
Object.defineProperty(globalThis, "navigator", { value: { clipboard: { writeText: async (text) => { clipboardText = text; } } }, configurable: true });
globalThis.alert = () => {};
globalThis.confirm = () => true;
globalThis.requestAnimationFrame = (cb) => cb();
const intervals = [];
globalThis.setInterval = (fn) => { intervals.push(fn); return intervals.length; };
globalThis.clearInterval = () => {};
const quiet = (...a) => { errors.push(a.map(String).join(" ")); };
console.error = quiet;
console.warn = () => {};
console.log = () => {};
console.info = () => {};
process.on("unhandledRejection", (e) => { errors.push(`unhandledRejection: ${e?.stack || e}`); });

const settle = async () => { for (let i = 0; i < 30; i += 1) await new Promise((r) => setImmediate(r)); };
const click = async (element) => { for (const fn of element.listeners.get("click") || []) fn(); await settle(); };
const emitProgress = async (payload) => { tauriListeners.get("k4-generation-progress")({ payload }); await settle(); };
// D2: a Library card is built from elements; its name area is the button that opens the game.
const cardButton = (game, action) => [...created].reverse()
  .find((item) => item.dataset.action === action && item.dataset.profileId === game.profile_id);
const loadGame = async (game) => {
  const open = cardButton(game, "open");
  if (!open) throw new Error(`No Open button for ${game.display_name}`);
  await click(open);
};

const { t } = await import(pathToFileURL(path.join(root, "src", "i18n.js")).href);
await import(pathToFileURL(path.join(root, "src", "control-center.js")).href);
for (const fn of window.handlers.get("DOMContentLoaded") || []) await fn();
await settle();

// C12: an unreadable credential store never shows "Not Configured".
const badges = ["openai", "gemini", "deepseek", "qwen", "claude"].map((kind) => el(`[data-cloud-status="${kind}"]`));
// D5: the badge text goes through the UI text layer (Thai by default).
check("C12 badges say the key could not be read", badges.every((b) => b.textContent === t("developer.cloud.keyUnreadable") && b.dataset.state === "error"), badges.map((b) => b.textContent).join("|"));
check("C12 save hidden and remove disabled", ["openai", "claude"].every((kind) => el(`[data-cloud-save-provider="${kind}"]`).classList.contains("hidden") && el(`[data-cloud-remove-provider="${kind}"]`).disabled));
check("C12 banner shown", el("#cloud-provider-error").textContent.includes("Windows Credential Manager"), el("#cloud-provider-error").textContent);

// Library -> load Game Alpha while the model is not installed.
await click(navButtons.find((b) => b.dataset.page === "library"));
await loadGame(gameA);
const primary = el("#btn-k4-primary");
// D4: the main action follows the game's status, which offers the AI setup instead of a Start the
// backend would refuse. D3: that setup continues in the add-game wizard (Continue setup).
check("AI setup offered instead of Start while model not installed", primary.dataset.action === "continue_setup" && primary.textContent === t("gameCard.action.continueSetup") && el("#k4-run-state").textContent === t("gameCard.state.setupAi"), `${primary.dataset.action}: ${primary.textContent} / ${el("#k4-run-state").textContent}`);

// Finding 2: setup finishing refreshes the gate, so Start becomes available without a reload.
installedState = "installed";
const gateCallsBefore = invokeCalls.filter((c) => c.cmd === "get_k4_static_pipeline_status").length;
tauriListeners.get("runtime-setup-finished")({ payload: null });
await settle();
const gateCallsAfter = invokeCalls.filter((c) => c.cmd === "get_k4_static_pipeline_status").length;
check("Setup finished re-reads the K4 gate", gateCallsAfter > gateCallsBefore, `${gateCallsBefore} -> ${gateCallsAfter}`);
check("Start enabled after install", !primary.disabled && primary.textContent === t("gameCard.action.start"), `${primary.textContent} disabled=${primary.disabled}`);

// Finding 1: during the local AI start Pause is disabled with a plain hint and no job is invented.
await click(primary);
check("Build invoked", generationCall !== null);
await emitProgress({ profile_id: "gp_a", job_id: "", status: "running", checkpoint: "runtime_starting", last_error: "Starting the local AI...", requested_unit_count: 0, completed_unit_count: 0 });
check("Start notice shown as step", el("#k4-run-step").textContent === t("progress.phase.preparingAi"), el("#k4-run-step").textContent);
check("Pause disabled during start", primary.textContent === t("gameCard.action.pause") && primary.disabled, `${primary.textContent} disabled=${primary.disabled}`);
check("Pause hint during start", !el("#k4-primary-reason").classList.contains("hidden") && el("#k4-primary-reason").textContent === t("progress.reason.pauseNotReady") && primary.getAttribute("aria-describedby") === "k4-primary-reason", el("#k4-primary-reason").textContent);
// Pause is the one control that stops a run (the backend pauses for every stop request), so no
// separate Stop button can act before the job is known either.
check("No separate Stop control beside the disabled Pause", !fs.readFileSync(path.join(root, "src", "control-center.html"), "utf8").includes('id="btn-k4-cancel"'));
const controlCallsBefore = invokeCalls.filter((c) => c.cmd === "control_k4_static_generation").length;

// A registered run reports its job: Pause becomes available for exactly that job.
await emitProgress({ profile_id: "gp_a", job_id: "job_a1", status: "running", checkpoint: "translation_started", requested_unit_count: 40, completed_unit_count: 0 });
check("Pause enabled once job reported", primary.textContent === t("gameCard.action.pause") && !primary.disabled, `${primary.textContent} disabled=${primary.disabled}`);

// Pause reaching no registered run while this window's start request is pending keeps the run shown.
controlResult = { job_id: "job_a1", action: "pause", was_active: false, status: "not_running", message: "No active K4 generation was found for this job; saved checkpoints remain available." };
await click(primary);
const controlCall = invokeCalls.filter((c) => c.cmd === "control_k4_static_generation").at(-1);
check("Pause sent with the reported job", controlCall?.payload.jobId === "job_a1" && invokeCalls.filter((c) => c.cmd === "control_k4_static_generation").length === controlCallsBefore + 1, JSON.stringify(controlCall?.payload));
check("Panel stays Running after was_active=false while pending", el("#k4-run-state").textContent === t("gameCard.state.translating", { percent: 0 }), el("#k4-run-state").textContent);
check("Finishing text shown", el("#k4-run-step").textContent === t("progress.phase.finishing"), el("#k4-run-step").textContent);

// The start request fails: no placeholder job id remains anywhere.
generationCall.reject("The selected local AI model is not installed. Open Setup to install it. [K4_MODEL_RUNTIME_NOT_READY]");
await settle();
check("Plain not-ready error, no code", el("#status-last-error").textContent === t("error.aiCouldNotStart", { reason: "The selected local AI model is not installed. Open Setup to install it." }), el("#status-last-error").textContent);

// New game start failure before any job: label stays Start Translation.
await loadGame(gameB);
await click(primary);
await emitProgress({ profile_id: "gp_b", job_id: "", status: "running", checkpoint: "runtime_starting", last_error: "Starting the local AI..." });
generationCall.reject("Runtime files are missing. [K4_MODEL_RUNTIME_NOT_READY]");
await settle();
// The start error shows beside the main button, which still offers Start, not Resume, for a job
// that was never made.
check("New game shows its start error and offers Start, not Resume, after failed start", !el("#status-last-error").classList.contains("hidden") && primary.dataset.action === "start" && primary.textContent === t("gameCard.action.start"), primary.textContent);
check("Progress poll timer registered", intervals.length > 0, intervals.length);
const pollsBefore = invokeCalls.length;
for (const tick of intervals) tick();
await settle();
const newPolls = invokeCalls.slice(pollsBefore).filter((c) => c.cmd === "get_translation_job_progress").map((c) => c.payload.jobId);
check("Poll asks for no job on a game whose start failed", newPolls.length === 0, newPolls.join(","));
await click(el("#btn-copy-diag"));
check("Diagnostics report no job after failed start", /^K4 Job: None$/m.test(clipboardText), clipboardText.split(/\r?\n/).find((line) => line.startsWith("K4 Job")));

// A start notice that is not this window's own request changes nothing.
const stepBefore = el("#k4-run-step").textContent;
const headlineBefore = el("#k4-run-state").textContent;
await emitProgress({ profile_id: "gp_b", job_id: "", status: "running", checkpoint: "runtime_starting", last_error: "Starting the local AI..." });
check("Foreign start notice ignored", el("#k4-run-step").textContent === stepBefore && el("#k4-run-state").textContent === headlineBefore && el("#k4-run-state").textContent !== t("gameCard.state.starting"), `${el("#k4-run-state").textContent}: ${el("#k4-run-step").textContent}`);

// Finding 4: correction typed and saved on B does not follow to A.
el("#correction-source").value = "Hello";
el("#correction-target").value = "สวัสดี";
await click(el("#btn-save-correction"));
check("Correction request sent for B", invokeCalls.filter((c) => c.cmd === "save_manual_correction").at(-1)?.payload.request.profileId === "gp_b");
await loadGame(gameA);
check("Correction fields cleared on switch", el("#correction-source").value === "" && el("#correction-target").value === "");
correctionCall.resolve({ stored: true, updated_units: 3, rejected: [{ unit_id: "u1", reason: "Game codes in the line were changed." }] });
await settle();
check("B's late result not shown on A", el("#correction-result").textContent === "" && el("#correction-error").textContent === "", `${el("#correction-result").textContent}|${el("#correction-error").textContent}`);
check("Save button usable again on A", !el("#btn-save-correction").disabled);

// C3 reattach: a run that kept going in the background gives Pause its registered job.
responses.get_active_k4_generation = () => ({ profile_id: "gp_b", job_id: "job_b9", game_name: "Game Beta", completed: 5, total: 40, status: "running" });
await loadGame(gameB);
check("Reattached run shows Pause enabled", primary.textContent === t("gameCard.action.pause") && !primary.disabled, `${primary.textContent} disabled=${primary.disabled}`);
controlResult = { job_id: "job_b9", action: "pause", was_active: true, status: "stop_requested", message: "K4 generation stop requested; current checkpoint will be kept for resume." };
await click(primary);
check("Reattached Pause targets the registered job", invokeCalls.filter((c) => c.cmd === "control_k4_static_generation").at(-1)?.payload.jobId === "job_b9");

// Confirmations use Kotone's dialogue box (D1): the scenario answers it by clicking a choice,
// the way a user would, instead of stubbing window.confirm.
const dialogue = el("#kotone-dialogue");
const dialogueChoice = (id) => el("#kotone-dialogue-choices").children.find((button) => button.dataset.choice === id);
const waitForDialogue = async () => {
  for (let i = 0; i < 20 && !dialogue.open; i += 1) await settle();
  return dialogue.open;
};
const answerDialogue = async (id) => {
  const button = dialogueChoice(id);
  if (!dialogue.open || !button) throw new Error(`No open dialogue with the choice "${id}"`);
  await click(button);
};

// D4: Install translation is one press with one question; declining it runs nothing. The separate
// steps stay in developer mode (on in this scenario), where Apply still asks after the dry-run.
const jobA = { job_id: "job_a7", profile_id: "gp_a", job_state: "ready_for_translation", patch_build_state: "artifact_ready" };
const patchOperations = [];
k4Operations = ["build", "dry_run", "apply", "verify", "remove"].map((operation) => ({
  operation,
  label: operation === "dry_run" ? "Dry-run" : operation[0].toUpperCase() + operation.slice(1),
  backend_status: "backend_tested_guarded",
  available_for_real_game: true,
  ui_action: "guarded_command",
  blocker_code: "none",
  command_name: operation === "build" ? "generate_k4_static_patch_artifact" : "run_static_patch_operation",
  command_available: true,
  requires_confirmation: operation === "apply" || operation === "remove",
  disabled_reason: null,
}));
responses.get_active_k4_generation = () => null;
responses.list_translation_jobs = ({ profileId } = {}) => (profileId === "gp_a" ? [jobA] : []);
responses.get_translation_job_progress = ({ jobId }) => ({ job_id: jobId, total_unit_count: 40, completed_unit_count: 40, accepted_unit_count: 40, failed_unit_count: 0, review_unit_count: 0 });
responses.get_k4_static_patch_artifact_status = ({ jobId }) => ({ job: { ...jobA, job_id: jobId }, artifact_ready: true, artifact_root: "C:\\Kotone\\artifacts\\job_a7", manifest_path: "C:\\Kotone\\artifacts\\job_a7\\manifest.json", manifest: { artifact_id: "art_a7" }, blockers: [] });
responses.run_static_patch_operation = ({ operation }) => {
  patchOperations.push(operation);
  return { job: jobA, operation, status: operation === "dry_run" ? "ready" : operation === "apply" ? "applied" : "verified", blockers: [], planned_paths: [], hashes_checked: [], manifest: null, game_marker: null };
};
responses.run_k4_translation_install = () => { throw new Error("stub: the install must not run in this scenario"); };
const installCalls = () => invokeCalls.filter((c) => c.cmd === "run_k4_translation_install");
await loadGame(gameA);
check("Install offered for a staged translation", primary.textContent === t("gameCard.action.install") && !primary.disabled, `${primary.textContent} disabled=${primary.disabled}`);
await click(primary);
check("Install asks in the dialogue box", await waitForDialogue() && el("#kotone-dialogue-message").textContent === t("kotone.confirmInstall", { name: "Game Alpha" }) && dialogueChoice("confirm") && dialogueChoice("cancel"), el("#kotone-dialogue-message").textContent);
await answerDialogue("cancel");
check("Declined Install runs no patch step", !dialogue.open && patchOperations.length === 0 && installCalls().length === 0, patchOperations.join(","));
await click(el("#btn-k4-dry-run"));
await click(el("#btn-k4-apply"));
check("Apply step asks in the dialogue box after the dry-run", await waitForDialogue() && el("#kotone-dialogue-message").textContent === t("kotone.confirmApplyPatch") && patchOperations.join(",") === "dry_run", `${el("#kotone-dialogue-message").textContent} :: ${patchOperations.join(",")}`);
await answerDialogue("cancel");
check("Declined Apply runs no apply step and Install is still offered", patchOperations.join(",") === "dry_run" && installCalls().length === 0 && primary.textContent === t("gameCard.action.install"), `${primary.textContent} :: ${patchOperations.join(",")}`);

// Remove from the library asks first; Cancel keeps the game, Remove deletes it and says so.
responses.delete_game_profile = () => ({ deleted: true });
await click(navButtons.find((b) => b.dataset.page === "library"));
await click(cardButton(gameB, "remove"));
check("Remove asks in the dialogue box", await waitForDialogue() && el("#kotone-dialogue-message").textContent === t("kotone.confirmRemoveGame", { name: "Game Beta" }), el("#kotone-dialogue-message").textContent);
await answerDialogue("cancel");
check("Cancelled Remove keeps the game", !invokeCalls.some((c) => c.cmd === "delete_game_profile"));
await click(cardButton(gameB, "remove"));
await waitForDialogue();
await answerDialogue("remove");
const deleteCall = invokeCalls.filter((c) => c.cmd === "delete_game_profile").at(-1);
const lastToast = el("#toast-region").children.at(-1);
check("Confirmed Remove deletes that game", deleteCall?.payload.request.profileId === "gp_b", JSON.stringify(deleteCall?.payload));
check("Removal result shown as a toast", lastToast?.children[0]?.textContent === t("toast.gameRemoved", { name: "Game Beta" }), lastToast?.children[0]?.textContent);

const referenceErrors = errors.filter((line) => /ReferenceError|is not defined|is not a function|unhandledRejection/.test(line));
check("No reference errors or unhandled rejections", referenceErrors.length === 0, referenceErrors.join(" || "));
for (const item of checks) process.stdout.write(`${item.ok ? "PASS" : "FAIL"} ${item.name}${item.ok ? "" : ` :: ${item.detail}`}\n`);
const failed = checks.filter((item) => !item.ok).length;
process.stdout.write(`${checks.length - failed}/${checks.length} passed\n`);
process.exit(failed ? 1 : 0);
