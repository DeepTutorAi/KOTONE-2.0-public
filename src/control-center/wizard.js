// Add-game wizard (plan section 7): a full-window view that takes a new game from choosing it to
// playing it in Thai, continues the setup of a saved game at the step its facts give, and checks
// a saved game again where it is now (relink mode, steps 1-2). Its step always comes from what
// the backend reports, never from a stored step number; steps 1-2 save nothing.

import { clearTranslatedText, setMessageText, setTranslatedText, t } from "../i18n.js";
import {
  normalizeProfileMutation,
  userFacingErrorMessage,
  userFacingPath,
} from "../control-center-profile-validation.js";
import { invoke, invokeProfileCommand } from "./tauri.js";
import { labelFor, readableGameNameFromPath, userFacingGameName } from "./dom.js";
import {
  activeGameProfile,
  characterMetadataLoading,
  gameFactsByProfileId,
  gameLibraryProfiles,
  k4PipelineStatus,
  selectedInstallationPath,
} from "./state.js";
import {
  analyzeSelectedInstallation,
  buildProfileRequestFromAnalysis,
  cancelActiveGameAnalysis,
  setSelectedInstallationPath,
} from "./game-analysis.js";
import {
  activeGameStatus,
  activeTranslationProgressView,
  aiModelSummary,
  k4PrimaryControl,
  renderTranslateRestButton,
  renderTranslationProgress,
  showRunError,
} from "./dashboard.js";
import {
  finishCharacterReview,
  prepareGameCover,
  refreshGameCard,
  refreshGameLibrary,
  setCharacterReviewHost,
  setProfileBusy,
} from "./library.js";
import { refreshK4StaticPipelineStatus } from "./k4-pipeline.js";
import { runK4PrimaryAction, startTranslation } from "./k4-run.js";
import { chosenEngine, renderEngineChooser } from "./engine.js";
import { openRuntimeSetupWindow } from "./model.js";
import { aiReadiness, gameStatusInputs } from "./game-status.js";
import { AI_FAILED, AI_UNKNOWN, GAME_CARD_ACTION_LABEL_KEYS, installResultNeedsAttention } from "./game-card-state.js";
import { chooseGameCover, renderGameCover, resetGameCover, storedGameCover } from "./covers.js";
import { showInstallResultDialogue } from "./install.js";
import { changeGameCover, loadGameProfile, runGamePagePrimaryAction, upsertGameProfile } from "./game-profiles.js";
import { renderKotoneCompanion } from "./kotone-companion.js";
import { askKotone, redrawKeepingFocus, restoreFocus } from "./kotone-dialogue.js";
import { showToast } from "./toast.js";
import {
  ADD_GAME_STEPS,
  gameCheckView,
  MOVED_MATCH,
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
} from "./wizard-steps.js";

// A new game is saved with the automatic delivery mode; the backend picks how to patch it.
const NEW_GAME_DELIVERY_MODE = "auto";
const STEP_PANELS = {
  [WIZARD_STEP.CHOOSE]: "#wizard-step-choose",
  [WIZARD_STEP.CHECK]: "#wizard-step-check",
  [WIZARD_STEP.LANGUAGE]: "#wizard-step-language",
  [WIZARD_STEP.CHARACTERS]: "#wizard-step-characters",
  [WIZARD_STEP.AI]: "#wizard-step-ai",
  [WIZARD_STEP.TRANSLATE]: "#wizard-step-run",
  [WIZARD_STEP.INSTALL]: "#wizard-step-run",
};
const WIZARD_PROGRESS_PARTS = {
  headline: "#wizard-run-headline",
  bar: "#wizard-run-progress-shell",
  barFill: "#wizard-run-progress",
  percent: "#wizard-run-percent",
  phase: "#wizard-run-phase",
  announcer: "#wizard-run-announcer",
  steps: "#wizard-install-steps",
  note: "#wizard-install-note",
};
const PRIMARY_REASON_ID = "wizard-primary-reason";
const STEP_TITLE_SELECTOR = "#wizard-step-title";
// The local AI readiness values that this step reads again when it opens.
const AI_STATES_TO_CHECK = [AI_UNKNOWN, AI_FAILED];

// The open wizard, or null while it is closed. Each opening makes a new object, so work that
// finishes after the wizard closed or opened again can tell that it is no longer wanted.
let wizard = null;
// The step indicator is rebuilt only when it changes.
let shownStepRows = "";

function part(selector) {
  return document.querySelector(selector);
}

