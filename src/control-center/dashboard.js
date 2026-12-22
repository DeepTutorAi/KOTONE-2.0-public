// Game page translation sections: the progress view with its controls, the setup checklist, the
// developer-only patch steps and run details, and the correction form state that the same render
// pass updates.

import { clearTranslatedText, messageText, setMessageText, setTranslatedText, t } from "../i18n.js";
import {
  buildK4StaticPatchOperationControls,
  isRecord,
  k4CanPlayFromMarkerStatus,
  optionalString,
  withComputeBackendLabel,
} from "../control-center-profile-validation.js";
import { labelFor, selectedTargetLanguage, setText, userFacingGameName } from "./dom.js";
import {
  activeGameProfile,
  activeTranslationInstall,
  assignK4RunState,
  characterMetadataProfileId,
  characterMetadataRows,
  gameFactsByProfileId,
  installWatch,
  k4ActiveJob,
  k4ArtifactReady,
  k4GameLaunchInFlight,
  k4LastGenerationResult,
  k4LastOperationResult,
  k4PatchOperationInFlight,
  k4PipelineStatus,
  k4RunState,
  manualCorrectionSaveInFlight,
  patchMarkerStatusByProfileId,
  runningGeneration,
} from "./state.js";
import { loadDashboardModelRuntimeStatus } from "./model-catalog.js";
import { hasLoadedRuntimeModel, plainModelName } from "./ai-view.js";
import {
  GAME_CARD_ACTION_LABEL_KEYS,
  GENERATION_KNOWN,
  installedPatchJobId,
  installResultNeedsAttention,
} from "./game-card-state.js";
import { aiReadiness, gameStatusFor } from "./game-status.js";
import { engineStartBlocker } from "./engine-view.js";
import { relinkBlockedReasonKey, setupChecklistItems, translationProgressView } from "./translation-view.js";
import { renderKotoneCompanion } from "./kotone-companion.js";
import { redrawKeepingFocus } from "./kotone-dialogue.js";
import { announce } from "./live-announcer.js";
import { RELINK_REASON_ID, setGameRelinkBlocked } from "./game-page.js";

const PRIMARY_REASON_ID = "k4-primary-reason";
const TRANSLATION_HEADING_SELECTOR = "#translation-title";
let dashboardRefreshInFlight = false;
// The local model's runtime status from the last refresh, for the checklist's AI item.
let modelRuntimeStatus = null;
// The checklist is rebuilt only when it changes, so keyboard focus on its buttons survives.
let shownChecklist = "";
// The add-game wizard also shows the open game's translation; the entry module registers its
// redraw, which runs after every redraw of the Game page's progress view.
let redrawOtherTranslationViews;

export function setOtherTranslationViewsRedraw(redraw) {
  redrawOtherTranslationViews = redraw;
}

export function analyzedCharacterCount() {
  if (characterMetadataProfileId !== activeGameProfile?.profile_id) return 0;
  return characterMetadataRows.length;
}

function k4RunLog(message) {
  if (!message) return;
  k4RunState.log = [message, ...k4RunState.log.filter((entry) => entry !== message)].slice(0, 6);
}

export function setK4RunState(patch = {}, message = "") {
  assignK4RunState({ ...k4RunState, ...patch });
  k4RunLog(message);
  renderK4RunPanel();
}

// The backend runs one translation at a time, so another game's run blocks starting this one.
// Returns the name of that other game, or null.
function k4OtherGameTranslating() {
  const running = runningGeneration.status === GENERATION_KNOWN ? runningGeneration.generation : null;
  if (!running || !activeGameProfile?.profile_id || running.profile_id === activeGameProfile.profile_id) return null;
  return running.game_name;
}

function k4GenerationStartBlocker() {
  const otherGame = k4OtherGameTranslating();
  if (otherGame) return t("gameCard.reason.oneAtATime", { name: otherGame });
  return engineStartBlocker(k4PipelineStatus?.translation_engine, k4PipelineStatus?.model_runtime_gate);
}

