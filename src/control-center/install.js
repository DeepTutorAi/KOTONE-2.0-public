// One-press install, update and removal of a finished translation. The backend runs every step
// and keeps running when this window closes; this module asks once, follows the step events,
// shows the result, and offers the recovery choices that apply after a failure.

import { t } from "../i18n.js";
import { userFacingErrorText } from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { selectedTargetLanguage, setText, userFacingGameName } from "./dom.js";
import {
  activeGameProfile,
  activeTranslationInstall,
  assignInstallWatch,
  gameFactsByProfileId,
  gameLibraryProfiles,
  installWatch,
} from "./state.js";
import { renderSetupChecklist } from "./dashboard.js";
import {
  refreshGameCard,
  refreshTranslationInstallActivity,
  renderGameLibrary,
  showTranslationInstallActivity,
} from "./library.js";
import { refreshK4StaticPipelineStatus } from "./k4-pipeline.js";
import { gameStatusFor } from "./game-status.js";
import { developerModeEnabled } from "./navigation.js";
import { askKotone } from "./kotone-dialogue.js";
import { showToast } from "./toast.js";
import {
  attachedInstallStatuses,
  installResultView,
  normalizeInstallProgressEvent,
  normalizeInstallResult,
} from "./translation-view.js";

// The one question asked before a run, by mode: what changes in the game folder.
const CONFIRMATIONS = {
  install: { messageKey: "kotone.confirmInstall", choiceKey: "dialogue.install", tone: "primary" },
  update: { messageKey: "kotone.confirmUpdate", choiceKey: "dialogue.update", tone: "primary" },
  uninstall: { messageKey: "kotone.confirmUninstall", choiceKey: "run.uninstall", tone: "danger" },
};
const SUCCESS_TOAST_KEYS = {
  install: "toast.installDone",
  update: "toast.updateDone",
  uninstall: "toast.removeDone",
};
const RESULT_CHOICES = {
  retry: { labelKey: "run.retry", tone: "primary" },
  remove: { labelKey: "run.uninstall", tone: "danger" },
  details: { labelKey: "dialogue.showDetails", tone: "secondary" },
  close: { labelKey: "dialogue.close", cancel: true },
};

// Games whose run this window started and still waits for; that call shows the result.
const pendingRuns = new Set();

function gameName(profileId) {
  const profile = gameLibraryProfiles.find((item) => item.profile_id === profileId);
  return profile ? userFacingGameName(profile) : profileId;
}

function stopWatching(profileId) {
  if (installWatch?.profileId === profileId) assignInstallWatch(null);
}

function renderInstallViews() {
  renderGameLibrary();
  renderSetupChecklist();
}

/**
 * Installs ("install"), updates ("update") or removes ("uninstall") the translation of `profile`
 * (the open game unless another saved game is given) through the backend's one-press command,
 * after one confirmation unless `confirm` is false (a choice the user just made in another
 * question). Returns the result, or null when nothing ran.
 */
export async function runTranslationInstall(mode, { confirm = true, profile = activeGameProfile } = {}) {
  if (!profile || pendingRuns.has(profile.profile_id)) return null;
  const profileId = profile.profile_id;
  if (confirm) {
    const confirmation = CONFIRMATIONS[mode];
    const question = t(confirmation.messageKey, { name: userFacingGameName(profile) });
    const { untranslated } = gameStatusFor(profile);
    const answer = await askKotone({
      message: untranslated > 0 && mode !== "uninstall"
        ? `${t("kotone.untranslatedLines", { count: untranslated })} ${question}`
        : question,
      choices: [
        { id: "confirm", label: t(confirmation.choiceKey), tone: confirmation.tone },
        { id: "cancel", label: t("dialogue.cancel"), cancel: true },
      ],
    });
    // Another game can open, or a run can start, while the question is open.
    if (answer !== "confirm" || activeGameProfile?.profile_id !== profileId || pendingRuns.has(profileId)) return null;
  }
  pendingRuns.add(profileId);
  assignInstallWatch({ profileId, mode, statuses: {} });
  renderInstallViews();
  let result;
  try {
    result = normalizeInstallResult(await invoke("run_k4_translation_install", {
      profileId,
      mode,
      targetLanguage: selectedTargetLanguage(),
    }));
  } catch (err) {
    // The command failed without a result; what the backend still runs is read again.
    pendingRuns.delete(profileId);
    stopWatching(profileId);
    renderInstallViews();
    void refreshTranslationInstallActivity();
    void refreshGameCard(profileId);
    const answer = await askKotone({
      message: `${t("kotone.installFailed")} ${userFacingErrorText(err)}`,
      choices: [
        { id: "retry", label: t("run.retry"), tone: "primary" },
        { id: "close", label: t("dialogue.close"), cancel: true },
      ],
    });
    return answer === "retry" && activeGameProfile?.profile_id === profileId
      ? runTranslationInstall(mode, { confirm: false })
      : null;
  }
  pendingRuns.delete(profileId);
  await settleInstallResult(result);
  await presentInstallResult(result);
  return result;
}

