// Checks the add-game wizard's decisions: the step a saved game continues at for every game
// status, what a game check means, the step indicator, the local AI step, the main button and
// Kotone's line of the translate and install steps, and the saved-game match payload.
import assert from "node:assert/strict";
import { SUPPORTED_UI_LANGUAGES, setUiLanguage, t, translationKeys } from "./i18n.js";
import {
  AI_FAILED,
  AI_MISSING,
  AI_READY,
  AI_UNKNOWN,
  GAME_CARD_ACTION_LABEL_KEYS,
  GAME_CARD_STATES,
  gameCardState,
  GENERATION_FAILED,
  GENERATION_KNOWN,
  GENERATION_UNCHECKED,
} from "./control-center/game-card-state.js";
import {
  ADD_GAME_STEPS,
  gameCheckView,
  NO_MATCH,
  normalizeProfileMatch,
  RELINK_STEPS,
  WIZARD_NEXT,
  WIZARD_STEP,
  wizardAiView,
  wizardFinishShown,
  wizardRunCompanion,
  wizardRunPrimary,
  wizardStepForGame,
  wizardStepLabelKey,
  wizardStepRows,
  wizardTrayNoteKey,
} from "./control-center/wizard-steps.js";

const PROFILE_ID = "gp_alpha";
const keysUsed = new Set();
const useKeys = (...keys) => keys.filter(Boolean).forEach((key) => keysUsed.add(key));

// The step a saved game continues at, from the same inputs as its card.
const job = (jobState = "ready_for_translation") => ({ job_id: "job_1", profile_id: PROFILE_ID, job_state: jobState, patch_build_state: "not_started" });
const noRun = { status: GENERATION_KNOWN, generation: null };
const running = (profileId, total = 40) => ({
  status: GENERATION_KNOWN,
  generation: { profile_id: profileId, job_id: "job_1", game_name: "Alpha", completed: 10, total, status: "running" },
});
const setup = (review = null, analyzedAt = "2026-11-15 10:00:00") => ({ profile_id: PROFILE_ID, characters_analyzed_at: analyzedAt, character_review: review });
const noJobFacts = (total, verified, setupFacts = setup()) => ({ status: "loaded", job: null, setup: setupFacts, lastInstall: null, characters: { total, verified } });
const jobFacts = (done, total, { state = "ready_for_translation", blockers = [], lastInstall = null } = {}) => ({
  status: "loaded",
  job: job(state),
  setup: setup("reviewed"),
  lastInstall,
  progress: { job_id: "job_1", total, attempted: done, completed: done, accepted: done, failed: 0, review: 0 },
  artifact: { artifact_ready: done === total, blockers },
});
const markerMissing = { profile_id: PROFILE_ID, marker_path: "m.json", state: "missing", blockers: [], marker: null };
const markerInstalled = (jobId = "job_1") => ({
  profile_id: PROFILE_ID,
  marker_path: "m.json",
  state: "current",
  blockers: [],
  marker: { operation_status: "verified", target_language: "th", job_id: jobId },
});
const input = (overrides = {}) => ({
  profileId: PROFILE_ID,
  installationStatus: "available",
  generation: noRun,
  facts: noJobFacts(3, 0),
  marker: markerMissing,
  targetLanguage: "th",
  ai: AI_READY,
  activeInstall: null,
  ...overrides,
});
const failedInstall = { profile_id: PROFILE_ID, mode: "install", code: "APPLY_FAILED_INCOMPLETE", succeeded: false, game_folder: "mixed", failed_step: "apply", job_id: "job_1", detail: null };

