// K4 generation progress events, progress polling and reattaching to a generation that kept running.

import {
  interruptedTranslationError,
  isRecord,
  k4GenerationProgressOutcome,
  k4LiveJobIdAfterEvent,
  normalizeActiveK4Generation,
  optionalString,
  stripInternalErrorCodes,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { labelFor } from "./dom.js";
import {
  activeGameProfile,
  assignK4PatchOperationInFlight,
  assignK4ReattachedRun,
  k4GenerationInvokeEpoch,
  k4PatchOperationInFlight,
  k4ReattachedRun,
  k4RunState,
} from "./state.js";
import { k4CurrentJobId, setK4RunState } from "./dashboard.js";
import { cloudPhase } from "./engine-view.js";
import {
  k4RunEpoch,
  refreshK4JobProgressSummary,
  refreshK4StaticPipelineStatus,
} from "./k4-pipeline.js";

const K4_RUN_PROGRESS_POLL_MS = 5000;
const RUN_PHASES_KEPT_WHILE_RUNNING = ["pausing", "finishing"];
let k4RunProgressPollTimer = null;

export function handleK4GenerationProgress(payload) {
  if (!isRecord(payload)) return;
  const profileId = optionalString(payload.profile_id);
  if (!profileId || profileId !== activeGameProfile?.profile_id) return;
  const total = Math.max(0, Number(payload.requested_unit_count || 0));
  const completed = Math.max(0, Number(payload.completed_unit_count || 0));
  const accepted = Math.max(0, Number(payload.accepted_unit_count || 0));
  const failed = Math.max(0, Number(payload.failed_unit_count || 0));
  const review = Math.max(0, Number(payload.review_unit_count || 0));
  const status = optionalString(payload.status) || "running";
  const modelId = optionalString(payload.model_identity) || "local model";
  const jobId = optionalString(payload.job_id);
  const checkpoint = optionalString(payload.checkpoint)
    || (status === "completed" ? "translation_completed" : "translation_in_progress");
  const reportedError = optionalString(payload.last_error) || "";
  const outcome = k4GenerationProgressOutcome(status, checkpoint, reportedError);
  const completedStatus = outcome === "completed";
  const pausedStatus = outcome === "paused";
  const runtimeStopped = outcome === "runtime_stopped";
  const runtimeNotice = outcome === "runtime_notice";
  // A pause the user asked for reports its note in last_error; only a "stopped" run reports a failure.
  const userPaused = pausedStatus && status !== "stopped";
  // What a cloud AI waits for; its message is a number or a model, not an error.
  const cloudNotice = cloudPhase(checkpoint, reportedError);
  const reportedText = cloudNotice ? "" : stripInternalErrorCodes(reportedError);
  const notice = optionalString(payload.message) || (runtimeNotice ? reportedText : "");
  // The local AI start notice comes before the job exists. It only updates the step of this
  // window's own start request, so a resumed game keeps its saved counts and shown job.
  if (!jobId) {
    if (runtimeNotice && k4GenerationInvokeEpoch === k4RunEpoch) {
      setK4RunState({ step: notice || k4RunState.step, phase: "preparing_ai" }, notice);
    }
    return;
  }
  // Only a run that stopped on a failure shows an error, in plain words; its raw cause stays in
  // the run log for developer mode. A line that fails while the run goes on is counted in the
  // progress view.
  const failedStop = pausedStatus && !userPaused;
  const lastError = runtimeStopped
    ? { key: "error.runtimeStopped", params: {} }
    : failedStop ? interruptedTranslationError(reportedError) : "";
  const percent = total > 0 ? Math.max(0, Math.min(100, Math.floor((completed / total) * 100))) : 0;
  const step = completedStatus
    ? `Translation generated for ${completed} of ${total} lines.`
    : runtimeStopped
      ? "The local AI stopped and could not be restarted."
      : pausedStatus
        ? `Translation paused at ${percent}% (${completed} of ${total}); checkpoint is saved.`
        : notice || `Translating with ${modelId}: ${percent}% (${completed} of ${total} lines).`;
  const message = completedStatus
    ? `K4 translation completed: ${accepted} accepted, ${failed} failed, ${review} review.`
    : runtimeStopped
      ? `The local AI stopped and could not be restarted. Detail: ${reportedText}`
      : pausedStatus
        ? `K4 translation paused: ${accepted} accepted, ${failed} failed, ${review} review.${reportedText ? ` ${reportedText}` : ""}`
        : `K4 translation progress: ${percent}% (${completed} of ${total}).${notice ? ` ${notice}` : reportedText ? ` Last error: ${reportedText}` : ""}`;
  // A finished translation is still being checked and built until this window's own request
  // returns; a restart notice means the local AI is starting again; a requested pause stays shown
  // until the run stops.
  const phase = completedStatus
    ? (k4GenerationInvokeEpoch === k4RunEpoch ? "checking" : "")
    : pausedStatus || runtimeStopped
      ? ""
      : RUN_PHASES_KEPT_WHILE_RUNNING.includes(k4RunState.phase) ? k4RunState.phase : runtimeNotice ? "preparing_ai" : "";

  assignK4PatchOperationInFlight(!completedStatus && !pausedStatus && !runtimeStopped);
  setK4RunState({
    state: completedStatus ? "generated" : pausedStatus ? "paused" : runtimeStopped ? "blocked" : "running",
    step,
    phase,
    notice: cloudNotice,
    checkpoint: labelFor(checkpoint),
    lastError,
    lastCommand: { operation: "build" },
    countsPreview: { total, completed, accepted, failed, review },
    progressJobId: jobId,
    liveJobId: k4LiveJobIdAfterEvent(jobId, outcome),
  }, message);
}

export function stopK4RunProgressPolling() {
  if (!k4RunProgressPollTimer) return;
  clearInterval(k4RunProgressPollTimer);
  k4RunProgressPollTimer = null;
}

export function ensureK4RunProgressPolling() {
  if (k4RunProgressPollTimer) return;
  k4RunProgressPollTimer = setInterval(() => {
    const jobId = k4CurrentJobId();
    if (!activeGameProfile?.profile_id || !jobId) return;
    refreshK4JobProgressSummary(jobId).catch((err) => {
      console.warn("K4 progress poll failed:", err);
    });
  }, K4_RUN_PROGRESS_POLL_MS);
}

const K4_REATTACHED_RUN_ENDED_TEXT = "The translation stopped. Your progress is saved; press Resume to continue.";

/**
 * The translation that runs now with its job, or null. `includeStarting` also returns one whose
 * local AI still starts, before its job is known (job_id "").
 */
export async function loadActiveK4Generation({ includeStarting = false } = {}) {
  try {
    const generation = includeStarting
      ? await invoke("get_active_k4_generation", { includeStarting: true })
      : await invoke("get_active_k4_generation");
    return normalizeActiveK4Generation(generation);
  } catch (err) {
    console.warn("Active translation check failed:", err);
    return null;
  }
}

// Shows a generation that kept running while this window was closed, then follows its progress events.
export async function reattachActiveK4Generation(profileId) {
  if (k4PatchOperationInFlight) return;
  const generation = await loadActiveK4Generation();
  if (
    !generation
    || generation.profile_id !== profileId
    || activeGameProfile?.profile_id !== profileId
    || k4PatchOperationInFlight
  ) return;
  const saved = k4RunState.progressJobId === generation.job_id && isRecord(k4RunState.countsPreview)
    ? k4RunState.countsPreview
    : {};
  handleK4GenerationProgress({
    profile_id: generation.profile_id,
    job_id: generation.job_id,
    status: generation.status,
    requested_unit_count: generation.total,
    completed_unit_count: generation.completed,
    accepted_unit_count: saved.accepted,
    failed_unit_count: saved.failed,
    review_unit_count: saved.review,
  });
  setK4RunState({}, "Reconnected to the translation that kept running in the background.");
  const run = { jobId: generation.job_id };
  assignK4ReattachedRun(run);
  scheduleReattachedK4GenerationCheck(run);
}

function scheduleReattachedK4GenerationCheck(run) {
  setTimeout(() => {
    checkReattachedK4Generation(run).catch((err) => {
      console.warn("Reattached translation check failed:", err);
    });
  }, K4_RUN_PROGRESS_POLL_MS);
}

// The generation's result went to the window that started it, so this window reloads the saved
// state once the generation is gone. A run that ended without a final event is shown as stopped.
async function checkReattachedK4Generation(run) {
  if (k4ReattachedRun !== run) return;
  let generation;
  try {
    generation = normalizeActiveK4Generation(await invoke("get_active_k4_generation"));
  } catch (err) {
    console.warn("Active translation check failed:", err);
    if (k4ReattachedRun === run) scheduleReattachedK4GenerationCheck(run);
    return;
  }
  if (k4ReattachedRun !== run) return;
  if (generation?.job_id === run.jobId) {
    scheduleReattachedK4GenerationCheck(run);
    return;
  }
  assignK4ReattachedRun(null);
  if (k4PatchOperationInFlight && k4RunState.lastCommand?.operation === "build") {
    assignK4PatchOperationInFlight(false);
    setK4RunState({ state: "paused", step: K4_REATTACHED_RUN_ENDED_TEXT, phase: "", lastError: "" }, K4_REATTACHED_RUN_ENDED_TEXT);
  }
  await refreshK4StaticPipelineStatus();
}
