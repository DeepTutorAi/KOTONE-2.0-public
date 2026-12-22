// Mutable state that more than one Control Center module changes or that a lower module reads.
// Other modules read these live bindings and rebind them only through the assign* functions.

import { freshK4GameRunState } from "../control-center-profile-validation.js";

/**
 * @typedef {Object} GameProfile
 * @property {string} profile_id
 * @property {string} display_name
 * @property {string} canonical_installation_path
 * @property {string|null|undefined} canonical_executable_path
 * @property {string|null|undefined} executable_filename
 * @property {string} engine
 * @property {string} safety_classification
 * @property {string} capability_static_patch
 * @property {string} capability_game_bridge
 * @property {string} capability_overlay
 * @property {string} preferred_delivery_mode
 * @property {string} installation_status
 * @property {string|null|undefined} source_language_override
 * @property {string|null|undefined} user_notes
 * @property {string|null|undefined} last_seen_at
 * @property {number} revision
 * @property {string[]|undefined} warnings
 */

export let selectedInstallationPath = null;
export let activeGameAnalysisId = null;
export let gameLibraryProfiles = [];
export let patchMarkerStatusByProfileId = new Map();
export let activeGameProfile = null;
export let characterMetadataRows = [];
export let characterMetadataLoading = false;
export let characterMetadataProfileId = null;
export let k4PipelineStatus = null;
// True when the last read of the pipeline status (with the local AI's model gate) failed.
export let k4PipelineStatusReadFailed = false;
const initialK4GameRunState = freshK4GameRunState();
export let k4GameLaunchInFlight = initialK4GameRunState.gameLaunchInFlight;
export let k4ActiveJob = initialK4GameRunState.activeJob;
export let k4ArtifactReady = initialK4GameRunState.artifactReady;
export let k4LastBuildResult = initialK4GameRunState.lastBuildResult;
export let k4LastGenerationResult = initialK4GameRunState.lastGenerationResult;
export let k4LastOperationResult = initialK4GameRunState.lastOperationResult;
export let k4PatchOperationInFlight = initialK4GameRunState.operationInFlight;
export let k4RunState = initialK4GameRunState.runState;

// The epoch of this window's pending generate_k4_static_patch_artifact request, or null.
export let k4GenerationInvokeEpoch = null;
// A generation that was already running when this window attached to it; each attach makes a new one.
export let k4ReattachedRun = null;
export let appSettings = null;
export let manualCorrectionSaveInFlight = false;
export let activeAiSource = { source_kind: "none" };
// The check that the selected cloud model answers: messageKey is its text key, and detail the
// provider's own error text when the check failed with one.
export let cloudHeartbeatState = { state: "idle", providerKind: "", modelId: "", messageKey: "developer.tech.heartbeat.idle", detail: "" };
// The translation the backend runs for any game. status is "unchecked" before the first check,
// "known" when `generation` holds the normalized get_active_k4_generation result (or null), and
// "failed" when the last check failed (see game-card-state.js).
export let runningGeneration = { status: "unchecked", generation: null };
// Per-game facts the Library cards and the Game page are built from (gameCardState `facts`), by
// profile id. library.js reads them; the install flow records a finished result in them.
export const gameFactsByProfileId = new Map();
// The install, update or removal the backend runs now for any game, as
// { profile_id, game_name, mode, step }, or null.
export let activeTranslationInstall = null;
// The steps of the install this window shows live, as { profileId, mode, statuses }, or null.
export let installWatch = null;

export function assignSelectedInstallationPath(value) {
  selectedInstallationPath = value;
}

export function assignActiveGameAnalysisId(value) {
  activeGameAnalysisId = value;
}

export function assignGameLibraryProfiles(value) {
  gameLibraryProfiles = value;
}

export function assignPatchMarkerStatusByProfileId(value) {
  patchMarkerStatusByProfileId = value;
}

export function assignActiveGameProfile(value) {
  activeGameProfile = value;
}

export function assignCharacterMetadataRows(value) {
  characterMetadataRows = value;
}

export function assignCharacterMetadataLoading(value) {
  characterMetadataLoading = value;
}

export function assignCharacterMetadataProfileId(value) {
  characterMetadataProfileId = value;
}

export function assignK4PipelineStatus(value) {
  k4PipelineStatus = value;
}

export function assignK4PipelineStatusReadFailed(value) {
  k4PipelineStatusReadFailed = value;
}

export function assignK4GameLaunchInFlight(value) {
  k4GameLaunchInFlight = value;
}

export function assignK4ActiveJob(value) {
  k4ActiveJob = value;
}

export function assignK4ArtifactReady(value) {
  k4ArtifactReady = value;
}

export function assignK4LastBuildResult(value) {
  k4LastBuildResult = value;
}

export function assignK4LastGenerationResult(value) {
  k4LastGenerationResult = value;
}

export function assignK4LastOperationResult(value) {
  k4LastOperationResult = value;
}

export function assignK4PatchOperationInFlight(value) {
  k4PatchOperationInFlight = value;
}

export function assignK4RunState(value) {
  k4RunState = value;
}

export function assignK4GenerationInvokeEpoch(value) {
  k4GenerationInvokeEpoch = value;
}

export function assignK4ReattachedRun(value) {
  k4ReattachedRun = value;
}

export function assignAppSettings(value) {
  appSettings = value;
}

export function assignManualCorrectionSaveInFlight(value) {
  manualCorrectionSaveInFlight = value;
}

export function assignActiveAiSource(value) {
  activeAiSource = value;
}

export function assignCloudHeartbeatState(value) {
  cloudHeartbeatState = value;
}

export function assignRunningGeneration(value) {
  runningGeneration = value;
}

export function assignActiveTranslationInstall(value) {
  activeTranslationInstall = value;
}

export function assignInstallWatch(value) {
  installWatch = value;
}
