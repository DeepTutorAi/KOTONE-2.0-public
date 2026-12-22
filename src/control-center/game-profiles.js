// Game profile actions: open (the Game page), rename, covers and remove; the Library card
// actions and the Game page's main and checklist actions, which hand adding, continuing the setup
// of, re-analyzing and locating a game to the add-game wizard; startup reattach to a running
// translation, and the open game's translation job list.

import { setMessageText, setTranslatedText, t, uiLanguage } from "../i18n.js";
import {
  backendErrorCode,
  isRecord,
  knownErrorText,
  normalizeK4JobProgressSummary,
  normalizeProfileMutation,
  normalizeTranslationJobList,
  userFacingErrorMessage,
} from "../control-center-profile-validation.js";
import { invoke, invokeProfileCommand } from "./tauri.js";
import { appendTranslatedMeta, labelFor, userFacingGameName } from "./dom.js";
import {
  activeGameProfile,
  activeTranslationInstall,
  assignActiveGameProfile,
  assignCharacterMetadataProfileId,
  assignCharacterMetadataRows,
  assignGameLibraryProfiles,
  gameFactsByProfileId,
  gameLibraryProfiles,
  k4PatchOperationInFlight,
  k4PipelineStatus,
  patchMarkerStatusByProfileId,
  runningGeneration,
} from "./state.js";
import { developerModeEnabled, navigateTo } from "./navigation.js";
import { chosenEngine } from "./engine.js";
import { ENGINE } from "./engine-view.js";
import { k4PrimaryControl, refreshDashboard, renderSetupChecklist } from "./dashboard.js";
import {
  clearGameLibraryError,
  forgetLibraryGame,
  loadGameFacts,
  refreshCharacterMetadata,
  refreshGameCard,
  refreshGameLibrary,
  refreshPatchMarkerStatuses,
  renderCharacterMetadataPanel,
  renderGameLibrary,
  setProfileBusy,
  showCharacterMetadataError,
  showGameLibraryError,
  showGameLibraryNotice,
} from "./library.js";
import { openRuntimeSetupWindow } from "./model.js";
import { aiReadiness } from "./game-status.js";
import { refreshK4StaticPipelineStatus, resetK4RunForGameSwitch } from "./k4-pipeline.js";
import {
  ensureK4RunProgressPolling,
  loadActiveK4Generation,
  reattachActiveK4Generation,
  stopK4RunProgressPolling,
} from "./k4-progress.js";
import { runK4PrimaryAction } from "./k4-run.js";
import { reattachTranslationInstall, runTranslationInstall, showInstallResultDialogue } from "./install.js";
import { resetManualCorrectionForm } from "./corrections.js";
import {
  AI_FAILED,
  gameProgressPercent,
  GENERATION_KNOWN,
  installedPatchJobId,
  installResultNeedsAttention,
} from "./game-card-state.js";
import { chooseGameCover, resetGameCover } from "./covers.js";
import {
  clearGamePageError,
  closeGameRename,
  openGameRename,
  renderGamePage,
  setGamePageBusy,
  showGamePageError,
  showGameRenameError,
} from "./game-page.js";
import { askKotone, restoreFocus } from "./kotone-dialogue.js";
import { showToast } from "./toast.js";

const TRANSLATION_HISTORY_LIMIT = 12;
const COVER_ERROR_CODE_PREFIX = "COVER_";
const REMOVE_DONE_CODE = "REMOVE_DONE";
let translationJobHistory = [];
let translationJobHistoryProfileId = null;
let translationHistoryLoading = false;
let translationHistoryReloadQueued = false;
let translationProgressByJobId = new Map();
let gameRenameInFlight = false;
// The game whose card action runs now, and whether the folder picker of Locate game is open.
let cardActionProfileId = null;
let locatingGame = false;
// The add-game wizard sits above this module; the entry module registers its two entry points
// for saved games: { continueSetup(profile), relink(profile, path) }.
let setupWizard;

export function setGameSetupWizard(wizard) {
  setupWizard = wizard;
}

// Where an action started decides where its error is shown. `show(key, params)` shows the text
// of a key, so a language switch translates the message again.
const LIBRARY_FEEDBACK = { show: showGameLibraryNotice, clear: clearGameLibraryError };
const GAME_PAGE_FEEDBACK = { show: showGamePageError, clear: clearGamePageError };

// Card actions that the Game page's main button carries out (k4-run.js runK4PrimaryAction).
const CARD_ACTIONS_RUN_ON_GAME_PAGE = ["start", "resume", "pause", "install", "update", "uninstall", "play"];