// Every card state, with the step it gives (null: the Game page explains first).
const cases = [
  ["checking", input({ facts: undefined }), null],
  ["checking", input({ generation: { status: GENERATION_UNCHECKED, generation: null } }), null],
  ["unknown", input({ generation: { status: GENERATION_FAILED, generation: null } }), null],
  ["unknown", input({ facts: { status: "failed" } }), null],
  ["needs_characters", input(), WIZARD_STEP.CHARACTERS],
  ["needs_characters", input({ facts: noJobFacts(0, 0, setup(null, null)) }), WIZARD_STEP.CHARACTERS],
  ["setup_ai", input({ facts: noJobFacts(3, 0, setup("skipped")), ai: AI_MISSING }), WIZARD_STEP.AI],
  ["setup_ai", input({ facts: jobFacts(10, 40), ai: AI_MISSING }), WIZARD_STEP.AI],
  ["ready", input({ facts: noJobFacts(3, 0, setup("reviewed")) }), WIZARD_STEP.TRANSLATE],
  ["ready", input({ facts: noJobFacts(0, 0) }), WIZARD_STEP.TRANSLATE],
  ["ready", input({ facts: noJobFacts(3, 0, setup("skipped")), generation: running("gp_other") }), WIZARD_STEP.TRANSLATE],
  // The AI step is never marked done on a guess: an AI readiness not read yet, or whose read
  // failed, sends the game to its page first.
  ["checking", input({ facts: noJobFacts(3, 0, setup("reviewed")), ai: AI_UNKNOWN }), null],
  ["checking", input({ facts: jobFacts(10, 40), ai: AI_UNKNOWN }), null],
  ["unknown", input({ facts: noJobFacts(3, 0, setup("reviewed")), ai: AI_FAILED }), null],
  ["translating", input({ generation: running(PROFILE_ID) }), WIZARD_STEP.TRANSLATE],
  ["translating", input({ generation: running(PROFILE_ID, 0) }), WIZARD_STEP.TRANSLATE],
  ["paused", input({ facts: jobFacts(10, 40) }), WIZARD_STEP.TRANSLATE],
  ["translated", input({ facts: jobFacts(40, 40) }), WIZARD_STEP.INSTALL],
  ["installing", input({ facts: jobFacts(40, 40), activeInstall: { profile_id: PROFILE_ID, game_name: "Alpha", mode: "install", step: "apply" } }), WIZARD_STEP.INSTALL],
  ["installed", input({ facts: jobFacts(40, 40), marker: markerInstalled() }), WIZARD_STEP.INSTALL],
  ["update_available", input({ facts: jobFacts(40, 40), marker: markerInstalled("job_0") }), WIZARD_STEP.INSTALL],
  ["update_available", input({ facts: jobFacts(40, 40, { blockers: [{ code: "artifact_outdated" }] }), marker: markerInstalled() }), WIZARD_STEP.INSTALL],
  ["missing", input({ installationStatus: "missing" }), null],
  ["changed", input({ facts: jobFacts(10, 40, { state: "stale_source_changed" }) }), WIZARD_STEP.TRANSLATE],
  ["remove_first", input({ facts: noJobFacts(3, 0, setup("reviewed")), marker: markerInstalled("job_0") }), WIZARD_STEP.TRANSLATE],
  ["error", input({ facts: jobFacts(10, 40, { state: "blocked_needs_font_plan" }) }), null],
  ["error", input({ facts: jobFacts(40, 40, { lastInstall: failedInstall }) }), null],
];
const statesCovered = new Set();
for (const [state, gameInput, step] of cases) {
  assert.equal(gameCardState(gameInput).state, state, `the case is really ${state}`);
  assert.equal(wizardStepForGame(gameInput), step, `${state} continues at ${step}`);
  statesCovered.add(state);
}
assert.deepEqual([...statesCovered].sort(), [...GAME_CARD_STATES].sort(), "every card state has a case");
// The card's Continue setup is offered exactly for the steps the wizard continues before translating.
for (const [state, gameInput, step] of cases) {
  const action = gameCardState(gameInput).action;
  assert.equal(action === "continue_setup", step === WIZARD_STEP.CHARACTERS || step === WIZARD_STEP.AI, `${state} offers continue_setup only for characters or AI`);
}
useKeys(GAME_CARD_ACTION_LABEL_KEYS.continue_setup);

// The step indicator: done, current and upcoming, each with a status word.
assert.deepEqual(ADD_GAME_STEPS, [1, 2, 3, 4, 5, 6, 7]);
assert.deepEqual(RELINK_STEPS, [1, 2]);
const rows = wizardStepRows(WIZARD_STEP.LANGUAGE, ADD_GAME_STEPS);
assert.deepEqual(rows.map((row) => [row.step, row.position, row.status]), [
  [1, 1, "done"], [2, 2, "done"], [3, 3, "current"], [4, 4, "upcoming"], [5, 5, "upcoming"], [6, 6, "upcoming"], [7, 7, "upcoming"],
]);
assert.deepEqual(rows.map((row) => row.statusKey), [
  "wizard.stepStatus.done", "wizard.stepStatus.done", "wizard.stepStatus.current",
  "wizard.stepStatus.upcoming", "wizard.stepStatus.upcoming", "wizard.stepStatus.upcoming", "wizard.stepStatus.upcoming",
]);
assert.equal(rows.filter((row) => row.status === "current").length, 1, "one current step");
assert.deepEqual(wizardStepRows(WIZARD_STEP.CHECK, RELINK_STEPS).map((row) => row.status), ["done", "current"], "a relink shows its two steps");
assert.deepEqual(wizardStepRows(WIZARD_STEP.CHOOSE, ADD_GAME_STEPS).map((row) => row.status).slice(0, 2), ["current", "upcoming"]);
for (const step of ADD_GAME_STEPS) useKeys(wizardStepLabelKey(step));
rows.forEach((row) => useKeys(row.labelKey, row.statusKey));
assert.throws(() => wizardStepLabelKey(8), /Unknown wizard step/);
assert.throws(() => wizardStepLabelKey(0), /Unknown wizard step/);

