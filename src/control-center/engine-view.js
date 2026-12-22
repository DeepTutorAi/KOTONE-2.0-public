// The AIs that can translate whole games, and whether the chosen one can start. Built from backend
// facts only, with no DOM and no Tauri access, so node tests can load it.

import { isRecord, k4ModelStartBlocker, optionalString, TRANSLATION_ENGINES } from "../control-center-profile-validation.js";
import { t } from "../i18n.js";
import { AI_FAILED, AI_MISSING, AI_READY, aiReadinessFromGate } from "./game-card-state.js";

export const ENGINE = Object.freeze({ LOCAL: "local", GEMINI: "gemini", COLAB: "colab" });

/** The AIs in the order they are offered. */
export const ENGINE_CHOICES = TRANSLATION_ENGINES;

export const ENGINE_TEXT_KEYS = Object.freeze({
  [ENGINE.LOCAL]: { title: "engine.local.title", text: "engine.local.text" },
  [ENGINE.GEMINI]: { title: "engine.gemini.title", text: "engine.gemini.text" },
  [ENGINE.COLAB]: { title: "engine.colab.title", text: "engine.colab.text" },
});

/**
 * The readiness (game-card-state.js AI_*) of the chosen AI: `status` is the pipeline status'
 * translation_engine (null counts as the local AI) and `gate` the local model's gate. Colab needs
 * nothing beforehand, because its notebook is written when the user starts.
 */
export function engineReadiness(status, gate) {
  if (status?.engine === ENGINE.COLAB) return AI_READY;
  if (status?.engine === ENGINE.GEMINI) {
    if (status.geminiKeyError) return AI_FAILED;
    return status.geminiKey ? AI_READY : AI_MISSING;
  }
  return aiReadinessFromGate(gate);
}

/** Why the chosen AI cannot start a translation now, as text in the UI language, or null. */
export function engineStartBlocker(status, gate) {
  if (status?.engine === ENGINE.COLAB) return null;
  if (status?.engine === ENGINE.GEMINI) {
    if (status.geminiKeyError) return t("engine.gemini.keyUnreadable");
    return status.geminiKey ? null : t("error.cloudKeyMissing");
  }
  return k4ModelStartBlocker(gate);
}

// The progress checkpoints of a Gemini run that the window explains, with their text keys and what
// their message holds.
const CLOUD_PHASES = {
  cloud_waiting: { key: "progress.phase.cloudWaiting", param: "seconds" },
  cloud_reconnecting: { key: "progress.phase.cloudReconnecting", param: "seconds" },
  cloud_model_changed: { key: "progress.phase.cloudModelChanged", param: "model" },
};

/** The phase a progress checkpoint of a Gemini run shows, as { key, params }, or null. */
export function cloudPhase(checkpoint, message) {
  if (!Object.hasOwn(CLOUD_PHASES, checkpoint)) return null;
  const { key, param } = CLOUD_PHASES[checkpoint];
  return { key, params: { [param]: optionalString(message) || "" } };
}

/** Checks estimate_gemini_run: { lines, requests, cost } with the cost of a paid key in dollars. */
export function normalizeGeminiEstimate(value) {
  const numbers = isRecord(value) ? [value.lines, value.requests, value.paid_cost_usd] : [];
  if (numbers.length !== 3 || !numbers.every((number) => Number.isFinite(number) && number >= 0)) {
    throw new Error("Backend Gemini estimate payload is invalid");
  }
  return { lines: value.lines, requests: value.requests, cost: value.paid_cost_usd };
}

/** Checks export_colab_notebook: { path, fileName, openLines }. */
export function normalizeColabNotebook(value) {
  const path = isRecord(value) ? optionalString(value.path) : null;
  const fileName = isRecord(value) ? optionalString(value.file_name) : null;
  if (!path || !fileName || !Number.isInteger(value.open_lines)) throw new Error("Backend Colab notebook payload is invalid");
  return { path, fileName, openLines: value.open_lines };
}

/** Checks import_colab_result: { translated, rejected }, or null when no file held anything new. */
export function normalizeColabImport(value) {
  if (value === null || value === undefined) return null;
  if (!isRecord(value) || !Number.isInteger(value.translated) || !Number.isInteger(value.rejected)) {
    throw new Error("Backend Colab import payload is invalid");
  }
  return { translated: value.translated, rejected: value.rejected };
}