/** Stores a saved or changed game and redraws its card and, when it is open, its Game page. */
export function upsertGameProfile(profile) {
  const index = gameLibraryProfiles.findIndex((item) => item.profile_id === profile.profile_id);
  if (index >= 0) gameLibraryProfiles[index] = profile;
  else gameLibraryProfiles.push(profile);
  if (activeGameProfile?.profile_id === profile.profile_id) {
    assignActiveGameProfile(profile);
    renderSetupChecklist();
  }
  renderGameLibrary();
  renderGamePage();
}

function removeGameProfile(profileId) {
  assignGameLibraryProfiles(gameLibraryProfiles.filter((profile) => profile.profile_id !== profileId));
  patchMarkerStatusByProfileId.delete(profileId);
  forgetLibraryGame(profileId);
  if (activeGameProfile?.profile_id === profileId) selectActiveGameProfile(null);
  renderGameLibrary();
  renderGamePage();
  renderCharacterMetadataPanel();
}

// Returns true when the active game changed; every per-game run field is then reset.
function selectActiveGameProfile(profile) {
  const profileChanged = activeGameProfile?.profile_id !== profile?.profile_id;
  assignActiveGameProfile(profile);
  if (!profileChanged) return false;
  resetK4RunForGameSwitch();
  resetManualCorrectionForm();
  assignCharacterMetadataRows([]);
  assignCharacterMetadataProfileId(null);
  closeGameRename();
  clearGamePageError();
  return true;
}

const READY_JOB_STATE = "ready_for_translation";
// Text keys for the translation job states the backend stores (translation_job.rs).
const JOB_STATE_KEYS = {
  created: "jobs.state.created",
  ready_for_translation: "jobs.state.ready",
  blocked_needs_font_plan: "jobs.state.needsFont",
  blocked_manual_review: "jobs.state.needsReview",
  stale_source_changed: "jobs.state.sourceChanged",
  interrupted: "jobs.state.interrupted",
  completed_placeholder: "jobs.state.finished",
};

function setTranslationHistoryStatus(state, key, params = {}) {
  const el = document.querySelector("#translation-history-status");
  if (!el) return;
  el.dataset.state = state;
  setTranslatedText(el, key, params);
}

function clearTranslationHistoryError() {
  document.querySelector("#translation-history-error")?.classList.add("hidden");
}

function showTranslationHistoryError(err) {
  const el = document.querySelector("#translation-history-error");
  if (el) {
    setMessageText(el, userFacingErrorMessage(err));
    el.classList.remove("hidden");
  }
  setTranslationHistoryStatus("error", "jobs.statusError");
}

function jobUnitTotal(job) {
  if (Array.isArray(job.frozen_units)) return job.frozen_units.length;
  if (Array.isArray(job.unit_ids)) return job.unit_ids.length;
  return 0;
}

// A job whose progress could not be read says so instead of showing 0%.
function formatJobHistoryProgress(job) {
  const progress = translationProgressByJobId.get(job.job_id);
  if (!progress) return { key: "jobs.progressUnknown" };
  const total = progress.total || jobUnitTotal(job);
  if (total <= 0) return { key: "jobs.progressNoLines" };
  const untranslated = progress.attempted - progress.completed;
  return {
    key: untranslated > 0 ? "jobs.progressValueUntranslated" : "jobs.progressValue",
    params: {
      percent: gameProgressPercent(progress.completed, total),
      completed: progress.completed,
      total,
      untranslated,
    },
  };
}

// A job ready for translation whose every line is translated says that it is complete.
function jobStateKey(job) {
  const progress = translationProgressByJobId.get(job.job_id);
  const total = progress ? progress.total || jobUnitTotal(job) : 0;
  if (job.job_state === READY_JOB_STATE && total > 0 && progress.completed >= total) return "jobs.state.complete";
  return Object.hasOwn(JOB_STATE_KEYS, job.job_state) ? JOB_STATE_KEYS[job.job_state] : null;
}

// A database time ("2026-12-14 01:02:03", in UTC) as the user's own date and time.
function localTimeText(databaseTime) {
  const time = new Date(`${String(databaseTime).replace(" ", "T")}Z`);
  return Number.isNaN(time.getTime())
    ? String(databaseTime ?? "")
    : time.toLocaleString(uiLanguage(), { dateStyle: "medium", timeStyle: "short" });
}