// The game check: what it found, and whether the wizard continues.
const report = ({ engine = "rpg_maker", classification = "safe_offline", support = "ready", signals = [] } = {}) => ({
  analysis_id: "analysis-1",
  engine: { detected_engine: engine, confidence: "high", evidence: [] },
  safety: { classification, risk_signals: signals },
  translation_support: support,
});
const signal = (name, level) => ({ level, name, path: `bin/${name}.dll`, reason: "found" });
const verdict = (view) => [view.verdict, view.canContinue, view.messageKey, view.pose, view.kotoneKey];
const tone = (options) => gameCheckView(report(options)).tone;
assert.deepEqual(verdict(gameCheckView(report())), ["supported", true, "wizard.check.supported", "idle", "kotone.wizardCheckOk"]);
assert.deepEqual(verdict(gameCheckView(report({ classification: "likely_offline", signals: [signal("steam_api", "informational")] }))),
  ["supported", true, "wizard.check.supported", "idle", "kotone.wizardCheckOk"], "informational parts do not warn");
assert.deepEqual(gameCheckView(report({ signals: [signal("steam_api", "informational")] })).risks, [], "informational parts are not named");
const caution = gameCheckView(report({ classification: "unknown_mixed", signals: [signal("Launcher/service component", "warning"), signal("Launcher/service component", "warning"), signal("steam_api", "informational")] }));
assert.deepEqual(verdict(caution), ["caution", true, "wizard.check.caution", "idle", "kotone.wizardCheckCaution"]);
assert.deepEqual(caution.risks, [{ key: "wizard.check.risk.launcher", text: "Launcher/service component" }], "uncertain online parts are named once, in the UI language");
const unsafe = gameCheckView(report({ classification: "online_or_anti_cheat_risk", support: "unsafe_game", signals: [signal("EasyAntiCheat", "blocking"), signal("Online/server component", "warning")] }));
assert.deepEqual(verdict(unsafe), ["unsafe", false, "wizard.check.unsafe", "error", "kotone.wizardCheckStop"]);
assert.deepEqual(unsafe.risks, [{ key: null, text: "EasyAntiCheat" }, { key: "wizard.check.risk.online", text: "Online/server component" }], "product names stay as they are");
useKeys(...caution.risks.map((risk) => risk.key), ...unsafe.risks.map((risk) => risk.key));
// A game Start translation would refuse stops here, before the AI is downloaded, and says why.
const unityLauncher = gameCheckView(report({ engine: "unity_mono", classification: "unknown_mixed", support: "engine_not_supported", signals: [signal("Launcher/service component", "warning")] }));
assert.deepEqual([unityLauncher.verdict, unityLauncher.canContinue, unityLauncher.risks], ["unsupported", false, []], "a Unity game with a launcher is not translatable");
const needsFont = gameCheckView(report({ engine: "renpy", support: "needs_thai_font" }));
assert.deepEqual(verdict(needsFont), ["needs_font", false, "wizard.check.needsFont", "error", "kotone.wizardCheckStop"], "a Ren'Py game cannot show Thai yet");
const unreadable = gameCheckView(report({ support: "text_not_readable" }));
assert.deepEqual(verdict(unreadable), ["unreadable", false, "wizard.check.unreadable", "error", "kotone.wizardCheckStop"], "an RPG Maker game whose text is packed");
for (const engine of ["rpg_maker", "tyrano_script"]) {
  assert.equal(gameCheckView(report({ engine })).verdict, "supported", engine);
  assert.equal(gameCheckView(report({ engine, classification: "unknown_mixed" })).verdict, "caution", `${engine} with uncertain parts`);
}
assert.deepEqual(verdict(gameCheckView(report({ engine: "unknown", classification: "unknown_mixed", support: "engine_not_supported" }))),
  ["unknown_engine", false, "wizard.check.unknownEngine", "error", "kotone.wizardCheckStop"]);