function k4GenerationControlForBuild() {
  const gateStatus = optionalString(k4PipelineStatus?.model_runtime_gate?.status);
  const blocker = !activeGameProfile?.profile_id
    ? t("progress.reason.noGame")
    : k4GenerationStartBlocker();
  return {
    operation: "build",
    label: "Prepare Translation",
    command_name: "generate_k4_static_patch_artifact",
    requires_confirmation: false,
    disabled: Boolean(blocker),
    blocker,
    backend_status: gateStatus || "not_checked",
    ui_action: "generate_static_patch_artifact",
    blocker_code: blocker ? "generation_blocked" : null,
  };
}

function k4OperationControls() {
  const controls = buildK4StaticPatchOperationControls(
    Array.isArray(k4PipelineStatus?.operations) ? k4PipelineStatus.operations : [],
    k4OperationContext(),
  );
  if (!controls.some((control) => control.operation === "build")) {
    return [k4GenerationControlForBuild(), ...controls];
  }
  const startBlocker = k4GenerationStartBlocker();
  return controls.map((control) => (
    control.operation === "build" && !control.disabled && startBlocker
      ? { ...control, disabled: true, blocker: startBlocker }
      : control
  ));
}

export function k4ControlFor(operation) {
  return k4OperationControls().find((control) => control.operation === operation) || null;
}

function activePatchMarkerStatus() {
  if (!activeGameProfile?.profile_id) return null;
  return patchMarkerStatusByProfileId.get(activeGameProfile.profile_id) || null;
}

export function k4CanPlayPatchedGame() {
  return k4CanPlayFromMarkerStatus(activePatchMarkerStatus(), {
    targetLanguage: selectedTargetLanguage(),
    jobId: k4ActiveJob?.job_id || null,
  });
}

export function k4CurrentJobId() {
  return k4RunState.progressJobId || k4ActiveJob?.job_id || "";
}

// True while this window's own start or resume request is running.
function k4GenerationInFlight() {
  return k4PatchOperationInFlight && k4RunState.lastCommand?.operation === "build";
}

/**
 * The open game's status (gameStatusFor). This window's own translation run counts as running
 * before the backend's running-translation check reports it, so its controls show at once.
 */
export function activeGameStatus() {
  const profile = activeGameProfile;
  if (!k4GenerationInFlight()) return gameStatusFor(profile);
  const preview = isRecord(k4RunState.countsPreview) ? k4RunState.countsPreview : {};
  return gameStatusFor(profile, {
    generation: {
      status: GENERATION_KNOWN,
      generation: {
        profile_id: profile.profile_id,
        job_id: k4RunState.liveJobId,
        game_name: userFacingGameName(profile),
        completed: Number(preview.completed || 0),
        total: Number(preview.total || 0),
        status: "running",
      },
    },
  });
}

// What the progress view says about the translation run: the phase and the backend's counts.
// Lines that did not pass come from the latest progress event of the open game, else its saved
// progress.
function k4RunView(profileId) {
  const running = runningGeneration.status === GENERATION_KNOWN ? runningGeneration.generation : null;
  const progress = gameFactsByProfileId.get(profileId)?.progress;
  const preview = isRecord(k4RunState.countsPreview) ? k4RunState.countsPreview : null;
  const counts = running?.profile_id === profileId
    ? running
    : k4GenerationInFlight() && preview ? preview : progress || {};
  return {
    phase: k4RunState.phase,
    notice: k4RunState.notice,
    completed: counts.completed,
    total: counts.total,
    failed: Number(preview?.failed ?? progress?.failed ?? 0),
  };
}

/**
 * The open game's main action: the action of its status (gameCardState) with whether it can be
 * pressed now and, when it cannot, the text key of the reason. Pause waits until the run reports
 * its job. Returns null without an open game.
 */
