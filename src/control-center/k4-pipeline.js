// K4 pipeline status, the active translation job, checkpoint progress and artifact status.

import { setMessageText } from "../i18n.js";
import {
  freshK4GameRunState,
  isRecord,
  k4ArtifactStatusOutcome,
  normalizeK4JobProgressSummary,
  normalizeK4StaticPatchArtifactStatus,
  normalizeK4StaticPipelineStatus,
  normalizeTranslationJobList,
  userFacingErrorMessage,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { labelFor, selectedTargetLanguage, setText } from "./dom.js";
import {
  activeGameProfile,
  assignK4ActiveJob,
  assignK4ArtifactReady,
  assignK4GameLaunchInFlight,
  assignK4LastBuildResult,
  assignK4LastGenerationResult,
  assignK4LastOperationResult,
  assignK4PatchOperationInFlight,
  assignK4PipelineStatus,
  assignK4PipelineStatusReadFailed,
  assignK4ReattachedRun,
  assignK4RunState,
  k4ActiveJob,
  k4ArtifactReady,
  k4LastBuildResult,
  k4LastGenerationResult,
  k4PatchOperationInFlight,
  k4RunState,
} from "./state.js";
import { k4GateRuntimeText, renderSetupChecklist, setK4RunState } from "./dashboard.js";
import { refreshPatchMarkerStatuses, renderGameLibrary } from "./library.js";

// The places that show the choice of the AI; the entry module registers their redraw.
let redrawAiChoice = () => {};
export function setAiChoiceRedraw(redraw) {
  redrawAiChoice = redraw;
}

let k4PipelineRefreshInFlight = false;
let k4PipelineRefreshQueued = false;

// Changes on every game switch; async K4 work started for an earlier game drops its result.
export let k4RunEpoch = 0;

export async function refreshK4JobProgressSummary(jobId = k4ActiveJob?.job_id) {
  if (!jobId) return;
  const profileId = activeGameProfile?.profile_id;
  const summary = normalizeK4JobProgressSummary(await invoke("get_translation_job_progress", { jobId }));
  const activeJobId = k4ActiveJob?.job_id || k4RunState.progressJobId;
  if (
    activeGameProfile?.profile_id !== profileId
    || summary.job_id !== jobId
    || activeJobId !== jobId
  ) return;
  const percent = summary.total > 0
    ? Math.max(0, Math.min(100, Math.floor((summary.completed / summary.total) * 100)))
    : 0;
  const checkpoint = summary.completed > 0
    ? `Saved checkpoint: ${summary.accepted} of ${summary.total} accepted units`
    : "No accepted checkpoint yet";
  const step = summary.completed > 0 && summary.completed < summary.total
    ? `Saved checkpoint loaded at ${percent}%; Resume continues from ${summary.accepted} of ${summary.total} accepted units.`
    : summary.total > 0 && summary.completed >= summary.total
      ? "Translation checkpoint covers all units; prepare the patch artifact next."
      : "No translation checkpoint yet; Prepare Translation will extract and translate the game text.";
  const patch = {
    countsPreview: {
      total: summary.total,
      completed: summary.completed,
      accepted: summary.accepted,
      failed: summary.failed,
      review: summary.review,
      checkpoint: true,
    },
    progressJobId: summary.job_id,
    checkpoint,
  };
  if (!k4PatchOperationInFlight && !k4RunState.lastError && !k4BuildLeftUntranslatedLines()) {
    patch.step = step;
  }
  setK4RunState({
    ...patch,
  });
}

function rememberK4ArtifactStatus(status) {
  if (!isRecord(status) || !isRecord(status.job)) return;
  setK4ActiveJob(status.job);
  const outcome = k4ArtifactStatusOutcome(status, k4LastBuildResult);
  assignK4ArtifactReady(outcome.artifactReady);
  assignK4LastBuildResult(outcome.lastBuildResult);
}

async function refreshK4ArtifactStatus(jobId = k4ActiveJob?.job_id) {
  const profileId = activeGameProfile?.profile_id;
  if (!jobId || !profileId) return;
  const targetLanguage = selectedTargetLanguage();
  const status = normalizeK4StaticPatchArtifactStatus(await invoke("get_k4_static_patch_artifact_status", {
    jobId,
    targetLanguage,
  }));
  const activeJobId = k4ActiveJob?.job_id || k4RunState.progressJobId;
  if (
    activeGameProfile?.profile_id !== profileId
    || status.job.profile_id !== profileId
    || status.job.job_id !== jobId
    || activeJobId !== jobId
    || selectedTargetLanguage() !== targetLanguage
  ) return;
  rememberK4ArtifactStatus(status);
}

function k4UiState(status) {
  if (status === "backend_tested") return "complete";
  if (status === "model_ready") return "complete";
  if (status === "model_ready_with_warnings") return "unknown";
  if (status === "backend_tested_temp_fixture_only") return "unknown";
  if (status === "implemented_unverified" || status === "not_proven" || status === "not_performed") return "unknown";
  if (status === "blocked" || status === "error") return "error";
  return "unknown";
}

function setK4StatusText(selector, value) {
  const el = document.querySelector(selector);
  if (!el) return;
  el.dataset.state = k4UiState(value);
  el.textContent = labelFor(value);
}

export function clearK4PipelineError() {
  document.querySelector("#k4-pipeline-error")?.classList.add("hidden");
}

export function showK4PipelineError(err) {
  const el = document.querySelector("#k4-pipeline-error");
  if (el) {
    setMessageText(el, userFacingErrorMessage(err));
    el.classList.remove("hidden");
  }
}

function resetK4PatchSessionState() {
  assignK4ArtifactReady(false);
  assignK4LastBuildResult(null);
  assignK4LastGenerationResult(null);
  assignK4LastOperationResult(null);
  assignK4RunState({
    ...k4RunState,
    countsPreview: null,
    progressJobId: "",
  });
}

export function setK4ActiveJob(job) {
  const nextJob = job || null;
  if (k4ActiveJob?.job_id !== nextJob?.job_id) {
    resetK4PatchSessionState();
  }
  assignK4ActiveJob(nextJob);
}

export function resetK4RunForGameSwitch() {
  const fresh = freshK4GameRunState();
  k4RunEpoch += 1;
  assignK4ReattachedRun(null);
  assignK4RunState(fresh.runState);
  assignK4ActiveJob(fresh.activeJob);
  assignK4ArtifactReady(fresh.artifactReady);
  assignK4LastBuildResult(fresh.lastBuildResult);
  assignK4LastGenerationResult(fresh.lastGenerationResult);
  assignK4LastOperationResult(fresh.lastOperationResult);
  assignK4PatchOperationInFlight(fresh.operationInFlight);
  assignK4GameLaunchInFlight(fresh.gameLaunchInFlight);
  clearK4PipelineError();
}

async function refreshK4ActiveJob() {
  const profileId = activeGameProfile?.profile_id;
  if (!profileId) {
    setK4ActiveJob(null);
    return;
  }
  const jobs = normalizeTranslationJobList(await invoke("list_translation_jobs", { profileId }));
  if (activeGameProfile?.profile_id !== profileId) return;
  setK4ActiveJob(jobs[0] || null);
  if (k4ActiveJob?.job_id) {
    await refreshK4JobProgressSummary(k4ActiveJob.job_id);
    await refreshK4ArtifactStatus(k4ActiveJob.job_id).catch((err) => {
      console.warn("Failed to load K4 artifact status:", err);
    });
  }
}

// An unreadable unit summary (null) also counts, so an unknown result is never shown as fully translated.
export function k4BuildLeftUntranslatedLines() {
  return k4ArtifactReady
    && Boolean(k4LastGenerationResult)
    && k4LastGenerationResult.unit_summary?.untranslated_count !== 0;
}

export function renderK4StaticPipelineStatus(status) {
  if (!status) return;
  assignK4PipelineStatus(status);
  assignK4PipelineStatusReadFailed(false);
  setK4StatusText("#k4-pipeline-overall", status.overall_status);
  setK4StatusText("#k4-pipeline-backend", status.backend_status);
  setK4StatusText("#k4-pipeline-model", status.real_ai_model_runtime);
  setK4StatusText("#k4-pipeline-game-e2e", status.real_game_e2e);
  setK4StatusText("#k4-pipeline-game-write", status.real_game_write);
  renderK4ModelRuntimeGate(status.model_runtime_gate);
  // The model gate says whether the local AI is set up, which every game's card shows.
  renderGameLibrary();
  renderSetupChecklist();
  redrawAiChoice();
}

function renderK4ModelRuntimeGate(gate) {
  if (!gate) return;
  setK4StatusText("#k4-model-gate-status", gate.status);
  setText("#k4-model-gate-active", gate.active_model.display_name || gate.active_model.model_id);
  setText("#k4-model-gate-runtime", k4GateRuntimeText(gate.runtime_status));
  setText(
    "#k4-model-gate-admission",
    `${labelFor(gate.generation_admission.decision)}: ${gate.generation_admission.status_detail}`,
  );
  setText("#k4-model-gate-target", gate.target_language);
  setText(
    "#k4-model-gate-context",
    `${gate.context_window_tokens} / ${gate.min_recommended_context_for_vn} tokens`,
  );
}

// Whether a game can start translating comes from the K4 model gate, so it is read again after
// the AI model changes, for the Library cards as well as the open game.
export function refreshK4Gate() {
  void refreshK4StaticPipelineStatus();
}

export async function refreshK4StaticPipelineStatus() {
  if (k4PipelineRefreshInFlight) {
    k4PipelineRefreshQueued = true;
    return;
  }
  k4PipelineRefreshInFlight = true;
  clearK4PipelineError();
  let status = null;
  try {
    status = normalizeK4StaticPipelineStatus(await invoke("get_k4_static_pipeline_status", {
      targetLanguage: selectedTargetLanguage(),
    }));
    await refreshK4ActiveJob();
    if (activeGameProfile?.profile_id) {
      await refreshPatchMarkerStatuses([activeGameProfile]);
    }
    renderK4StaticPipelineStatus(status);
  } catch (err) {
    // Without the model gate the local AI's readiness is not known; the cards and the checklist
    // say so and offer Check again instead of waiting for a read that is not coming.
    if (!status) {
      assignK4PipelineStatusReadFailed(true);
      renderGameLibrary();
      renderSetupChecklist();
    }
    showK4PipelineError(err);
  } finally {
    k4PipelineRefreshInFlight = false;
  }
  if (k4PipelineRefreshQueued) {
    k4PipelineRefreshQueued = false;
    await refreshK4StaticPipelineStatus();
  }
}
