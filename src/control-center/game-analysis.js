// Analysis of the game folder or executable the user chose, for the add-game wizard: the selected
// path, the running analysis and its cancellation, and the profile request built from a report.

import {
  isRecord,
  optionalString,
  requireString,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { readableGameNameFromPath } from "./dom.js";
import {
  activeGameAnalysisId,
  assignActiveGameAnalysisId,
  assignSelectedInstallationPath,
  selectedInstallationPath,
} from "./state.js";

const STALE_ANALYSIS_CODE = "[ANALYSIS_STALE]";

function makeAnalysisId() {
  return `analysis-${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

function waitForNextFrame() {
  return new Promise((resolve) => requestAnimationFrame(() => resolve()));
}

function normalizedPreferredMode(preferredMode) {
  return preferredMode === "static_patch" || preferredMode === "game_bridge" ? preferredMode : "auto";
}

export function buildProfileRequestFromAnalysis(report, preferredMode) {
  if (!isRecord(report)) throw new Error("Analyze a game installation before saving.");
  const identity = isRecord(report.identity) ? report.identity : {};
  const engine = isRecord(report.engine) ? report.engine : {};
  const executable = isRecord(report.executable) ? report.executable : {};
  const safety = isRecord(report.safety) ? report.safety : {};
  const capabilities = isRecord(report.capabilities) ? report.capabilities : {};
  const installationPath = requireString(identity.root_dir || report.canonical_path, "identity.root_dir");
  const identityName = optionalString(identity.name);
  return {
    analysisId: requireString(report.analysis_id, "analysis_id"),
    displayName: identityName && identityName.toLowerCase() !== "game"
      ? identityName
      : readableGameNameFromPath(installationPath) || identityName || "Game",
    canonicalInstallationPath: installationPath,
    canonicalExecutablePath: optionalString(executable.canonical_path || identity.executable_path),
    executableFilename: optionalString(executable.filename),
    engine: requireString(engine.detected_engine, "engine.detected_engine"),
    engineConfidence: requireString(engine.confidence, "engine.confidence"),
    safetyClassification: requireString(safety.classification, "safety.classification"),
    capabilityStaticPatch: requireString(capabilities.static_patch, "capabilities.static_patch"),
    capabilityGameBridge: requireString(capabilities.game_bridge, "capabilities.game_bridge"),
    capabilityOverlay: requireString(capabilities.overlay, "capabilities.overlay"),
    executableArchitecture: optionalString(executable.architecture),
    executableFileSize: Number.isFinite(Number(executable.file_size)) ? Number(executable.file_size) : null,
    executableLastModifiedUnixSecs: Number.isFinite(Number(executable.last_modified_unix_secs))
      ? Number(executable.last_modified_unix_secs)
      : null,
    executableSha256: optionalString(executable.sha256),
    preferredDeliveryMode: normalizedPreferredMode(preferredMode),
    sourceLanguageOverride: null,
    userNotes: null,
  };
}

/** Stops the running analysis, if any; its result is then ignored. */
export async function cancelActiveGameAnalysis() {
  const analysisId = activeGameAnalysisId;
  if (!analysisId) return;
  assignActiveGameAnalysisId(null);
  try {
    await invoke("cancel_game_analysis", { analysisId });
  } catch (err) {
    console.warn("Cancel game analysis failed:", err);
  }
}

/** Selects the game folder or executable to analyze; a running analysis stops. */
export async function setSelectedInstallationPath(path) {
  await cancelActiveGameAnalysis();
  assignSelectedInstallationPath(path || null);
}

/**
 * Analyzes the selected game folder or executable. Resolves with the report, or null when the
 * analysis was cancelled or a newer one replaced it; a failed analysis rejects with the backend
 * error.
 */
export async function analyzeSelectedInstallation() {
  if (!selectedInstallationPath || activeGameAnalysisId) return null;
  const analysisId = makeAnalysisId();
  assignActiveGameAnalysisId(analysisId);
  // The caller shows that the analysis runs before the backend call starts.
  await waitForNextFrame();
  try {
    const report = await invoke("analyze_game_path", {
      analysisId,
      path: selectedInstallationPath,
    });
    return analysisId === activeGameAnalysisId ? report : null;
  } catch (err) {
    if (analysisId !== activeGameAnalysisId || String(err).includes(STALE_ANALYSIS_CODE)) return null;
    throw err;
  } finally {
    if (analysisId === activeGameAnalysisId) assignActiveGameAnalysisId(null);
  }
}