export function k4PrimaryControl() {
  const profile = activeGameProfile;
  if (!profile) return null;
  const status = activeGameStatus();
  if (status.action === "pause") {
    const waiting = !k4RunState.liveJobId;
    return { action: "pause", disabled: waiting, reasonKey: waiting ? "progress.reason.pauseNotReady" : null, reasonParams: {} };
  }
  const busy = k4PatchOperationInFlight || k4GameLaunchInFlight || installWatch?.profileId === profile.profile_id;
  return {
    action: status.action,
    disabled: busy || Boolean(status.disabledReasonKey),
    reasonKey: status.disabledReasonKey,
    reasonParams: status.disabledReasonParams,
  };
}

// Why Analyze again and Locate game wait for the open game, or null. This window's own install,
// or a patch step that is not a translation start, changes the game's files too.
function activeRelinkBlockedKey(status) {
  const filesChanging = (k4PatchOperationInFlight && !k4GenerationInFlight())
    || installWatch?.profileId === activeGameProfile?.profile_id;
  return relinkBlockedReasonKey(status, { filesChanging });
}

/**
 * Draws the button that translates the lines of a finished translation that did not pass once
 * more. It shows only while nothing is installed, because a translation reads the game's own files.
 */
export function renderTranslateRestButton(button, status) {
  if (!button) return;
  const shown = status?.state === "translated" && status.untranslated > 0;
  button.classList.toggle("hidden", !shown);
  button.disabled = !shown || k4PatchOperationInFlight || Boolean(k4GenerationStartBlocker());
  if (shown) setTranslatedText(button, "run.translateRest", { count: status.untranslated });
}

/** The open game's translation progress view (translation-view.js translationProgressView). */
export function activeTranslationProgressView(status = activeGameStatus()) {
  const profileId = activeGameProfile.profile_id;
  return translationProgressView({
    status,
    run: k4RunView(profileId),
    install: installWatch?.profileId === profileId ? installWatch : null,
    lastInstall: gameFactsByProfileId.get(profileId)?.lastInstall,
    failed: Boolean(k4RunState.lastError),
  });
}

// Shows the text of `key` in `element`, or hides it when `key` is null.
function showKeyText(element, key, params = {}) {
  if (!element) return;
  if (key) {
    setTranslatedText(element, key, params);
  } else {
    clearTranslatedText(element);
    element.textContent = "";
  }
  element.classList.toggle("hidden", !key);
}

function renderInstallSteps(list, rows) {
  list.classList.toggle("hidden", !rows);
  list.replaceChildren(...(rows || []).map((row) => {
    const entry = document.createElement("li");
    entry.className = "cc-install-step";
    entry.dataset.status = row.status;
    if (row.status === "running") entry.setAttribute("aria-current", "step");
    const label = document.createElement("span");
    setTranslatedText(label, row.labelKey);
    const status = document.createElement("span");
    status.className = "cc-install-step-status";
    setTranslatedText(status, row.statusKey);
    entry.append(label, status);
    return entry;
  }));
}

/**
 * Draws a translation progress view (translation-view.js translationProgressView) into its parts:
 * { companion, headline, bar, barFill, percent, phase, announcer, steps, note, trayNote }. A
 * missing part is skipped. The bar is a progressbar whose value is the backend's percent; without
 * one it is indeterminate and its text is the plain phase. The announcer speaks the phase, or the
 * headline when there is none, for the game `announceScope` (live-announcer.js).
 */