function translationJobCard(job, number) {
  const card = document.createElement("article");
  card.className = "cc-profile-card cc-history-card";
  const head = document.createElement("div");
  head.className = "cc-profile-card-head";
  const title = document.createElement("h4");
  setTranslatedText(title, "jobs.title", { number });
  const state = document.createElement("span");
  state.className = "cc-analysis-status";
  state.dataset.state = job.job_state === READY_JOB_STATE ? "complete" : "unknown";
  const stateKey = jobStateKey(job);
  if (stateKey) setTranslatedText(state, stateKey);
  else state.textContent = labelFor(job.job_state);
  head.append(title, state);

  const facts = document.createElement("dl");
  facts.className = "cc-profile-meta";
  appendTranslatedMeta(facts, "jobs.progress", formatJobHistoryProgress(job));
  appendTranslatedMeta(facts, "jobs.model", job.model_identity ? { text: job.model_identity } : { key: "jobs.modelNotRecorded" });
  appendTranslatedMeta(facts, "jobs.started", { text: localTimeText(job.created_at) });
  // The internal job id helps developers match a job with logs and diagnostics; turning developer
  // mode on or off shows or hides it with the other developer-only parts.
  for (const element of appendTranslatedMeta(facts, "jobs.jobId", { text: job.job_id })) {
    element.setAttribute("data-developer-only", "");
    element.classList.toggle("hidden", !developerModeEnabled());
  }
  card.append(head, facts);
  return card;
}

function renderTranslationHistory() {
  const list = document.querySelector("#translation-history-list");
  if (!list) return;
  const jobs = translationJobHistoryProfileId === activeGameProfile?.profile_id ? translationJobHistory : [];
  if (!jobs.length) {
    const empty = document.createElement("div");
    empty.className = "cc-empty-state";
    setTranslatedText(empty, translationHistoryLoading ? "jobs.loading" : "jobs.empty");
    list.replaceChildren(empty);
    return;
  }
  // Jobs come newest first; each is numbered in the order it was made.
  list.replaceChildren(...jobs.slice(0, TRANSLATION_HISTORY_LIMIT)
    .map((job, index) => translationJobCard(job, jobs.length - index)));
}

/** Reloads the open game's translation jobs; a call made during a load reloads once it ends. */
export async function refreshTranslationHistory() {
  if (translationHistoryLoading) {
    translationHistoryReloadQueued = true;
    return;
  }
  const profileId = activeGameProfile?.profile_id || null;
  translationHistoryLoading = true;
  clearTranslationHistoryError();
  setTranslationHistoryStatus("analyzing", "jobs.statusLoading");
  renderTranslationHistory();
  try {
    const jobs = profileId ? normalizeTranslationJobList(await invoke("list_translation_jobs", { profileId })) : [];
    const progressByJobId = new Map();
    for (const job of jobs.slice(0, TRANSLATION_HISTORY_LIMIT)) {
      try {
        const progress = normalizeK4JobProgressSummary(await invoke("get_translation_job_progress", { jobId: job.job_id }));
        progressByJobId.set(job.job_id, progress);
      } catch (err) {
        console.warn("Failed to load translation job progress:", err);
      }
    }
    translationJobHistory = jobs;
    translationJobHistoryProfileId = profileId;
    translationProgressByJobId = progressByJobId;
    setTranslationHistoryStatus(jobs.length ? "complete" : "idle", "jobs.statusCount", { count: jobs.length });
  } catch (err) {
    showTranslationHistoryError(err);
  } finally {
    translationHistoryLoading = false;
    renderTranslationHistory();
  }
  if (translationHistoryReloadQueued) {
    translationHistoryReloadQueued = false;
    await refreshTranslationHistory();
  }
}

/**
 * Opens the Game page for `profile` through the same path for every entry point, so a game
 * switch resets all per-game state. `analyzeCharacters` analyzes the game's characters instead
 * of reading the saved ones.
 */
export async function loadGameProfile(profile, { analyzeCharacters = false } = {}) {
  selectActiveGameProfile(profile);
  renderSetupChecklist();
  navigateTo("game");
  refreshCharacterMetadata(analyzeCharacters ? { refresh: true, profileId: profile.profile_id } : {})
    .catch(showCharacterMetadataError);
  // The game's status (shared with its card) needs its facts before the main action is known.
  await loadGameFacts(profile.profile_id);
  // Loads the backend operation list as well as the job and marker, so marker-based Verify/Remove work after a restart.
  await refreshK4StaticPipelineStatus();
  await reattachActiveK4Generation(profile.profile_id);
  await reattachTranslationInstall(profile.profile_id);
  ensureK4RunProgressPolling();
  window.addEventListener("beforeunload", stopK4RunProgressPolling);
  await refreshDashboard();
}