const unreal = gameCheckView(report({ engine: "unreal", support: "engine_not_supported" }));
assert.deepEqual(verdict(unreal), ["unsupported", false, "wizard.check.unsupported", "error", "kotone.wizardCheckStop"]);
assert.equal(unreal.engine, "unreal");
assert.equal(gameCheckView(report({ support: "something_new" })).verdict, "unsupported", "an answer this window does not know never reads as translatable");
assert.deepEqual([tone(), tone({ classification: "unknown_mixed" }), tone({ support: "unsafe_game" }), tone({ support: "engine_not_supported" })], ["success", "warning", "danger", "danger"], "the explanation is coloured by its verdict");
assert.equal(gameCheckView({}).verdict, "unknown_engine", "a report without an engine never continues");
assert.equal(gameCheckView(null).canContinue, false);
for (const view of [gameCheckView(report()), caution, unsafe, needsFont, unreadable, unreal, gameCheckView({})]) useKeys(view.messageKey, view.kotoneKey);

// The local AI step.
const aiView = (options) => {
  const view = wizardAiView(options);
  useKeys(view.valueKey, view.kotoneKey, view.reasonKey);
  return [view.valueKey, view.pose, view.canContinue, view.setupButton, view.checkButton, view.reasonKey];
};
assert.deepEqual(aiView({ ai: AI_READY }), ["setup.ai.startsWhenNeeded", "idle", true, false, false, null]);
assert.deepEqual(aiView({ ai: AI_READY, running: true }), ["setup.ai.running", "idle", true, false, false, null]);
assert.deepEqual(aiView({ ai: AI_MISSING }), ["wizard.ai.missing", "idle", false, true, false, "wizard.ai.needsSetup"], "a missing model offers Set up AI and says why Next waits");
assert.deepEqual(aiView({ ai: AI_MISSING, setupOpened: true }), ["wizard.ai.waiting", "model-installing", false, true, true, "wizard.ai.needsSetup"], "while the model installs Check again stays offered, since the setup window may close without reporting");
assert.deepEqual(aiView({ ai: AI_UNKNOWN, checking: true }), ["setup.checking", "scanning", false, false, false, null]);
assert.deepEqual(aiView({ ai: AI_UNKNOWN }), ["wizard.ai.unknown", "error", false, false, true, "wizard.ai.needsCheck"], "a failed check offers Check again");
assert.deepEqual(aiView({ ai: AI_FAILED }), ["wizard.ai.unknown", "error", false, false, true, "wizard.ai.needsCheck"], "a failed gate read offers Check again");
assert.deepEqual(aiView({ ai: AI_READY, setupOpened: true }), ["setup.ai.startsWhenNeeded", "idle", true, false, false, null], "a finished setup continues");

// The main button of the translate and install steps.
const control = (action, disabled = false) => ({ action, disabled, reasonKey: null, reasonParams: {} });
const status = (state) => ({ state });
assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status("ready"), control("start")), "start");
assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status("paused"), control("resume")), "resume");
assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status("changed"), control("resume")), "resume", "an updated game goes on here");
assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status("remove_first"), control("uninstall")), "uninstall", "an earlier translation is removed before translating");
assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status("translating"), control("pause", true)), "pause", "Pause shows while it waits for the job");
for (const state of ["translated", "update_available", "installing", "installed"]) {
  assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status(state), control("install")), WIZARD_NEXT, `${state}: the translate step moves on`);
}
assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status("error"), control("fix")), null, "a problem leaves nothing to press");
assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status("setup_ai"), control("continue_setup")), null);
assert.equal(wizardRunPrimary(WIZARD_STEP.TRANSLATE, status("checking"), null), null);
assert.equal(wizardRunPrimary(WIZARD_STEP.INSTALL, status("translated"), control("install")), "install");
assert.equal(wizardRunPrimary(WIZARD_STEP.INSTALL, status("update_available"), control("update")), "update");
assert.equal(wizardRunPrimary(WIZARD_STEP.INSTALL, status("installed"), control("play")), "play");
assert.equal(wizardRunPrimary(WIZARD_STEP.INSTALL, status("installing"), control("open")), null, "an install that runs has nothing to press");
assert.equal(wizardRunPrimary(WIZARD_STEP.INSTALL, status("paused"), control("resume")), null, "the install step never starts a translation");
assert.equal(wizardRunPrimary(WIZARD_STEP.INSTALL, status("error"), control("fix")), "fix", "a failed install shows its recovery in the install step");
assert.throws(() => wizardRunPrimary(WIZARD_STEP.AI, status("ready"), control("start")), /shows no translation/);

