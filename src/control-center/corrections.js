// Manual translation corrections for the loaded game.

import {
  manualCorrectionResultText,
  userFacingErrorMessage,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { setOptionalMessage, setOptionalTranslatedMessage } from "./dom.js";
import {
  activeGameProfile,
  assignManualCorrectionSaveInFlight,
  manualCorrectionSaveInFlight,
} from "./state.js";
import { k4CanPlayPatchedGame, renderManualCorrectionForm } from "./dashboard.js";
import { refreshK4StaticPipelineStatus } from "./k4-pipeline.js";
import { loadGameFacts } from "./library.js";

// Corrections belong to one game, so a game switch clears the typed lines and the last result.
export function resetManualCorrectionForm() {
  for (const selector of ["#correction-source", "#correction-target"]) {
    const field = document.querySelector(selector);
    if (field) field.value = "";
  }
  setOptionalMessage("#correction-result", "");
  setOptionalMessage("#correction-error", "");
}

export async function saveManualCorrection() {
  const profile = activeGameProfile;
  if (!profile || manualCorrectionSaveInFlight) return;
  const sourceText = document.querySelector("#correction-source")?.value || "";
  const correctedText = document.querySelector("#correction-target")?.value || "";
  setOptionalMessage("#correction-result", "");
  setOptionalMessage("#correction-error", "");
  if (!sourceText.trim() || !correctedText.trim()) {
    setOptionalTranslatedMessage("#correction-error", "correction.bothLinesNeeded");
    return;
  }
  assignManualCorrectionSaveInFlight(true);
  renderManualCorrectionForm();
  const stillSameGame = () => activeGameProfile?.profile_id === profile.profile_id;
  try {
    const response = await invoke("save_manual_correction", {
      request: { profileId: profile.profile_id, sourceText, correctedText },
    });
    if (!stillSameGame()) return;
    const result = manualCorrectionResultText(response, { patchApplied: k4CanPlayPatchedGame() });
    setOptionalMessage(result.saved ? "#correction-result" : "#correction-error", result.message);
    if (result.rejectedMessage) setOptionalMessage("#correction-error", result.rejectedMessage);
    // A saved correction can make an installed translation out of date (Update translation).
    if (result.saved) await Promise.all([refreshK4StaticPipelineStatus(), loadGameFacts(profile.profile_id)]);
  } catch (err) {
    if (!stillSameGame()) return;
    setOptionalTranslatedMessage("#correction-error", "correction.saveError", { reason: userFacingErrorMessage(err) });
  } finally {
    assignManualCorrectionSaveInFlight(false);
    renderManualCorrectionForm();
  }
}