function freshWizard(mode, step, profileId = null) {
  return {
    // "add" adds a new game or continues a saved game's setup; "relink" checks a saved game again.
    mode,
    step,
    // The saved game: from step 3 on, and the game a relink checks.
    profileId,
    // The game check of step 2: status idle, running, done, failed or cancelled, with the path
    // it checked; when done also its report, its view (gameCheckView), whether the saved games
    // are being searched for it (matching), and the saved game that already holds it (existing)
    // or that moved to it (moved).
    check: { status: "idle", path: null },
    saving: false,
    coverLoading: false,
    coverBusy: false,
    reviewSaving: false,
    aiChecking: false,
    aiSetupOpened: false,
    // The error under the step as { key, params } or { text }, or null.
    error: null,
    // The element that had focus when the wizard opened gets it back when it closes.
    opener: document.activeElement,
  };
}

/** True while the add-game wizard shows. */
export function addGameWizardOpen() {
  return wizard !== null;
}

function savedProfile(run) {
  return gameLibraryProfiles.find((profile) => profile.profile_id === run.profileId) || null;
}

function showWizardView(open) {
  part("#add-game-wizard")?.classList.toggle("hidden", !open);
  // The rail and the pages hide behind the wizard, so focus and the screen reader stay in it.
  part(".cc-layout")?.classList.toggle("hidden", open);
}

function openWizard(run) {
  wizard = run;
  shownStepRows = "";
  showWizardView(true);
  goToStep(run.step);
}

async function closeWizard() {
  const run = wizard;
  if (!run) return;
  wizard = null;
  showWizardView(false);
  setCharacterReviewHost("game");
  // A check still running belongs to the closed wizard.
  await setSelectedInstallationPath(null);
  const profile = run.mode === "relink" ? savedProfile(run) : null;
  if (profile) await loadGameProfile(profile);
  restoreFocus(run.opener);
}

/** Library "Add game": a new game from step 1. */
export async function openAddGameWizard() {
  const run = freshWizard("add", WIZARD_STEP.CHOOSE);
  await setSelectedInstallationPath(null);
  openWizard(run);
}

/**
 * "Continue setup" of the saved game `profile`, at the step its facts give (wizardStepForGame).
 * A game whose step is not known, or that has a problem to fix first, opens its Game page.
 */
export async function continueGameSetup(profile) {
  const step = wizardStepForGame(gameStatusInputs(profile));
  if (step === null) {
    await loadGameProfile(profile);
    return;
  }
  const run = freshWizard("add", step, profile.profile_id);
  await setSelectedInstallationPath(null);
  // The game opens behind the wizard first, so each step reads this game. A game whose character
  // analysis never ran is analyzed now.
  const analyzed = Boolean(gameFactsByProfileId.get(profile.profile_id)?.setup?.characters_analyzed_at);
  const opened = loadGameProfile(profile, { analyzeCharacters: step === WIZARD_STEP.CHARACTERS && !analyzed });
  openWizard(run);
  await opened;
  if (wizard === run) renderAddGameWizard();
}

/**
 * Analyze again or Locate game for the saved game `profile`: checks `path` (steps 1-2), saves
 * the game there when Kotone can translate it, and returns to its Game page.
 */
export async function relinkGame(profile, path) {
  const run = freshWizard("relink", WIZARD_STEP.CHECK, profile.profile_id);
  await setSelectedInstallationPath(path);
  openWizard(run);
}

function focusStepTitle() {
  part(STEP_TITLE_SELECTOR)?.focus();
}

function goToStep(step) {
  const run = wizard;
  run.step = step;
  run.error = null;
  setCharacterReviewHost(step === WIZARD_STEP.CHARACTERS ? "wizard" : "game");
  renderAddGameWizard();
  focusStepTitle();
  const check = run.check;
  if (step === WIZARD_STEP.CHECK && (check.status !== "done" || check.path !== selectedInstallationPath)) {
    void runGameCheck(run);
  }
  if (step === WIZARD_STEP.AI && AI_STATES_TO_CHECK.includes(aiReadiness())) void checkLocalAi(run);
}

// Step 1: the native picker for the game's executable or folder; a chosen game is checked at once.
async function chooseGame(kind) {
  const run = wizard;
  if (!run || run.choosing) return;
  run.choosing = true;
  run.error = null;
  let path;
  try {
    path = await invoke(kind === "folder" ? "select_game_directory" : "select_game_executable");
  } catch (err) {
    if (wizard === run) {
      run.error = userFacingErrorMessage(err);
      renderAddGameWizard();
    }
    return;
  } finally {
    run.choosing = false;
  }
  if (!path || wizard !== run) return;
  await setSelectedInstallationPath(path);
  run.check = { status: "idle", path: null };
  goToStep(WIZARD_STEP.CHECK);
}