// Done in the install step: once nothing is left to install now.
for (const state of ["installed", "error", "missing", "unknown"]) assert.equal(wizardFinishShown(WIZARD_STEP.INSTALL, status(state)), true, `${state} offers Done`);
for (const state of ["translated", "update_available", "installing"]) assert.equal(wizardFinishShown(WIZARD_STEP.INSTALL, status(state)), false, `${state} still has its install`);
assert.equal(wizardFinishShown(WIZARD_STEP.TRANSLATE, status("installed")), false, "only the install step offers Done");

// The note about closing the window.
const trayNote = (step, state, options) => wizardTrayNoteKey(step, status(state), { progressTrayNote: false, ...options });
assert.equal(trayNote(WIZARD_STEP.TRANSLATE, "ready"), "wizard.translate.trayOn");
assert.equal(trayNote(WIZARD_STEP.TRANSLATE, "translating"), "wizard.translate.trayOn");
assert.equal(trayNote(WIZARD_STEP.TRANSLATE, "paused"), "wizard.translate.trayOn");
assert.equal(trayNote(WIZARD_STEP.TRANSLATE, "translated"), null, "a finished translation has nothing left to keep running");
assert.equal(trayNote(WIZARD_STEP.INSTALL, "installing", { progressTrayNote: true }), "run.trayNote");
assert.equal(trayNote(WIZARD_STEP.INSTALL, "translated"), null);
useKeys("wizard.translate.trayOn", "run.trayNote");

// Kotone in the translate and install steps: the progress view's line wins, and she never asks
// for a button that cannot be pressed yet.
const noPose = { pose: null, kotoneKey: null };
const companion = (step, state, view = noPose, primary = null) => {
  const result = wizardRunCompanion(step, status(state), view, primary);
  useKeys(result.messageKey);
  return [result.pose, result.messageKey];
};
assert.deepEqual(companion(WIZARD_STEP.TRANSLATE, "translating", { pose: "translating", kotoneKey: "kotone.progressTranslating" }), ["translating", "kotone.progressTranslating"]);
assert.deepEqual(companion(WIZARD_STEP.INSTALL, "installed", { pose: "success", kotoneKey: "kotone.progressInstalled" }), ["success", "kotone.progressInstalled"]);
assert.deepEqual(companion(WIZARD_STEP.TRANSLATE, "ready", noPose, control("start")), ["idle", "kotone.wizardTranslate"]);
assert.deepEqual(companion(WIZARD_STEP.TRANSLATE, "ready", noPose, control("start", true)), ["idle", "kotone.wizardWaiting"], "Start waits for another game");
assert.deepEqual(companion(WIZARD_STEP.TRANSLATE, "paused"), ["idle", "kotone.wizardTranslatePaused"]);
assert.deepEqual(companion(WIZARD_STEP.TRANSLATE, "paused", noPose, control("resume", true)), ["idle", "kotone.wizardWaiting"]);
assert.deepEqual(companion(WIZARD_STEP.TRANSLATE, "translated", noPose, control("install", true)), ["success", "kotone.wizardTranslated"], "a finished translation moves on whatever install waits for");
assert.deepEqual(companion(WIZARD_STEP.INSTALL, "translated", noPose, control("install")), ["success", "kotone.wizardInstall"]);
assert.deepEqual(companion(WIZARD_STEP.INSTALL, "update_available", noPose, control("update")), ["success", "kotone.wizardUpdate"], "an update says Update");
assert.deepEqual(companion(WIZARD_STEP.INSTALL, "translated", noPose, control("install", true)), ["idle", "kotone.wizardWaiting"], "Install waits for another install");

// The saved-game match.
assert.deepEqual(normalizeProfileMatch({ kind: NO_MATCH, profile_id: null, reason: "none" }), { kind: "no_match", profile_id: null });
assert.deepEqual(normalizeProfileMatch({ kind: "exact_match", profile_id: "gp_b", reason: "same" }), { kind: "exact_match", profile_id: "gp_b" });
assert.throws(() => normalizeProfileMatch({ kind: "exact_match", profile_id: null }), /names no game/);
assert.throws(() => normalizeProfileMatch({ profile_id: "gp_b" }), /invalid/);
assert.throws(() => normalizeProfileMatch(null), /invalid/);

// Every text key the wizard decisions use exists in both languages.
for (const language of SUPPORTED_UI_LANGUAGES) {
  const keys = translationKeys(language);
  assert.deepEqual([...keysUsed].filter((key) => !keys.includes(key)), [], `wizard keys exist in ${language}`);
}
setUiLanguage("en");
assert.equal(t("wizard.check.unsupported", { engine: "Unreal" }), "Kotone cannot translate games made with Unreal yet.");
setUiLanguage("th");

console.log("wizard tests passed");