export function renderTranslationProgress(parts, view, announceScope = null) {
  const { companion, headline, bar, barFill, percent, phase, announcer, steps, note, trayNote } = parts;
  if (companion) {
    companion.classList.toggle("hidden", !view.pose);
    if (view.pose) renderKotoneCompanion(companion, { pose: view.pose, messageKey: view.kotoneKey });
  }
  if (headline) {
    headline.dataset.tone = view.tone;
    setTranslatedText(headline, view.headlineKey, view.headlineParams);
  }
  showKeyText(phase, view.phaseKey, view.phaseParams);
  // The phase, or the headline when there is none, is both the bar's text and what is spoken.
  const statusKey = view.phaseKey || view.headlineKey;
  const statusText = t(statusKey, view.phaseKey ? view.phaseParams : view.headlineParams);
  announce(announcer, { key: statusKey, text: statusText, scope: announceScope });
  const value = view.bar ? view.bar.percent : null;
  if (bar) {
    bar.classList.toggle("hidden", !view.bar);
    bar.classList.toggle("cc-progress-shell--indeterminate", Boolean(view.bar) && value === null);
    bar.classList.toggle("cc-progress-shell--running", Boolean(view.bar) && view.running);
    if (value === null) bar.removeAttribute("aria-valuenow");
    else bar.setAttribute("aria-valuenow", String(value));
    bar.setAttribute("aria-valuetext", statusText);
  }
  if (barFill) barFill.style.width = value === null ? "" : `${value}%`;
  if (percent) {
    percent.textContent = value === null ? "" : `${value}%`;
    percent.classList.toggle("hidden", value === null);
  }
  if (steps) renderInstallSteps(steps, view.steps);
  showKeyText(note, view.noteKey, view.noteParams);
  trayNote?.classList.toggle("hidden", !view.trayNote);
}

const GAME_PROGRESS_PARTS = {
  companion: "#translation-companion",
  headline: "#k4-run-state",
  bar: "#k4-run-progress-shell",
  barFill: "#k4-run-progress",
  percent: "#k4-run-progress-label",
  phase: "#k4-run-step",
  announcer: "#k4-run-announcer",
  steps: "#install-steps",
  note: "#install-result-note",
  trayNote: "#translation-tray-note",
};

function setK4Button(selector, disabled) {
  const button = document.querySelector(selector);
  if (button) button.disabled = Boolean(disabled);
}

function setK4ButtonHidden(selector, hidden) {
  document.querySelector(selector)?.classList.toggle("hidden", Boolean(hidden));
}

// The reason shows as text beside the button, because a disabled button cannot take focus to
// show its hint.
function renderK4PrimaryReason(button, control) {
  const reason = document.querySelector(`#${PRIMARY_REASON_ID}`);
  if (!reason) return;
  const key = control?.disabled ? control.reasonKey : null;
  showKeyText(reason, key, control?.reasonParams);
  if (key) button?.setAttribute("aria-describedby", PRIMARY_REASON_ID);
  else button?.removeAttribute("aria-describedby");
}

function renderK4PrimaryButton() {
  const button = document.querySelector("#btn-k4-primary");
  const control = k4PrimaryControl();
  // "open" belongs to the card; on the Game page there is nothing to open while checking or
  // installing, so the button hides and the progress view says what is happening.
  const shown = Boolean(control) && control.action !== "open";
  if (button) {
    button.classList.toggle("hidden", !shown);
    button.disabled = !shown || control.disabled;
    if (shown) {
      button.dataset.action = control.action;
      setTranslatedText(button, GAME_CARD_ACTION_LABEL_KEYS[control.action]);
    }
  }
  renderK4PrimaryReason(button, shown ? control : null);
}

function k4RunCountsText() {
  if (isRecord(k4RunState.countsPreview)) {
    const preview = k4RunState.countsPreview;
    return `Accepted ${Number(preview.accepted || 0)} / Failed ${Number(preview.failed || 0)} / Review ${Number(preview.review || 0)} of ${Number(preview.total || 0)}`;
  }
  if (!k4LastGenerationResult) return "—";
  return `Accepted ${k4LastGenerationResult.accepted_unit_count} of ${k4LastGenerationResult.requested_unit_count}`;
}