// Step 2: the analysis of the chosen game, then the saved-game search (adding) or the relink.
async function runGameCheck(run) {
  const check = { status: "running", path: selectedInstallationPath };
  run.check = check;
  renderAddGameWizard();
  const current = () => wizard === run && run.check === check;
  let report;
  try {
    report = await analyzeSelectedInstallation();
  } catch (err) {
    if (!current()) return;
    run.check = { status: "failed", path: check.path, error: userFacingErrorMessage(err) };
    renderAddGameWizard();
    return;
  }
  if (!current()) return;
  if (!report) {
    run.check = { status: "cancelled", path: check.path };
    renderAddGameWizard();
    return;
  }
  const done = { status: "done", path: check.path, report, view: gameCheckView(report), matching: false, existing: null, moved: null };
  run.check = done;
  renderAddGameWizard();
  if (!done.view.canContinue) return;
  if (run.mode === "relink") await relinkCheckedGame(run, done);
  else await findSavedGame(run, done);
}

async function cancelGameCheck() {
  const run = wizard;
  if (!run || run.check.status !== "running") return;
  run.check = { status: "cancelled", path: run.check.path };
  renderAddGameWizard();
  await cancelActiveGameAnalysis();
}

// A saved game that already holds the checked installation is offered instead of a second copy.
async function findSavedGame(run, check) {
  const current = () => wizard === run && run.check === check;
  check.matching = true;
  renderAddGameWizard();
  let match;
  try {
    const request = buildProfileRequestFromAnalysis(check.report, NEW_GAME_DELIVERY_MODE);
    match = await invokeProfileCommand("match_game_profile", { request }, normalizeProfileMatch);
    if (current() && match.kind !== NO_MATCH && !gameLibraryProfiles.some((item) => item.profile_id === match.profile_id)) {
      await refreshGameLibrary();
    }
  } catch (err) {
    if (!current()) return;
    run.check = { status: "failed", path: check.path, error: userFacingErrorMessage(err) };
    renderAddGameWizard();
    return;
  }
  if (!current()) return;
  check.matching = false;
  if (match.kind !== NO_MATCH) {
    const saved = gameLibraryProfiles.find((item) => item.profile_id === match.profile_id);
    if (!saved) run.check = { status: "failed", path: check.path, error: { key: "error.gameAlreadyAdded", params: {} } };
    else if (match.kind === MOVED_MATCH) check.moved = saved;
    else check.existing = saved;
  }
  renderAddGameWizard();
}

// The saved game whose folder is gone moves to the checked one and keeps its translation. Next
// still adds the checked game as a new one.
async function useMovedGame() {
  const run = wizard;
  const moved = run?.check.moved;
  if (!moved || run.saving) return;
  run.mode = "relink";
  run.profileId = moved.profile_id;
  await relinkCheckedGame(run, run.check);
  if (wizard !== run) return;
  // The move was not saved. The next check must ask again, not move the saved game to whatever
  // folder was picked then.
  run.mode = "add";
  run.profileId = null;
  renderAddGameWizard();
}

async function openExistingGame() {
  const existing = wizard?.check.existing;
  if (!existing) return;
  await closeWizard();
  await loadGameProfile(existing);
}

// Relink mode: the saved game moves to the checked place, then its Game page opens again.
async function relinkCheckedGame(run, check) {
  const profile = savedProfile(run);
  if (!profile) {
    run.error = { key: "error.profileNotFound", params: {} };
    renderAddGameWizard();
    return;
  }
  run.saving = true;
  renderAddGameWizard();
  setProfileBusy(profile.profile_id, true);
  let relinked = null;
  try {
    const mutation = await invokeProfileCommand("relink_game_profile", {
      request: {
        profileId: profile.profile_id,
        expectedRevision: profile.revision,
        target: buildProfileRequestFromAnalysis(check.report, profile.preferred_delivery_mode),
      },
    }, normalizeProfileMutation);
    relinked = mutation.profile;
    upsertGameProfile(relinked);
  } catch (err) {
    // Check again runs the check and this save once more.
    run.check = { status: "failed", path: check.path, error: userFacingErrorMessage(err), messageKey: "wizard.check.relinkFailed" };
  } finally {
    setProfileBusy(profile.profile_id, false);
    run.saving = false;
    if (wizard === run) renderAddGameWizard();
  }
  if (!relinked) return;
  void refreshGameCard(relinked.profile_id);
  showToast(t("toast.gameReanalyzed", { name: userFacingGameName(relinked) }));
  // A user who already left the wizard stays where they went.
  if (wizard === run) await closeWizard();
}

