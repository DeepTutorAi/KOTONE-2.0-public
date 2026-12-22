// The Game page's run actions: Start and Resume with the character analysis step, Pause,
// Install and Update (install.js), Play, and the developer-mode patch steps.

import { t } from "../i18n.js";
import {
  errorMessageText,
  isK4RuntimeStoppedError,
  isRecord,
  k4PartialBuildText,
  k4UntranslatedReasonsText,
  normalizeK4StaticPatchArtifactBuildResult,
  normalizeK4StaticPatchOperationResult,
  optionalString,
  stripInternalErrorCodes,
  summarizeK4UnitResults,
  userFacingErrorMessage,
  userFacingErrorText,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { labelFor, selectedTargetLanguage, userFacingGameName } from "./dom.js";
import {
  activeGameProfile,
  assignK4ArtifactReady,
  assignK4GameLaunchInFlight,
  assignK4GenerationInvokeEpoch,
  assignK4LastBuildResult,
  assignK4LastGenerationResult,
  assignK4LastOperationResult,
  assignK4PatchOperationInFlight,
  characterMetadataProfileId,
  characterMetadataRows,
  k4ActiveJob,
  k4ArtifactReady,
  k4GameLaunchInFlight,
  k4GenerationInvokeEpoch,
  k4LastBuildResult,
  k4LastGenerationResult,
  k4LastOperationResult,
  k4PatchOperationInFlight,
  k4PipelineStatus,
  k4RunState,
} from "./state.js";
import {
  analyzedCharacterCount,
  k4CanPlayPatchedGame,
  k4ControlFor,
  k4CurrentJobId,
  k4PrimaryControl,
  renderK4RunPanel,
  setK4RunState,
} from "./dashboard.js";
import {
  characterAnalysisBackfillAttemptedProfiles,
  characterMetadataNeedsAnalysisBackfill,
  refreshCharacterMetadata,
  refreshPatchMarkerStatuses,
  refreshRunningGeneration,
  saveCharacterEdits,
} from "./library.js";
import {
  clearK4PipelineError,
  k4BuildLeftUntranslatedLines,
  k4RunEpoch,
  refreshK4JobProgressSummary,
  refreshK4StaticPipelineStatus,
  renderK4StaticPipelineStatus,
  setK4ActiveJob,
  showK4PipelineError,
} from "./k4-pipeline.js";
import { loadActiveK4Generation } from "./k4-progress.js";
import { askKotone } from "./kotone-dialogue.js";
import { openColabDialog } from "./colab.js";
import { chosenEngine } from "./engine.js";
import { ENGINE, normalizeGeminiEstimate } from "./engine-view.js";
import { runTranslationInstall } from "./install.js";
import { showToast } from "./toast.js";

const K4_PAUSE_NOT_READY_TEXT = "Pause is available once translation starts.";
const K4_RUN_FINISHING_TEXT = "The translation is already finishing; its result will appear here.";

function k4IsAlreadyRunningError(message) {
  return String(message || "").includes("K4_GENERATION_ALREADY_RUNNING");
}

function k4GenerationStoppedError(message) {
  return String(message || "").includes("K4_GENERATION_STOPPED");
}

async function ensureCharacterMetadataPreflight() {
  if (!activeGameProfile?.profile_id) return 0;
  const profileId = activeGameProfile.profile_id;
  const epoch = k4RunEpoch;
  if (characterMetadataProfileId !== profileId) {
    await refreshCharacterMetadata({ profileId });
    if (epoch !== k4RunEpoch) return 0;
  }
  // The translation uses the saved names, so an entry that was not confirmed is saved first.
  await saveCharacterEdits(profileId);
  if (epoch !== k4RunEpoch) return 0;
  const alreadyAnalyzed = characterMetadataProfileId === profileId
    && characterMetadataRows.length > 0
    && (
      !characterMetadataNeedsAnalysisBackfill(characterMetadataRows)
      || characterAnalysisBackfillAttemptedProfiles.has(profileId)
    );
  if (alreadyAnalyzed) return characterMetadataRows.length;
  setK4RunState({
    state: "running",
    step: `Analyzing characters for ${userFacingGameName(activeGameProfile)} before translation...`,
    phase: "characters",
    checkpoint: "Character analysis starting",
    lastError: "",
  }, "Character analysis started.");
  await refreshCharacterMetadata({ refresh: true, profileId });
  if (epoch !== k4RunEpoch) return 0;
  const count = analyzedCharacterCount();
  setK4RunState({
    checkpoint: count > 0
      ? `Character analysis saved: ${count} character(s)`
      : "Character analysis saved: no named speakers found",
    lastError: "",
  }, count > 0 ? `Character analysis saved: ${count} character(s).` : "Character analysis saved.");
  return count;
}

function k4BlockerText(blockers) {
  if (!Array.isArray(blockers) || !blockers.length) return "";
  return blockers.map((blocker) => `${blocker.code}: ${blocker.reason}`).join("; ");
}

function k4OperationResultText(operation) {
  if (operation === "build" && k4LastBuildResult) {
    if (k4LastBuildResult.can_build && k4LastBuildResult.artifact) {
      if (k4BuildLeftUntranslatedLines()) return k4PartialBuildText(k4LastGenerationResult.unit_summary);
      const generated = k4LastGenerationResult
        ? `${k4LastGenerationResult.accepted_unit_count}/${k4LastGenerationResult.requested_unit_count} units accepted`
        : "staged artifact is ready";
      return `Build completed; ${generated}; staged artifact is ready for dry-run.`;
    }
    return [
      k4BlockerText(k4LastBuildResult.blockers) || "Build returned without an artifact.",
      k4UntranslatedReasonsText(k4LastGenerationResult?.unit_summary),
    ].filter(Boolean).join(" ");
  }
  if (k4LastOperationResult?.operation === operation) {
    const blockers = k4BlockerText(k4LastOperationResult.blockers);
    return blockers || `Last result: ${labelFor(k4LastOperationResult.status)}`;
  }
  return "";
}

// False when the control cannot start now; a blocked control shows its blocker.
function k4StaticPatchControlCanStart(control) {
  if (
    !control
    || k4PatchOperationInFlight
    || (control.operation !== "build" && !control.job_id)
  ) return false;
  if (control.disabled) {
    const blocker = control.blocker || "K4 operation is blocked by backend state.";
    setK4RunState({
      state: "blocked",
      lastError: { text: blocker },
      step: blocker,
    }, blocker);
    return false;
  }
  return true;
}

// Message and confirm button per operation that writes to the game files.
const K4_PATCH_CONFIRMATIONS = {
  apply: { messageKey: "kotone.confirmApplyPatch", choiceKey: "dialogue.applyPatch", tone: "primary" },
  remove: { messageKey: "kotone.confirmRemovePatch", choiceKey: "dialogue.removePatch", tone: "danger" },
};
const K4_PATCH_CONFIRMATION_FALLBACK = {
  messageKey: "kotone.confirmPatchOperation",
  choiceKey: "dialogue.continue",
  tone: "primary",
};

async function confirmK4PatchOperation(control) {
  const confirmation = K4_PATCH_CONFIRMATIONS[control.operation] || K4_PATCH_CONFIRMATION_FALLBACK;
  const answer = await askKotone({
    message: t(confirmation.messageKey, { operation: control.label }),
    choices: [
      { id: "confirm", label: t(confirmation.choiceKey), tone: confirmation.tone },
      { id: "cancel", label: t("dialogue.cancel"), cancel: true },
    ],
  });
  return answer === "confirm";
}

// Returns false when the operation did not start (busy, blocked, or the user declined).
async function runK4StaticPatchControl(control) {
  if (!k4StaticPatchControlCanStart(control)) return false;
  const epoch = k4RunEpoch;
  if (control.requires_confirmation) {
    if (!(await confirmK4PatchOperation(control))) return false;
    // Progress events and the dashboard refresh keep running while the question is open.
    const current = k4ControlFor(control.operation);
    if (epoch !== k4RunEpoch || current?.job_id !== control.job_id || !k4StaticPatchControlCanStart(current)) {
      return false;
    }
  }

  const stale = () => epoch !== k4RunEpoch;
  const profile = activeGameProfile;
  const targetLanguage = selectedTargetLanguage();
  assignK4PatchOperationInFlight(true);
  const operationLabel = control.operation === "build" ? "Prepare Translation" : (control.label || labelFor(control.operation));
  setK4RunState({
    state: "running",
    step: `Running ${operationLabel} for ${activeGameProfile ? userFacingGameName(activeGameProfile) : "selected game"}...`,
    phase: "",
    lastError: "",
    lastCommand: { operation: control.operation },
    liveJobId: "",
  }, `Started ${operationLabel}.`);
  renderK4StaticPipelineStatus(k4PipelineStatus);
  clearK4PipelineError();
  let keepOperationInFlight = false;
  try {
    if (control.operation === "build") {
      await ensureCharacterMetadataPreflight();
      // The translation the user asked for also starts when they opened another game meanwhile.
      if (!stale()) {
        setK4RunState({ phase: "preparing_ai" });
        assignK4GenerationInvokeEpoch(epoch);
      }
      const generation = await invoke("generate_k4_static_patch_artifact", {
        profileId: profile.profile_id,
        targetLanguage,
      }).finally(() => {
        if (k4GenerationInvokeEpoch === epoch) assignK4GenerationInvokeEpoch(null);
      });
      if (stale()) return true;
      if (!isRecord(generation)) throw new Error("Backend K4 generation payload is invalid");
      const result = normalizeK4StaticPatchArtifactBuildResult(generation.build_result);
      const unitResults = Array.isArray(generation.unit_results) ? generation.unit_results : [];
      const failedUnitCount = unitResults.filter((unit) => {
        const state = String(unit?.state || "");
        return state.endsWith("_failed") || state === "provider_failed" || state === "frozen_snapshot_invalid";
      }).length;
      const reviewUnitCount = unitResults.filter((unit) => String(unit?.state || "") === "needs_repair").length;
      setK4ActiveJob(result.job);
      assignK4LastGenerationResult({
        requested_unit_count: Number(generation.requested_unit_count || 0),
        accepted_unit_count: Number(generation.accepted_unit_count || 0),
        failed_unit_count: failedUnitCount,
        review_unit_count: reviewUnitCount,
        unit_summary: summarizeK4UnitResults(generation.unit_results, generation.requested_unit_count),
        provider_identity: optionalString(generation.provider_identity),
        model_identity: optionalString(generation.model_identity),
      });
      assignK4LastBuildResult(result);
      assignK4ArtifactReady(Boolean(result.can_build && result.artifact));
      assignK4LastOperationResult(null);
      const resultText = k4OperationResultText("build");
      // Install builds the game files again from the saved lines; a translation that cannot be
      // installed yet shows its state on the card and in the setup checklist.
      setK4RunState({
        state: k4ArtifactReady ? "artifact_ready" : "blocked",
        step: resultText,
        phase: "",
        checkpoint: k4ArtifactReady ? `Artifact staged for job ${result.job.job_id}` : "Build blocked before patch artifact.",
        lastError: "",
      }, resultText);
      return true;
    }

    if (!control.job_id) {
      throw new Error("K4 operation requires a translation job [K4_JOB_REQUIRED]");
    }

    const result = normalizeK4StaticPatchOperationResult(await invoke("run_static_patch_operation", {
      jobId: control.job_id,
      operation: control.operation,
      targetLanguage: selectedTargetLanguage(),
    }));
    if (stale()) return true;
    assignK4LastOperationResult(result);
    await refreshPatchMarkerStatuses([{ profile_id: result.job.profile_id }]);
    if (stale()) return true;
    const resultText = k4OperationResultText(control.operation);
    const checkpoint = control.operation === "dry_run" && result.status === "ready"
      ? "Dry-run ready; no game files changed."
      : control.operation === "apply" && result.status === "applied"
        ? "Patch applied with manifest/hash proof."
        : control.operation === "verify" && result.status === "verified"
          ? "Patch verified against game files."
          : control.operation === "remove"
            ? "Remove operation finished; verify original state next."
            : k4RunState.checkpoint;
    setK4RunState({
      state: result.blockers?.length ? "blocked" : "ready",
      step: resultText,
      checkpoint,
      lastError: result.blockers?.length ? { text: resultText } : "",
    }, resultText);
  } catch (err) {
    const message = errorMessageText(err);
    if (stale()) {
      // The user is on another page by now; only a start that really failed is worth a word.
      if (control.operation === "build" && !k4GenerationStoppedError(message) && !k4IsAlreadyRunningError(message)) {
        showToast(t("toast.translationProblem", { name: userFacingGameName(profile), reason: userFacingErrorText(err) }));
      }
      return true;
    }
    if (control.operation === "build" && k4IsAlreadyRunningError(message)) {
      keepOperationInFlight = true;
      // Pause needs the job of the run that is registered, not a saved job that may differ.
      const running = await loadActiveK4Generation();
      if (stale()) return true;
      setK4RunState({
        state: "running",
        step: "K4 translation is already running; Pause can stop it after the current AI call.",
        lastError: "",
        lastCommand: { operation: "build" },
        liveJobId: running?.profile_id === activeGameProfile?.profile_id ? running.job_id : k4RunState.liveJobId,
      }, "K4 translation is already running; controls remain available.");
    } else if (control.operation === "build" && k4GenerationStoppedError(message)) {
      assignK4PatchOperationInFlight(false);
      await refreshK4JobProgressSummary(k4CurrentJobId() || k4ActiveJob?.job_id).catch(() => {});
      setK4RunState({
        state: "paused",
        step: "Translation paused; saved checkpoints are ready to resume.",
        phase: "",
        checkpoint: k4RunState.checkpoint || "Checkpoint saved",
        lastError: "",
      }, "Translation paused with checkpoint saved.");
    } else if (control.operation === "build" && isK4RuntimeStoppedError(message)) {
      assignK4PatchOperationInFlight(false);
      setK4RunState({
        state: "blocked",
        step: "The local AI stopped and could not be restarted.",
        phase: "",
        lastError: { key: "error.runtimeStopped", params: {} },
      }, `The local AI stopped and could not be restarted. Detail: ${stripInternalErrorCodes(message)}`);
      await refreshK4JobProgressSummary(k4CurrentJobId() || k4ActiveJob?.job_id).catch((err) => {
        console.warn("K4 progress refresh after runtime stop failed:", err);
      });
    } else {
      // The plain text is shown; the backend's own message stays in the developer run log.
      setK4RunState({
        state: "blocked",
        step: userFacingErrorText(err),
        phase: "",
        lastError: userFacingErrorMessage(err),
      }, message);
    }
  } finally {
    // The backend has registered or ended a run by now, which every game's Start depends on.
    if (control.operation === "build") void refreshRunningGeneration();
    if (!stale()) {
      assignK4PatchOperationInFlight(keepOperationInFlight);
      if (k4ActiveJob?.job_id) {
        await refreshK4JobProgressSummary(k4ActiveJob.job_id).catch(showK4PipelineError);
      }
      await refreshK4StaticPipelineStatus();
    }
  }
  return true;
}

export async function runK4DashboardOperation(operation) {
  const control = k4ControlFor(operation);
  if (!control) {
    const message = `${labelFor(operation)} is not available from the backend.`;
    setK4RunState({ state: "blocked", step: message, lastError: { text: message } }, message);
    return false;
  }
  return runK4StaticPatchControl(control);
}

// Counts the lines that are still open. The page shows the start at once, and nothing else starts
// meanwhile.
async function readGeminiEstimate(profile, epoch) {
  assignK4PatchOperationInFlight(true);
  setK4RunState({ phase: "preparing_ai", lastError: "", lastCommand: { operation: "build" }, liveJobId: "" });
  try {
    return normalizeGeminiEstimate(await invoke("estimate_gemini_run", { profileId: profile.profile_id }));
  } finally {
    if (epoch === k4RunEpoch) {
      assignK4PatchOperationInFlight(false);
      setK4RunState({ phase: "" });
    }
  }
}

// Tells what leaves the computer and what it takes before a game's text goes to Google, and asks.
async function confirmGemini(profile) {
  const epoch = k4RunEpoch;
  const estimate = await readGeminiEstimate(profile, epoch);
  if (epoch !== k4RunEpoch) return false;
  const answer = await askKotone({
    message: t("kotone.confirmGemini", {
      name: userFacingGameName(profile), lines: estimate.lines, requests: estimate.requests, cost: estimate.cost.toFixed(2),
    }),
    choices: [
      { id: "start", label: t("dialogue.startGemini"), tone: "primary" },
      { id: "cancel", label: t("dialogue.cancel"), cancel: true },
    ],
  });
  return answer === "start" && epoch === k4RunEpoch;
}

/** Starts or goes on with the open game's translation, with the AI the user chose. */
export async function startTranslation() {
  const profile = activeGameProfile;
  const engine = chosenEngine();
  if (!profile || k4PatchOperationInFlight) return;
  if (engine === ENGINE.COLAB) {
    openColabDialog();
    return;
  }
  if (engine === ENGINE.GEMINI) {
    try {
      if (!(await confirmGemini(profile))) return;
    } catch (err) {
      setK4RunState({ state: "blocked", lastError: userFacingErrorMessage(err) }, errorMessageText(err));
      return;
    }
  }
  await runK4DashboardOperation("build");
}

/**
 * Carries out the open game's main action (dashboard.js k4PrimaryControl) when it is one of the
 * run actions: Pause, Play, Install, Update, Remove, Start or Resume. The Game page handles the
 * other actions, which open a section or another page.
 */
export async function runK4PrimaryAction() {
  const control = k4PrimaryControl();
  if (!control || control.disabled) return;
  if (control.action === "pause") await requestK4GenerationControl();
  else if (control.action === "play") await playK4PatchedGame();
  else if (["install", "update", "uninstall"].includes(control.action)) await runTranslationInstall(control.action);
  else if (control.action === "start" || control.action === "resume") await startTranslation();
}

// Pauses this game's running translation; the lines translated so far stay saved for Resume.
export async function requestK4GenerationControl() {
  // A second press while the run is stopping would only ask for the same pause again.
  if (k4RunState.phase === "pausing") return;
  const jobId = k4RunState.liveJobId;
  if (!jobId) {
    setK4RunState({ step: K4_PAUSE_NOT_READY_TEXT }, K4_PAUSE_NOT_READY_TEXT);
    return;
  }
  const epoch = k4RunEpoch;
  const action = "pause";
  const label = labelFor(action);
  setK4RunState({
    state: "running",
    step: `${label} requested for K4 generation...`,
    phase: "pausing",
    lastError: "",
  }, `${label} requested for K4 generation.`);
  try {
    const result = await invoke("control_k4_static_generation", {
      jobId,
      action,
    });
    if (epoch !== k4RunEpoch) return;
    // This window's start request has not returned, so the run is ending rather than stopped;
    // that request's own result updates the panel.
    if (!result?.was_active && k4GenerationInvokeEpoch === epoch) {
      setK4RunState({ state: "running", step: K4_RUN_FINISHING_TEXT, phase: "finishing", lastError: "" }, K4_RUN_FINISHING_TEXT);
      return;
    }
    const message = optionalString(result?.message) || `${label} request sent.`;
    assignK4PatchOperationInFlight(Boolean(result?.was_active));
    setK4RunState({
      state: result?.was_active ? "paused" : "idle",
      step: message,
      // A run that is still active keeps showing that it pauses until its final event.
      phase: result?.was_active ? "pausing" : "",
      checkpoint: result?.was_active ? `${label} requested; waiting for checkpoint.` : "No active K4 generation.",
      lastError: "",
    }, message);
  } catch (err) {
    if (epoch !== k4RunEpoch) return;
    const message = userFacingErrorText(err);
    setK4RunState({ state: "blocked", step: message, phase: "", lastError: userFacingErrorMessage(err) }, message);
  }
}

async function playK4PatchedGame() {
  if (
    k4PatchOperationInFlight
    || k4GameLaunchInFlight
    || !activeGameProfile?.profile_id
    || !k4CanPlayPatchedGame()
  ) return;
  const profile = activeGameProfile;
  const epoch = k4RunEpoch;
  assignK4GameLaunchInFlight(true);
  setK4RunState({
    state: "running",
    step: `Launching ${userFacingGameName(profile)} from the selected profile...`,
    lastError: "",
  }, "Launching game executable through Kotone.");
  try {
    // The cached marker can be stale; launch only on a marker read just now.
    await refreshPatchMarkerStatuses([profile]);
    if (k4PatchOperationInFlight || activeGameProfile?.profile_id !== profile.profile_id) return;
    if (!k4CanPlayPatchedGame()) {
      // The main button now offers what the game folder needs, such as Install translation.
      setK4RunState({ state: "ready", step: "The game patch marker is no longer current." }, "Play refused: the patch marker is no longer current.");
      showToast(t("toast.notInstalledAnymore", { name: userFacingGameName(profile) }));
      return;
    }
    await invoke("launch_game_profile", { profileId: profile.profile_id });
    if (epoch !== k4RunEpoch) return;
    setK4RunState({
      state: "ready",
      step: "Game launch requested.",
      checkpoint: "Game launch requested after patch apply/verify.",
      lastError: "",
    }, "Game launch requested.");
    showToast(t("toast.gameStarting", { name: userFacingGameName(profile) }));
  } catch (err) {
    if (epoch !== k4RunEpoch) return;
    const message = userFacingErrorText(err);
    setK4RunState({ state: "blocked", step: message, lastError: userFacingErrorMessage(err) }, message);
  } finally {
    if (epoch === k4RunEpoch) {
      assignK4GameLaunchInFlight(false);
      renderK4RunPanel();
    }
  }
}