// The developer-mode patch steps and the run's technical details.
function renderK4DeveloperDetails() {
  setText("#k4-run-detail", k4RunState.step);
  setText("#k4-run-checkpoint", k4RunState.checkpoint);
  setText("#k4-run-counts", k4RunCountsText());
  const log = document.querySelector("#k4-run-log");
  if (log) {
    log.replaceChildren(...k4RunState.log.map((entry) => {
      const item = document.createElement("li");
      item.textContent = entry;
      item.dataset.level = k4RunState.lastError && entry.includes(messageText(k4RunState.lastError)) ? "blocking" : "informational";
      return item;
    }));
  }
  const inFlight = k4PatchOperationInFlight;
  for (const [selector, operation] of [
    ["#btn-k4-dry-run", "dry_run"],
    ["#btn-k4-apply", "apply"],
    ["#btn-k4-verify", "verify"],
    ["#btn-k4-remove", "remove"],
  ]) {
    const control = k4ControlFor(operation);
    const button = document.querySelector(selector);
    if (!button) continue;
    button.disabled = inFlight || !control || control.disabled;
    button.title = control ? (control.blocker || "") : "The backend did not list this operation.";
  }
}

export function renderK4RunPanel() {
  if (!document.querySelector("#k4-run-state")) return;
  const profile = activeGameProfile;
  if (!profile) return;
  // A pressed run button can hide or turn disabled in this redraw; focus then moves to the
  // section heading instead of the page body.
  redrawKeepingFocus(() => drawK4RunPanel(profile), TRANSLATION_HEADING_SELECTOR);
}

/** Shows the open game's run error (k4RunState.lastError, a message) in `element`, or hides it. */
export function showRunError(element) {
  if (!element) return;
  const error = k4RunState.lastError;
  if (error) {
    setMessageText(element, error);
  } else {
    clearTranslatedText(element);
    element.textContent = "";
  }
  element.classList.toggle("hidden", !error);
}

function drawK4RunPanel(profile) {
  const status = activeGameStatus();
  const facts = gameFactsByProfileId.get(profile.profile_id);
  const parts = Object.fromEntries(Object.entries(GAME_PROGRESS_PARTS).map(([name, selector]) => [name, document.querySelector(selector)]));
  renderTranslationProgress(parts, activeTranslationProgressView(status), profile.profile_id);

  showRunError(document.querySelector("#status-last-error"));

  renderK4PrimaryButton();
  renderTranslateRestButton(document.querySelector("#btn-translate-rest"), status);

  // Removal is offered while Kotone's files are in the game, or after a run left them to fix.
  const patchInGame = Boolean(installedPatchJobId(activePatchMarkerStatus()))
    || installResultNeedsAttention(facts?.lastInstall);
  setK4ButtonHidden("#btn-game-uninstall", !patchInGame || status.state === "installing" || status.action === "uninstall");
  // The backend refuses a removal during this game's translation or any other install.
  setK4Button(
    "#btn-game-uninstall",
    k4PatchOperationInFlight || status.state === "translating" || Boolean(activeTranslationInstall)
      || installWatch?.profileId === profile.profile_id,
  );
  setGameRelinkBlocked(activeRelinkBlockedKey(status));

  renderK4DeveloperDetails();
  redrawOtherTranslationViews();
}

/** The local model's plain name, as the AI page shows it, and whether its runtime is running now. */
export function aiModelSummary() {
  const model = k4PipelineStatus?.model_runtime_gate?.active_model;
  return {
    name: plainModelName(model) || model?.model_id || "",
    running: hasLoadedRuntimeModel(modelRuntimeStatus),
  };
}

/**
 * Draws a setup checklist (translation-view.js setupChecklistItems) into `list`. An item that
 * needs the user has a button whose data-setup-action names its action. `waiting` maps an
 * action that cannot run now to the id of the visible text that says why.
 */