// Step 3: the checked game is saved; it then opens behind the wizard, its characters are
// analyzed and its cover is found.
async function saveNewGame(run) {
  run.saving = true;
  run.error = null;
  renderAddGameWizard();
  let profile;
  try {
    const request = buildProfileRequestFromAnalysis(run.check.report, NEW_GAME_DELIVERY_MODE);
    profile = (await invokeProfileCommand("create_game_profile", { request }, normalizeProfileMutation)).profile;
  } catch (err) {
    run.saving = false;
    if (wizard === run) {
      run.error = userFacingErrorMessage(err);
      renderAddGameWizard();
    }
    return;
  }
  run.saving = false;
  upsertGameProfile(profile);
  // A user who left while it was saved finds the game in the Library.
  if (wizard !== run) return;
  run.profileId = profile.profile_id;
  run.coverLoading = true;
  renderAddGameWizard();
  const opened = loadGameProfile(profile, { analyzeCharacters: true });
  await prepareGameCover(profile.profile_id);
  run.coverLoading = false;
  if (wizard === run) renderAddGameWizard();
  await opened;
}

const WIZARD_COVER_FEEDBACK = {
  show(key, params) {
    if (!wizard) return;
    wizard.error = { key, params };
    renderAddGameWizard();
  },
  clear() {
    if (!wizard) return;
    wizard.error = null;
    renderAddGameWizard();
  },
};

async function changeWizardCover(change) {
  const run = wizard;
  if (!run?.profileId || run.coverBusy || run.coverLoading) return;
  run.coverBusy = true;
  renderAddGameWizard();
  await changeGameCover(run.profileId, change, WIZARD_COVER_FEEDBACK);
  run.coverBusy = false;
  if (wizard === run) renderAddGameWizard();
}

// Step 4: Next records the review as finished, Skip as skipped; both are kept by the backend.
async function finishCharacters(run, review) {
  if (gameFactsByProfileId.get(run.profileId)?.setup?.character_review) {
    goToStep(WIZARD_STEP.AI);
    return;
  }
  run.reviewSaving = true;
  renderAddGameWizard();
  const saved = await finishCharacterReview(run.profileId, review);
  run.reviewSaving = false;
  if (wizard !== run) return;
  if (saved) goToStep(WIZARD_STEP.AI);
  else renderAddGameWizard();
}

// Step 5: the model gate says whether the local AI is installed.
async function checkLocalAi(run) {
  run.aiChecking = true;
  renderAddGameWizard();
  await refreshK4StaticPipelineStatus();
  run.aiChecking = false;
  if (wizard === run) renderAddGameWizard();
}

// Check again, pressed by the user: a model that is still missing then asks for the setup again
// instead of waiting for a setup window that may have closed or failed.
function checkLocalAiAgain(run) {
  run.aiSetupOpened = false;
  return checkLocalAi(run);
}

// The Local AI Setup window installs the model the gate uses; the step waits for it to report.
async function openLocalAiSetup() {
  const run = wizard;
  const modelId = k4PipelineStatus?.model_runtime_gate?.active_model?.model_id;
  if (!run || !modelId) return;
  run.error = null;
  try {
    await openRuntimeSetupWindow(modelId);
    run.aiSetupOpened = true;
  } catch (err) {
    run.error = { key: "wizard.ai.setupError", params: { reason: userFacingErrorMessage(err) } };
  }
  if (wizard === run) renderAddGameWizard();
}

async function requestCloseWizard() {
  const run = wizard;
  if (!run) return;
  // Only a chosen game that is not saved yet would be lost; anything saved stays.
  if (run.mode === "add" && !run.profileId && selectedInstallationPath) {
    const answer = await askKotone({
      message: t("kotone.wizardLeave"),
      choices: [
        { id: "leave", label: t("wizard.leave"), tone: "danger" },
        { id: "stay", label: t("wizard.stay"), cancel: true },
      ],
    });
    if (answer !== "leave" || wizard !== run) return;
  }
  await closeWizard();
}

