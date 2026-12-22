// The status of one saved game from what this window knows. Its Library card and its Game page
// both show this, so the two always agree.

import { selectedTargetLanguage } from "./dom.js";
import {
  activeTranslationInstall,
  gameFactsByProfileId,
  k4PipelineStatus,
  k4PipelineStatusReadFailed,
  patchMarkerStatusByProfileId,
  runningGeneration,
} from "./state.js";
import { AI_FAILED, gameCardState } from "./game-card-state.js";
import { engineReadiness } from "./engine-view.js";

/** The readiness (game-card-state.js AI_*) of the chosen AI from the last status read. */
export function aiReadiness() {
  if (k4PipelineStatusReadFailed) return AI_FAILED;
  return engineReadiness(k4PipelineStatus?.translation_engine, k4PipelineStatus?.model_runtime_gate);
}

/**
 * The gameCardState inputs for `profile` from the current facts, marker, run and install.
 * `generation` replaces the running-translation check, for a run this window started that the
 * check has not reported yet.
 */
export function gameStatusInputs(profile, { generation = runningGeneration } = {}) {
  const profileId = profile.profile_id;
  return {
    profileId,
    installationStatus: profile.installation_status,
    generation,
    facts: gameFactsByProfileId.get(profileId),
    marker: patchMarkerStatusByProfileId.get(profileId),
    targetLanguage: selectedTargetLanguage(),
    ai: aiReadiness(),
    activeInstall: activeTranslationInstall,
  };
}

/** gameCardState for `profile` (see gameStatusInputs). */
export function gameStatusFor(profile, options = {}) {
  return gameCardState(gameStatusInputs(profile, options));
}