export function renderSetupChecklistInto(list, items, { waiting = {} } = {}) {
  list.replaceChildren(...items.map((entry) => {
    const row = document.createElement("li");
    row.className = "cc-setup-item";
    row.dataset.item = entry.id;
    row.dataset.state = entry.state;
    const mark = document.createElement("span");
    mark.className = "cc-setup-mark";
    setTranslatedText(mark, entry.stateKey);
    const body = document.createElement("div");
    body.className = "cc-setup-body";
    const label = document.createElement("strong");
    setTranslatedText(label, entry.labelKey);
    const value = document.createElement("span");
    value.className = "cc-setup-value";
    setTranslatedText(value, entry.valueKey, entry.valueParams);
    body.append(label, value);
    row.append(mark, body);
    if (entry.action) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "cc-btn cc-btn-secondary cc-setup-action";
      button.dataset.setupAction = entry.action;
      setTranslatedText(button, GAME_CARD_ACTION_LABEL_KEYS[entry.action]);
      if (waiting[entry.action]) {
        button.disabled = true;
        button.setAttribute("aria-describedby", waiting[entry.action]);
      }
      row.appendChild(button);
    }
    return row;
  }));
}

/**
 * Redraws the Game page's checklist, progress view and correction form for the open game. The
 * checklist is rebuilt only when it changed, or always with `redraw` (after a language switch).
 */
export function renderSetupChecklist({ redraw = false } = {}) {
  const profile = activeGameProfile;
  const list = document.querySelector("#game-setup-checklist");
  if (profile && list) {
    const status = activeGameStatus();
    const items = setupChecklistItems({
      profile,
      status,
      facts: gameFactsByProfileId.get(profile.profile_id),
      marker: patchMarkerStatusByProfileId.get(profile.profile_id),
      ai: aiReadiness(),
      aiModel: aiModelSummary(),
      engine: k4PipelineStatus?.translation_engine,
    });
    // Locate game waits while the game translates or its files change, as Analyze again does.
    const waiting = activeRelinkBlockedKey(status) ? { locate: RELINK_REASON_ID } : {};
    const shown = JSON.stringify({ items, waiting });
    if (redraw || shown !== shownChecklist) {
      renderSetupChecklistInto(list, items, { waiting });
      shownChecklist = shown;
    }
  }
  renderK4RunPanel();
  renderManualCorrectionForm();
}

export function k4GateRuntimeText(runtimeStatus) {
  const states = `${labelFor(runtimeStatus.loaded_state)} / ${labelFor(runtimeStatus.running_state)} / ${labelFor(runtimeStatus.health_state)}`;
  return withComputeBackendLabel(
    states,
    hasLoadedRuntimeModel(runtimeStatus) ? runtimeStatus.compute_backend : null,
  );
}

/** Reads whether the local AI runtime is running now and redraws the checklist. */
export async function refreshDashboard() {
  if (dashboardRefreshInFlight) return;
  dashboardRefreshInFlight = true;
  try {
    modelRuntimeStatus = await loadDashboardModelRuntimeStatus();
    renderSetupChecklist();
  } finally {
    dashboardRefreshInFlight = false;
  }
}

function k4LastOperationState() {
  if (!k4LastOperationResult) return null;
  return {
    operation: k4LastOperationResult.operation,
    status: k4LastOperationResult.status,
  };
}

function k4OperationContext() {
  return {
    active_profile_id: activeGameProfile?.profile_id || null,
    job_id: k4ActiveJob?.job_id || null,
    artifact_ready: k4ArtifactReady,
    last_operation: k4LastOperationState(),
    operation_in_flight: k4PatchOperationInFlight,
    marker_status: activePatchMarkerStatus(),
  };
}

export function renderManualCorrectionForm() {
  const button = document.querySelector("#btn-save-correction");
  if (!button) return;
  button.disabled = !activeGameProfile || manualCorrectionSaveInFlight;
  const hint = document.querySelector("#correction-hint");
  if (!hint) return;
  if (activeGameProfile) setTranslatedText(hint, "correction.hint", { name: userFacingGameName(activeGameProfile) });
  else setTranslatedText(hint, "correction.hintNoGame");
}