// The main button of each step: { labelKey, enabled, reasonKey, reasonParams, press }, or null
// when the step shows none.
function primaryButton(run) {
  const check = run.check;
  switch (run.step) {
    case WIZARD_STEP.CHOOSE:
      return {
        labelKey: "wizard.next",
        enabled: Boolean(selectedInstallationPath),
        press: () => goToStep(WIZARD_STEP.CHECK),
      };
    case WIZARD_STEP.CHECK:
      if (run.mode === "relink") return null;
      return {
        labelKey: "wizard.next",
        enabled: check.status === "done" && check.view.canContinue && !check.matching && !check.existing,
        reasonKey: check.status === "done" && !check.view.canContinue ? "wizard.check.cannotAdd" : null,
        press: () => goToStep(WIZARD_STEP.LANGUAGE),
      };
    case WIZARD_STEP.LANGUAGE:
      return run.profileId
        ? { labelKey: "wizard.next", enabled: !run.coverBusy, press: () => goToStep(WIZARD_STEP.CHARACTERS) }
        : { labelKey: "wizard.language.save", enabled: !run.saving, press: () => saveNewGame(run) };
    case WIZARD_STEP.CHARACTERS: {
      const setup = gameFactsByProfileId.get(run.profileId)?.setup;
      const ready = Boolean(setup?.character_review || setup?.characters_analyzed_at) && !characterMetadataLoading;
      return {
        labelKey: "wizard.next",
        enabled: ready && !run.reviewSaving,
        reasonKey: ready || characterMetadataLoading ? null : "wizard.characters.notAnalyzed",
        press: () => finishCharacters(run, "reviewed"),
      };
    }
    case WIZARD_STEP.AI: {
      const view = aiStepView(run);
      return { labelKey: "wizard.next", enabled: view.canContinue, reasonKey: view.reasonKey, press: () => goToStep(WIZARD_STEP.TRANSLATE) };
    }
    default:
      return runPrimaryButton(run);
  }
}

// See how to fix in the install step: files an install left to fix are explained here with
// their recovery choices; any other problem is explained on the game's page.
async function fixGameProblem(run) {
  const lastInstall = gameFactsByProfileId.get(run.profileId)?.lastInstall;
  if (installResultNeedsAttention(lastInstall)) {
    await showInstallResultDialogue(lastInstall);
    return;
  }
  await closeWizard();
  await runGamePagePrimaryAction();
}

// Steps 6 and 7 carry out the open game's main action, which is this game's once it opened.
function runPrimaryButton(run) {
  if (activeGameProfile?.profile_id !== run.profileId) return null;
  const control = k4PrimaryControl();
  const primary = wizardRunPrimary(run.step, activeGameStatus(), control);
  if (primary === WIZARD_NEXT) return { labelKey: "wizard.next", enabled: true, press: () => goToStep(WIZARD_STEP.INSTALL) };
  if (!primary) return null;
  return {
    labelKey: GAME_CARD_ACTION_LABEL_KEYS[primary],
    enabled: !control.disabled,
    reasonKey: control.disabled ? control.reasonKey : null,
    reasonParams: control.reasonParams,
    press: () => (primary === "fix" ? fixGameProblem(run) : runK4PrimaryAction()),
  };
}

function backAvailable(run) {
  if (run.saving) return false;
  if (run.step === WIZARD_STEP.CHOOSE) return false;
  // Back never undoes saved work, so a saved game does not go back to choosing or checking it.
  return !(run.step === WIZARD_STEP.LANGUAGE && run.profileId);
}

async function pressBack() {
  const run = wizard;
  if (!run || !backAvailable(run)) return;
  if (run.step === WIZARD_STEP.CHECK && run.check.status === "running") await cancelGameCheck();
  if (wizard === run) goToStep(run.step - 1);
}

async function pressNext() {
  const run = wizard;
  const button = run ? primaryButton(run) : null;
  if (!button?.enabled) return;
  await button.press();
}

// The lines that did not pass are translated again in the translate step.
async function pressTranslateRest() {
  if (!wizard) return;
  goToStep(WIZARD_STEP.TRANSLATE);
  await startTranslation();
}

async function pressSkip() {
  const run = wizard;
  if (!run || run.step !== WIZARD_STEP.CHARACTERS || run.reviewSaving) return;
  await finishCharacters(run, "skipped");
}

function setShown(selector, shown) {
  part(selector)?.classList.toggle("hidden", !shown);
}

function showKey(selector, key, params = {}) {
  const element = part(selector);
  if (!element) return;
  if (key) setTranslatedText(element, key, params);
  element.classList.toggle("hidden", !key);
}

