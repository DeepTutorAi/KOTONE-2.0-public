// What the AI page says about the local AI: the chosen model's plain name, size and the
// catalog's recommendation, its state in plain words and the actions that apply. Built from
// backend facts only, with no DOM and no Tauri access, so node tests can load it.

import { isRecord } from "../control-center-profile-validation.js";

export const AI_PAGE_STATE = Object.freeze({
  CHECKING: "checking",
  NONE: "none",
  MISSING: "missing",
  INSTALLED: "installed",
  STARTING: "starting",
  RUNNING: "running",
  PROBLEM: "problem",
});

// The catalog marks the model it measured as the best choice at the start of its recommended use.
const RECOMMENDED_USE_PREFIX = "recommended ";
const BYTE_UNITS = ["B", "KB", "MB", "GB"];
const BYTES_PER_UNIT = 1024;
const INSTALLED_STATE = "installed";
// GGUF quantization tags such as Q4_K_M, IQ4_XS, Q8_0, F16 and BF16 at the end of a model name.
const GGUF_QUANTIZATION_SUFFIX = /\s+(?:I?Q\d+(?:_[0-9A-Z]+)+|B?F16|F32)$/;

const STATE_KEYS = {
  checking: "ai.state.checking",
  none: "ai.state.none",
  missing: "ai.state.missing",
  installed: "ai.state.installed",
  starting: "ai.state.starting",
  running: "ai.state.running",
  problem: "ai.state.problem",
};
const STATE_TONES = {
  checking: "muted",
  none: "warning",
  missing: "warning",
  installed: "success",
  starting: "accent",
  running: "success",
  problem: "danger",
};
const RUNNING_STATE_KEYS = {
  gpu: "ai.state.runningGpu",
  cpu: "ai.state.runningCpu",
};

/** True when the local runtime has `status`'s model loaded, running, healthy and ready. */
export function hasLoadedRuntimeModel(status) {
  return Boolean(status)
    && status.loaded_state === "loaded"
    && status.running_state === "running"
    && status.health_state === "healthy"
    && status.provider_state === "provider_ready";
}

/** True when the catalog recommends `model` from its own measurements. */
export function catalogRecommends(model) {
  return isRecord(model)
    && typeof model.recommended_use === "string"
    && model.recommended_use.toLowerCase().startsWith(RECOMMENDED_USE_PREFIX);
}

/**
 * A model's name without its quantization suffix, for example "Gemma 4 E4B". A record that does
 * not name its quantization, such as the model a translation uses, loses a trailing GGUF tag.
 */
export function plainModelName(model) {
  const name = String(model?.display_name ?? "").trim();
  const quantization = String(model?.quantization ?? "").trim();
  if (!quantization) return name.replace(GGUF_QUANTIZATION_SUFFIX, "");
  return name.endsWith(` ${quantization}`) ? name.slice(0, -(quantization.length + 1)) : name;
}

/** A byte count as a short size such as "2.9 GB", or "—" when it is not known. */
export function formatModelSize(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return "—";
  let value = bytes;
  let unit = 0;
  while (value >= BYTES_PER_UNIT && unit < BYTE_UNITS.length - 1) {
    value /= BYTES_PER_UNIT;
    unit += 1;
  }
  return `${value.toFixed(unit === 0 ? 0 : 1)} ${BYTE_UNITS[unit]}`;
}

/**
 * The facts shown with a model, as text keys and params: its size, the catalog's
 * recommendation, and (with `installed: true`) whether it is installed.
 */
export function modelFacts(model, { installed = false } = {}) {
  const facts = [{ key: "ai.size", params: { size: formatModelSize(model.installed_size_estimate_bytes || model.download_size_bytes) } }];
  if (catalogRecommends(model)) facts.push({ key: "ai.recommended", params: {}, badge: true });
  if (installed) {
    facts.push({ key: model.installation_state === INSTALLED_STATE ? "ai.installed" : "ai.notInstalled", params: {} });
  }
  return facts;
}

function view(state, { stateKey = STATE_KEYS[state], reason = null, setup = false, start = false, stop = false, check = true } = {}) {
  return {
    state,
    stateKey,
    tone: STATE_TONES[state],
    reasonKey: reason ? reason.key : null,
    reasonParams: reason ? reason.params : {},
    actions: { setup, start, stop, check },
    setupKey: state === AI_PAGE_STATE.PROBLEM ? "ai.action.setupAgain" : "ai.action.setup",
    setupPrimary: state === AI_PAGE_STATE.MISSING,
  };
}

/**
 * The AI page's view of the chosen local model.
 *
 * - model: the chosen catalog model, or null when none can be chosen.
 * - runtimeStatus: get_model_runtime_status_for_model for that model, or null while it is not read.
 * - checking: whether the catalog or the status is being read now.
 * - startInFlight: whether this window's Start the AI now request runs.
 * - translationStarting: whether a translation is starting the local AI.
 * - catalogError, statusError, startError: the plain reason of the last failed catalog read,
 *   status read or start, or null.
 *
 * Returns { state, stateKey, tone, reasonKey, reasonParams, actions: { setup, start, stop, check },
 * setupKey, setupPrimary }. A state that is not known is never shown as installed or running.
 */
export function localAiView({
  model,
  runtimeStatus = null,
  checking = false,
  startInFlight = false,
  translationStarting = false,
  catalogError = null,
  statusError = null,
  startError = null,
}) {
  if (catalogError) {
    return view(AI_PAGE_STATE.PROBLEM, { reason: { key: "ai.reason.catalogUnavailable", params: { reason: catalogError } } });
  }
  if (!model) return checking ? view(AI_PAGE_STATE.CHECKING, { check: false }) : view(AI_PAGE_STATE.NONE);
  if (startInFlight) return view(AI_PAGE_STATE.STARTING, { check: false });
  if (translationStarting) return view(AI_PAGE_STATE.STARTING);
  const installed = runtimeStatus?.installed_state === INSTALLED_STATE;
  if (runtimeStatus && !installed) return view(AI_PAGE_STATE.MISSING, { setup: true });
  if (startError) {
    return view(AI_PAGE_STATE.PROBLEM, {
      reason: { key: "ai.reason.startFailed", params: { reason: startError } },
      setup: true,
      start: true,
    });
  }
  if (!runtimeStatus) {
    return statusError
      ? view(AI_PAGE_STATE.PROBLEM, { reason: { key: "ai.reason.statusUnavailable", params: { reason: statusError } } })
      : view(AI_PAGE_STATE.CHECKING, { check: false });
  }
  if (hasLoadedRuntimeModel(runtimeStatus)) {
    const backend = runtimeStatus.compute_backend?.kind;
    return view(AI_PAGE_STATE.RUNNING, { stateKey: RUNNING_STATE_KEYS[backend] || "ai.state.running", stop: true });
  }
  if (runtimeStatus.health_state === "failed") {
    return view(AI_PAGE_STATE.PROBLEM, { reason: { key: "ai.reason.notResponding", params: {} }, setup: true, start: true });
  }
  return view(AI_PAGE_STATE.INSTALLED, { start: true });
}
