// Copy Diagnostics report, on the Developer page.

import { messageText, t } from "../i18n.js";
import {
  activeAiSourceLabel,
  diagnosticsReportText,
  errorMessageText,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import {
  languageLabel,
  selectedTargetLanguage,
  setOptionalMessage,
  setOptionalTranslatedMessage,
  userFacingGameName,
} from "./dom.js";
import { activeGameProfile, k4ActiveJob, k4PatchOperationInFlight, k4RunState } from "./state.js";
import { loadRuntimeReadiness, normalizeActiveAiSource } from "./model-catalog.js";
import { loadAppVersion } from "./settings.js";
import { k4CurrentJobId } from "./dashboard.js";
import { lastErrorMsg } from "./model.js";
import { showToast } from "./toast.js";

const COPY_ERROR_SELECTOR = "#diagnostics-error";

async function loadActiveAiSourceText() {
  try {
    return activeAiSourceLabel(normalizeActiveAiSource(await invoke("get_active_ai_source")));
  } catch (err) {
    return `Unavailable (${err?.message || err})`;
  }
}

export async function copyDiagnostics() {
  try {
    const [appVersion, runtime, activeAiSourceText] = await Promise.all([
      loadAppVersion(),
      loadRuntimeReadiness(),
      loadActiveAiSourceText(),
    ]);
    const k4JobId = k4CurrentJobId();
    const report = diagnosticsReportText({
      appVersion,
      runtime,
      activeAiSource: activeAiSourceText,
      selectedGame: activeGameProfile ? `${userFacingGameName(activeGameProfile)} (${activeGameProfile.engine})` : null,
      targetLanguage: languageLabel(selectedTargetLanguage()),
      k4Running: k4PatchOperationInFlight,
      k4JobId,
      k4JobState: k4ActiveJob?.job_id === k4JobId ? k4ActiveJob.job_state : null,
      k4Checkpoint: k4RunState.checkpoint,
      k4LastError: k4RunState.lastError ? messageText(k4RunState.lastError) : "",
      lastError: lastErrorMsg,
    });
    await navigator.clipboard.writeText(report);
  } catch (err) {
    console.error("Copy diagnostics failed:", err);
    setOptionalTranslatedMessage(COPY_ERROR_SELECTOR, "developer.diagnostics.copyError", { reason: errorMessageText(err) });
    return;
  }
  setOptionalMessage(COPY_ERROR_SELECTOR, "");
  showToast(t("toast.diagnosticsCopied"));
}