// Scrolls a Game page section into view and moves keyboard focus to its heading.
function showGameSection(selector) {
  const section = document.querySelector(selector);
  if (!section) return;
  section.scrollIntoView({ block: "start" });
  section.querySelector(".cc-section-heading h3")?.focus();
}

// "See how to fix": files an install left to fix are explained again with their recovery choices,
// and a job that needs attention shows its state in the job list. This follows the order in which
// gameCardState picks the error state.
function showGameProblem(profile) {
  const lastInstall = gameFactsByProfileId.get(profile.profile_id)?.lastInstall;
  if (installResultNeedsAttention(lastInstall)) void showInstallResultDialogue(lastInstall);
  else showGameSection("#game-jobs-section");
}

// Check again: the game's facts, marker and running translation, and the local AI's model gate
// when its last read failed.
async function refreshGameStatus(profileId) {
  await Promise.all([
    refreshGameCard(profileId),
    aiReadiness() === AI_FAILED ? refreshK4StaticPipelineStatus() : null,
  ]);
}

// Set up AI opens the Local AI Setup window for the model the gate names, as the wizard's AI
// step does; the gate is read again when that window reports it finished. Another AI is set up on
// the AI page.
async function openLocalAiSetup() {
  GAME_PAGE_FEEDBACK.clear();
  if (chosenEngine() !== ENGINE.LOCAL) {
    navigateTo("model");
    return;
  }
  try {
    await openRuntimeSetupWindow(k4PipelineStatus?.model_runtime_gate?.active_model?.model_id);
  } catch (err) {
    GAME_PAGE_FEEDBACK.show("wizard.ai.setupError", { reason: userFacingErrorMessage(err) });
  }
}

// Main and checklist actions that open a section, another window or the wizard instead of
// running a step.
async function runGamePageAction(action, profile) {
  if (action === "locate") await locateGameProfile(profile.profile_id);
  else if (action === "continue_setup") await setupWizard.continueSetup(profile);
  else if (action === "review_characters") showGameSection("#game-characters-section");
  else if (action === "setup_ai") await openLocalAiSetup();
  else if (action === "fix") showGameProblem(profile);
  else if (action === "refresh") await refreshGameStatus(profile.profile_id);
}

/** The Game page's main button: the open game's main action (dashboard.js k4PrimaryControl). */
export async function runGamePagePrimaryAction() {
  const profile = activeGameProfile;
  const control = k4PrimaryControl();
  if (!profile || !control || control.disabled) return;
  if (CARD_ACTIONS_RUN_ON_GAME_PAGE.includes(control.action)) await runK4PrimaryAction();
  else await runGamePageAction(control.action, profile);
}

/** A button of the Game page's setup checklist (data-setup-action) for the open game. */
export async function runSetupChecklistAction(action) {
  if (activeGameProfile) await runGamePageAction(action, activeGameProfile);
}

// Opens the game from its card, then finishes the card's action on the Game page. The game can
// change after its card was drawn, so the main button runs only when it still offers that action.
// A second press while the game opens, such as the second click of a double click, does nothing.
async function openGameFromCard(profile, action) {
  if (cardActionProfileId === profile.profile_id) return;
  cardActionProfileId = profile.profile_id;
  try {
    await loadGameProfile(profile);
    await runCardAction(profile, action);
  } finally {
    if (cardActionProfileId === profile.profile_id) cardActionProfileId = null;
  }
}

async function runCardAction(profile, action) {
  if (activeGameProfile?.profile_id !== profile.profile_id) return;
  if (CARD_ACTIONS_RUN_ON_GAME_PAGE.includes(action)) {
    const control = k4PrimaryControl();
    if (control?.action === action && !control.disabled) await runK4PrimaryAction();
    return;
  }
  if (action === "fix") await runGamePageAction(action, profile);
  else if (action === "rename") openGameRename();
}

// Analyze again checks the saved game where it is (its executable, or its folder), in the
// wizard's relink mode.
function reanalyseGameProfile(profile) {
  return setupWizard.relink(profile, profile.canonical_executable_path || profile.canonical_installation_path);
}