// Records a finished run and reads the game's facts, patch marker and run status again.
async function settleInstallResult(result) {
  const profileId = result.profile_id;
  const started = result.succeeded || result.failed_step !== null;
  const facts = gameFactsByProfileId.get(profileId);
  // The backend stores only a run that started as the game's latest result.
  if (started && facts?.status === "loaded") gameFactsByProfileId.set(profileId, { ...facts, lastInstall: result });
  if (activeTranslationInstall?.profile_id === profileId) showTranslationInstallActivity(null);
  stopWatching(profileId);
  renderInstallViews();
  await refreshGameCard(profileId);
  if (activeGameProfile?.profile_id === profileId) await refreshK4StaticPipelineStatus();
}

// Success is a toast; a refusal or failure opens the dialogue box for the open game, or a toast
// that names the game when the user has moved on.
async function presentInstallResult(result) {
  if (result.succeeded) {
    showToast(t(SUCCESS_TOAST_KEYS[result.mode], { name: gameName(result.profile_id) }));
  } else if (activeGameProfile?.profile_id === result.profile_id) {
    await showInstallResultDialogue(result);
  } else {
    showToast(t("toast.installProblem", { name: gameName(result.profile_id) }));
  }
}

/**
 * Explains a refused or failed run in the dialogue box and runs the recovery the user picks:
 * Try again, Remove translation from game, Show details (developer mode) or Close. A result
 * that offers nothing but Close is explained in a toast instead, since there is nothing to ask;
 * the game's main button already offers what it needs next.
 */
export async function showInstallResultDialogue(result) {
  const view = installResultView(result, { developerMode: developerModeEnabled() });
  if (view.choices.length === 1) {
    showToast(t(view.messageKey));
    return;
  }
  const answer = await askKotone({
    message: `${t(view.kotoneKey)} ${t(view.messageKey)}`,
    choices: view.choices.map((id) => ({ id, label: t(RESULT_CHOICES[id].labelKey), tone: RESULT_CHOICES[id].tone, cancel: RESULT_CHOICES[id].cancel })),
  });
  // A choice acts on the game it explains, only while that game is still open.
  if (activeGameProfile?.profile_id !== result.profile_id) return;
  if (answer === "retry") await runTranslationInstall(view.retryMode, { confirm: false });
  else if (answer === "remove") await runTranslationInstall("uninstall", { confirm: false });
  else if (answer === "details") showInstallDetails(result);
}

// Developer mode: the result's code, steps and technical detail in the run's technical details.
function showInstallDetails(result) {
  setText("#install-detail", [
    result.code,
    `mode ${result.mode}`,
    `failed step ${result.failed_step || "none"}`,
    `game folder ${result.game_folder}`,
    `job ${result.job_id || "none"}`,
    result.detail,
  ].filter(Boolean).join(" · "));
  const details = document.querySelector("#k4-technical-details");
  if (!details) return;
  details.open = true;
  details.scrollIntoView({ block: "nearest" });
  details.querySelector("summary")?.focus();
}

/** Follows one k4-translation-install-progress event, for any game. */
export function handleInstallProgress(payload) {
  let event;
  try {
    event = normalizeInstallProgressEvent(payload);
  } catch (err) {
    console.warn("[Kotone] An install progress event could not be read:", err);
    return;
  }
  showTranslationInstallActivity({
    profile_id: event.profile_id,
    game_name: gameName(event.profile_id),
    mode: event.mode,
    step: event.step,
  });
  const watched = installWatch?.profileId === event.profile_id && installWatch.mode === event.mode
    ? installWatch
    : { profileId: event.profile_id, mode: event.mode, statuses: attachedInstallStatuses(event.mode, event.step) };
  assignInstallWatch({ ...watched, statuses: { ...watched.statuses, [event.step]: event.status } });
  renderInstallViews();
}

/**
 * Follows a k4-translation-install-finished event. The call that started a run in this window
 * shows its own result; a run this window attached to is shown here.
 */
export async function handleInstallFinished(payload) {
  let result;
  try {
    result = normalizeInstallResult(payload);
  } catch (err) {
    console.warn("[Kotone] An install result could not be read:", err);
    return;
  }
  if (pendingRuns.has(result.profile_id)) {
    if (activeTranslationInstall?.profile_id === result.profile_id) showTranslationInstallActivity(null);
    return;
  }
  // A run this window followed, or knew was running from the status read, is reported here even
  // when it finished before any further step event.
  const watched = installWatch?.profileId === result.profile_id
    || activeTranslationInstall?.profile_id === result.profile_id;
  await settleInstallResult(result);
  if (watched) await presentInstallResult(result);
}

/**
 * Shows an install, update or removal of `profileId` that was already running when this window
 * opened the game, and follows its steps from here on.
 */
export async function reattachTranslationInstall(profileId) {
  await refreshTranslationInstallActivity();
  const active = activeTranslationInstall;
  if (active?.profile_id !== profileId || installWatch?.profileId === profileId || !active.step) return;
  assignInstallWatch({ profileId, mode: active.mode, statuses: attachedInstallStatuses(active.mode, active.step) });
  renderInstallViews();
}