function renderStepRows(run) {
  const rows = wizardStepRows(run.step, run.mode === "relink" ? RELINK_STEPS : ADD_GAME_STEPS);
  const shown = JSON.stringify(rows);
  const list = part("#wizard-steps");
  if (!list || shown === shownStepRows) return;
  shownStepRows = shown;
  list.replaceChildren(...rows.map((row) => {
    const item = document.createElement("li");
    item.className = "cc-wizard-step-item";
    item.dataset.status = row.status;
    if (row.status === "current") item.setAttribute("aria-current", "step");
    const mark = document.createElement("span");
    mark.className = "cc-wizard-step-mark";
    mark.setAttribute("aria-hidden", "true");
    mark.textContent = row.status === "done" ? "✓" : String(row.position);
    const label = document.createElement("span");
    label.className = "cc-wizard-step-label";
    setTranslatedText(label, row.labelKey);
    const status = document.createElement("span");
    status.className = "cc-visually-hidden";
    setTranslatedText(status, row.statusKey);
    item.append(mark, label, status);
    return item;
  }));
}

function checkedGameName(check) {
  try {
    return buildProfileRequestFromAnalysis(check.report, NEW_GAME_DELIVERY_MODE).displayName;
  } catch {
    return readableGameNameFromPath(check.path);
  }
}

function engineText(engine) {
  return engine === "unknown" ? t("gameCard.engineUnknown") : labelFor(engine);
}

// Each render function draws its step and returns Kotone's pose and line for it.
function renderChooseStep() {
  setShown("#wizard-path-row", Boolean(selectedInstallationPath));
  const path = part("#wizard-path");
  if (path) path.textContent = selectedInstallationPath ? userFacingPath(selectedInstallationPath) : "";
  return { pose: "welcome", messageKey: "kotone.wizardChoose" };
}

function renderCheckStep(run) {
  const check = run.check;
  const done = check.status === "done";
  const path = check.path || selectedInstallationPath;
  part("#wizard-check-path").textContent = path ? userFacingPath(path) : "";
  const statusKey = {
    running: "wizard.check.running",
    failed: check.messageKey || "wizard.check.failed",
    cancelled: "wizard.check.cancelled",
  }[check.status];
  const view = done ? check.view : null;
  let headline = statusKey ? { key: statusKey, params: { reason: check.error } } : null;
  if (done && check.matching) headline = { key: "wizard.check.matching" };
  if (done && check.existing) headline = { key: "wizard.check.alreadyAdded", params: { name: userFacingGameName(check.existing) } };
  if (done && check.moved) headline = { key: "wizard.check.moved", params: { name: userFacingGameName(check.moved) } };
  if (done && run.saving) headline = { key: "wizard.check.relinking" };
  // In relink mode a game Kotone cannot translate keeps its saved place.
  if (done && run.mode === "relink" && !view.canContinue) headline = { key: "wizard.check.relinkKept" };
  showKey("#wizard-check-status", headline?.key, headline?.params);
  setShown("#wizard-check-progress", check.status === "running");
  setShown("#btn-wizard-cancel-check", check.status === "running");
  setShown("#btn-wizard-retry-check", check.status === "failed" || check.status === "cancelled");
  setShown("#btn-wizard-open-existing", Boolean(done && check.existing));
  setShown("#btn-wizard-use-moved", Boolean(done && check.moved && !run.saving));
  setShown("#wizard-check-facts", done);
  if (done) {
    part("#wizard-check-name").textContent = checkedGameName(check);
    part("#wizard-check-engine").textContent = engineText(view.engine);
  }
  showKey("#wizard-check-verdict", view?.messageKey, { engine: view ? engineText(view.engine) : "" });
  if (view) part("#wizard-check-verdict").dataset.tone = view.tone;
  setShown("#wizard-check-risks", Boolean(view?.risks.length));
  part("#wizard-check-risk-list")?.replaceChildren(...(view?.risks || []).map((risk) => {
    const item = document.createElement("li");
    if (risk.key) setTranslatedText(item, risk.key);
    else item.textContent = risk.text;
    return item;
  }));
  if (check.status === "running") return { pose: "scanning", messageKey: "kotone.wizardChecking" };
  if (check.status === "failed") return { pose: "error", messageKey: "kotone.wizardCheckFailed" };
  if (check.status === "cancelled") return { pose: "idle", messageKey: "kotone.wizardCheckCancelled" };
  if (check.existing) return { pose: "idle", messageKey: "kotone.wizardAlreadyAdded" };
  if (check.moved) return { pose: "idle", messageKey: "kotone.wizardMoved" };
  return view ? { pose: view.pose, messageKey: view.kotoneKey } : { pose: "scanning", messageKey: "kotone.wizardChecking" };
}