// The game's folder moved or changed: the user picks where it is now, and the wizard checks the
// saved game there and relinks it.
async function locateGameProfile(profileId) {
  if (locatingGame) return;
  locatingGame = true;
  clearGameLibraryError();
  let path;
  try {
    path = await invoke("select_game_directory");
  } catch (err) {
    showGameLibraryError(err);
    return;
  } finally {
    locatingGame = false;
  }
  const profile = gameLibraryProfiles.find((item) => item.profile_id === profileId);
  if (!path || !profile) return;
  await setupWizard.relink(profile, path);
}

// A cover error the user can act on is shown on its own; any other error is shown as the reason
// the cover could not change.
function showCoverError(feedback, err) {
  const known = knownErrorText(err);
  if (known && backendErrorCode(err)?.startsWith(COVER_ERROR_CODE_PREFIX)) feedback.show(known.key, known.params);
  else feedback.show("cover.errorGeneric", { reason: userFacingErrorMessage(err) });
}

/**
 * Changes the cover of `profileId` with `change` (covers.js chooseGameCover or resetGameCover)
 * while its card and Game page buttons wait; `feedback` is { show(key, params), clear() } of the
 * view the user pressed the button in.
 */
export async function changeGameCover(profileId, change, feedback) {
  feedback.clear();
  setProfileBusy(profileId, true);
  setGamePageBusy(true);
  try {
    await change(profileId);
  } catch (err) {
    showCoverError(feedback, err);
  } finally {
    setProfileBusy(profileId, false);
    setGamePageBusy(false);
  }
}

function gameIsTranslating(profileId) {
  const running = runningGeneration.status === GENERATION_KNOWN ? runningGeneration.generation : null;
  return running?.profile_id === profileId
    || (k4PatchOperationInFlight && activeGameProfile?.profile_id === profileId);
}

// Kotone's translation files stay in the game folder when their game leaves the library.
function translationLeftInGame(profileId) {
  return Boolean(installedPatchJobId(patchMarkerStatusByProfileId.get(profileId)))
    || installResultNeedsAttention(gameFactsByProfileId.get(profileId)?.lastInstall);
}

// Asks before a removal: "remove" or "cancel", and "uninstall" (remove the translation from the
// game first) when the game folder still holds Kotone's files.
async function askRemoveGame(profile) {
  const profileId = profile.profile_id;
  if (patchMarkerStatusByProfileId.get(profileId) === undefined) {
    await refreshPatchMarkerStatuses([profile]).catch((err) => console.warn("Failed to refresh game patch marker:", err));
  }
  const name = userFacingGameName(profile);
  if (!translationLeftInGame(profileId)) {
    return askKotone({
      message: t("kotone.confirmRemoveGame", { name }),
      choices: [
        { id: "remove", label: t("dialogue.removeGame"), tone: "danger" },
        { id: "cancel", label: t("dialogue.cancel"), cancel: true },
      ],
    });
  }
  return askKotone({
    message: t("kotone.confirmRemoveGameInstalled", { name }),
    choices: [
      { id: "uninstall", label: t("dialogue.removeTranslationAndGame"), tone: "primary" },
      { id: "remove", label: t("dialogue.removeGameOnly"), tone: "danger" },
      { id: "cancel", label: t("dialogue.cancel"), cancel: true },
    ],
  });
}

// Returns true when the game was removed.
async function deleteGameProfile(profile, feedback) {
  const profileId = profile.profile_id;
  feedback.clear();
  // The backend refuses both as well; asking first would only end in that refusal.
  const refuseWhileBusy = () => {
    if (gameIsTranslating(profileId)) feedback.show("gameCard.reason.removeWhileTranslating");
    else if (activeTranslationInstall?.profile_id === profileId) feedback.show("gameCard.reason.removeWhileInstalling");
    else return false;
    return true;
  };
  if (refuseWhileBusy()) return false;
  const name = userFacingGameName(profile);
  const answer = await askRemoveGame(profile);
  // A library refresh can drop the game while the question is open.
  const savedProfile = () => gameLibraryProfiles.find((item) => item.profile_id === profileId);
  if ((answer !== "remove" && answer !== "uninstall") || !savedProfile() || refuseWhileBusy()) return false;
  if (answer === "uninstall") {
    const removal = await runTranslationInstall("uninstall", { confirm: false, profile: savedProfile() });
    // The game stays in the library unless its translation came out; the result says why.
    if (removal?.code !== REMOVE_DONE_CODE || !savedProfile() || refuseWhileBusy()) return false;
  }
  // A relink or rename can save the game again while the question is open, so the revision is
  // the one stored now.
  const current = savedProfile();
  setProfileBusy(profileId, true);
  setGamePageBusy(true);
  try {
    await invokeProfileCommand("delete_game_profile", {
      request: {
        profileId,
        expectedRevision: current.revision,
      },
    }, (value) => {
      if (!isRecord(value)) throw new Error("Backend delete payload is invalid");
      return value;
    });
    removeGameProfile(profileId);
    // Focus on the removed card's menu goes with the card; it moves to the page title instead.
    restoreFocus(document.activeElement);
    showToast(t("toast.gameRemoved", { name }));
    return true;
  } catch (err) {
    feedback.show("game.removeError", { reason: userFacingErrorMessage(err) });
    return false;
  } finally {
    setProfileBusy(profileId, false);
    setGamePageBusy(false);
  }
}