function renderLanguageStep(run) {
  const profile = savedProfile(run);
  const game = part("#wizard-language-game");
  if (game) game.textContent = profile ? userFacingGameName(profile) : checkedGameName(run.check);
  setShown("#wizard-language-note", !profile);
  setShown("#wizard-cover-area", Boolean(profile));
  if (!profile) return { pose: "idle", messageKey: "kotone.wizardLanguage" };
  renderGameCover(part("#wizard-cover"), profile);
  const cover = storedGameCover(profile.profile_id);
  const busy = run.coverLoading || run.coverBusy;
  let statusKey = "wizard.cover.none";
  if (run.coverLoading) statusKey = "wizard.cover.searching";
  else if (cover?.file_path) statusKey = cover.source === "user" ? "wizard.cover.user" : "wizard.cover.auto";
  else if (cover?.source === "none_found") statusKey = "wizard.cover.notFound";
  setTranslatedText(part("#wizard-cover-status"), statusKey);
  part("#btn-wizard-cover-choose").disabled = busy;
  setShown("#btn-wizard-cover-auto", cover?.source === "user");
  part("#btn-wizard-cover-auto").disabled = busy;
  if (run.coverLoading) return { pose: "scanning", messageKey: "kotone.wizardCoverSearching" };
  return cover?.file_path
    ? { pose: "idle", messageKey: "kotone.wizardCoverFound" }
    : { pose: "idle", messageKey: "kotone.wizardCoverNotFound" };
}

function renderCharactersStep() {
  return characterMetadataLoading
    ? { pose: "scanning", messageKey: "kotone.wizardCharactersAnalyzing" }
    : { pose: "idle", messageKey: "kotone.wizardCharacters" };
}

function aiStepView(run) {
  return wizardAiView({
    engine: chosenEngine(),
    ai: aiReadiness(),
    running: aiModelSummary().running,
    checking: run.aiChecking,
    setupOpened: run.aiSetupOpened,
  });
}

function renderAiStep(run) {
  const view = aiStepView(run);
  renderEngineChooser(part("#wizard-ai-engine"), part("#wizard-ai-local"));
  const model = aiModelSummary().name;
  part("#wizard-ai-model").textContent = model || "—";
  if (view.valueKey) setTranslatedText(part("#wizard-ai-state"), view.valueKey, { model });
  setShown("#btn-wizard-ai-setup", view.setupButton);
  setShown("#btn-wizard-ai-check", view.checkButton);
  part("#btn-wizard-ai-check").disabled = run.aiChecking;
  return { pose: view.pose, messageKey: view.kotoneKey };
}

// Steps 6 and 7 draw the open game's progress view, as the Game page does.
function renderRunStep(run) {
  if (activeGameProfile?.profile_id !== run.profileId) {
    showKey("#wizard-run-headline", "setup.checking");
    setShown("#wizard-run-progress-shell", false);
    return { pose: "idle", messageKey: run.step === WIZARD_STEP.TRANSLATE ? "kotone.wizardTranslate" : "kotone.wizardInstall" };
  }
  const status = activeGameStatus();
  const view = activeTranslationProgressView(status);
  const parts = Object.fromEntries(Object.entries(WIZARD_PROGRESS_PARTS).map(([name, selector]) => [name, part(selector)]));
  renderTranslationProgress(parts, view, run.profileId);
  showRunError(part("#wizard-run-error"));
  // Before and during a translation the step says whether the window may close; during an
  // install the progress view says so.
  showKey("#wizard-tray-note", wizardTrayNoteKey(run.step, status, { progressTrayNote: view.trayNote }));
  return wizardRunCompanion(run.step, status, view, k4PrimaryControl());
}

function renderFooter(run) {
  setShown("#btn-wizard-back", backAvailable(run));
  const skip = run.step === WIZARD_STEP.CHARACTERS && !gameFactsByProfileId.get(run.profileId)?.setup?.character_review;
  setShown("#btn-wizard-skip", skip);
  part("#btn-wizard-skip").disabled = run.reviewSaving;
  const runStep = run.step === WIZARD_STEP.TRANSLATE || run.step === WIZARD_STEP.INSTALL;
  const ownGame = runStep && activeGameProfile?.profile_id === run.profileId;
  renderTranslateRestButton(part("#btn-wizard-translate-rest"), ownGame ? activeGameStatus() : null);
  setShown("#btn-wizard-finish", ownGame && wizardFinishShown(run.step, activeGameStatus()));

  const button = part("#btn-wizard-next");
  const primary = primaryButton(run);
  button.classList.toggle("hidden", !primary);
  button.disabled = !primary?.enabled;
  if (primary) {
    button.dataset.action = primary.labelKey;
    setTranslatedText(button, primary.labelKey);
  }
  // A disabled button cannot take focus to show why, so the reason is text beside it.
  const reasonKey = primary && !primary.enabled ? primary.reasonKey : null;
  showKey(`#${PRIMARY_REASON_ID}`, reasonKey, primary?.reasonParams);
  if (reasonKey) button.setAttribute("aria-describedby", PRIMARY_REASON_ID);
  else button.removeAttribute("aria-describedby");
}

function renderError(run) {
  const element = part("#wizard-error");
  if (!element) return;
  if (run.error) {
    setMessageText(element, run.error);
  } else {
    clearTranslatedText(element);
    element.textContent = "";
  }
  element.classList.toggle("hidden", !run.error);
}

const STEP_RENDERERS = {
  [WIZARD_STEP.CHOOSE]: renderChooseStep,
  [WIZARD_STEP.CHECK]: renderCheckStep,
  [WIZARD_STEP.LANGUAGE]: renderLanguageStep,
  [WIZARD_STEP.CHARACTERS]: renderCharactersStep,
  [WIZARD_STEP.AI]: renderAiStep,
  [WIZARD_STEP.TRANSLATE]: renderRunStep,
  [WIZARD_STEP.INSTALL]: renderRunStep,
};

/**
 * Draws the open wizard: its title, step indicator, the current step, Kotone and the buttons.
 * It runs again after every redraw of the open game's progress view, so it only updates what
 * is already on the page and keeps keyboard focus where it is.
 */
export function renderAddGameWizard() {
  const run = wizard;
  if (!run) return;
  // A pressed button can hide or turn disabled in this redraw, such as Start turning into a
  // Pause that waits; focus then moves to the step heading instead of the page body.
  redrawKeepingFocus(() => drawAddGameWizard(run), STEP_TITLE_SELECTOR);
}

function drawAddGameWizard(run) {
  const profile = savedProfile(run);
  const title = part("#wizard-title");
  if (run.mode === "relink" && profile) setTranslatedText(title, "wizard.relinkTitle", { name: userFacingGameName(profile) });
  else if (profile) setTranslatedText(title, "wizard.setupTitle", { name: userFacingGameName(profile) });
  else setTranslatedText(title, "library.addGame");
  renderStepRows(run);
  const panel = STEP_PANELS[run.step];
  for (const selector of new Set(Object.values(STEP_PANELS))) setShown(selector, selector === panel);
  setTranslatedText(part("#wizard-step-title"), wizardStepLabelKey(run.step));
  renderKotoneCompanion(part("#wizard-companion"), STEP_RENDERERS[run.step](run));
  renderError(run);
  renderFooter(run);
}

/** Wires the wizard's buttons and Esc; the Library's Add game buttons open it. */
export function initAddGameWizard() {
  const click = (selector, handler) => part(selector)?.addEventListener("click", handler);
  click("#btn-wizard-close", () => requestCloseWizard());
  click("#btn-wizard-back", () => pressBack());
  click("#btn-wizard-next", () => pressNext());
  click("#btn-wizard-skip", () => pressSkip());
  click("#btn-wizard-translate-rest", () => pressTranslateRest());
  click("#btn-wizard-finish", () => closeWizard());
  click("#btn-wizard-choose-exe", () => chooseGame("executable"));
  click("#btn-wizard-choose-folder", () => chooseGame("folder"));
  click("#btn-wizard-cancel-check", () => cancelGameCheck());
  click("#btn-wizard-retry-check", () => wizard && runGameCheck(wizard));
  click("#btn-wizard-open-existing", () => openExistingGame());
  click("#btn-wizard-use-moved", () => useMovedGame());
  click("#btn-wizard-cover-choose", () => changeWizardCover(chooseGameCover));
  click("#btn-wizard-cover-auto", () => changeWizardCover(resetGameCover));
  click("#btn-wizard-ai-setup", () => openLocalAiSetup());
  click("#btn-wizard-ai-check", () => wizard && checkLocalAiAgain(wizard));
  // Esc closes the wizard wherever focus is, also on the page body; a dialog over it answers its
  // own Esc, and a control that handled Esc itself keeps it.
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !wizard || event.defaultPrevented) return;
    if (["#kotone-dialogue", "#colab-dialog"].some((selector) => part(selector)?.open)) return;
    event.preventDefault();
    void requestCloseWizard();
  });
  // The setup window reports only its Finish button, so the AI step reads the gate again when the
  // user comes back to this window, for example after closing that window another way.
  window.addEventListener("focus", () => {
    const run = wizard;
    if (run?.step === WIZARD_STEP.AI && run.aiSetupOpened && !run.aiChecking) void checkLocalAi(run);
  });
}