/** Library card buttons and menu items, for the game `profileId`. */
export function handleGameProfileAction(action, profileId) {
  const profile = gameLibraryProfiles.find((item) => item.profile_id === profileId);
  if (!profile) return;
  if (action === "refresh") void refreshGameStatus(profileId);
  else if (action === "locate") void locateGameProfile(profileId);
  else if (action === "continue_setup") void setupWizard.continueSetup(profile);
  else if (action === "cover-choose") void changeGameCover(profileId, chooseGameCover, LIBRARY_FEEDBACK);
  else if (action === "cover-reset") void changeGameCover(profileId, resetGameCover, LIBRARY_FEEDBACK);
  else if (action === "remove") void deleteGameProfile(profile, LIBRARY_FEEDBACK);
  else void openGameFromCard(profile, action);
}

/** Game page header buttons, for the open game. */
export async function handleGamePageAction(action) {
  const profile = activeGameProfile;
  if (!profile) return;
  if (action === "rename") openGameRename();
  else if (action === "rename-cancel") closeGameRename({ restoreFocus: true });
  else if (action === "rename-save") await renameOpenGame();
  else if (action === "cover-choose") await changeGameCover(profile.profile_id, chooseGameCover, GAME_PAGE_FEEDBACK);
  else if (action === "cover-reset") await changeGameCover(profile.profile_id, resetGameCover, GAME_PAGE_FEEDBACK);
  else if (action === "reanalyze") await reanalyseGameProfile(profile);
  else if (action === "uninstall") await runTranslationInstall("uninstall");
  else if (action === "remove" && await deleteGameProfile(profile, GAME_PAGE_FEEDBACK)) navigateTo("library");
}

async function renameOpenGame() {
  const profile = activeGameProfile;
  const input = document.querySelector("#game-rename-input");
  if (!profile || !input || gameRenameInFlight) return;
  const displayName = input.value.trim();
  if (!displayName) {
    showGameRenameError("game.renameEmpty");
    return;
  }
  gameRenameInFlight = true;
  setGamePageBusy(true);
  setProfileBusy(profile.profile_id, true);
  let renamed = false;
  try {
    const mutation = await invokeProfileCommand("update_game_profile", {
      request: {
        profileId: profile.profile_id,
        expectedRevision: profile.revision,
        displayName,
        // update_game_profile clears a field it is not sent, so the current values go back unchanged.
        sourceLanguageOverride: profile.source_language_override,
        userNotes: profile.user_notes,
      },
    }, normalizeProfileMutation);
    upsertGameProfile(mutation.profile);
    renamed = true;
  } catch (err) {
    if (backendErrorCode(err) === "PROFILE_STALE") {
      // The reload gives the open game its current revision, so Save works on the next press.
      await refreshGameLibrary();
      showGameRenameError("game.renameStale");
    } else {
      showGameRenameError("game.renameError", { reason: userFacingErrorMessage(err) });
    }
  } finally {
    gameRenameInFlight = false;
    setGamePageBusy(false);
    setProfileBusy(profile.profile_id, false);
  }
  // The rename button is enabled again only now, so focus can return to it.
  if (renamed && activeGameProfile?.profile_id === profile.profile_id) closeGameRename({ restoreFocus: true });
}

export async function reattachRunningTranslationOnStartup() {
  // A translation counts from the moment it is requested, while the local AI still starts.
  const generation = await loadActiveK4Generation({ includeStarting: true });
  if (!generation) return;
  await refreshGameLibrary();
  const profile = gameLibraryProfiles.find((item) => item.profile_id === generation.profile_id);
  if (!profile) {
    showGameLibraryNotice("library.runningGameMissing", { name: generation.game_name });
    return;
  }
  await loadGameProfile(profile);
}
