// What the Local AI Setup window shows: the current step in plain words, the progress numbers
// the backend reports, the buttons that apply and a plain explanation of a failed setup. Built
// from backend facts only, with no DOM and no Tauri access, so node tests can load it.

import { isAiSourceLockedError } from "./control-center-profile-validation.js";
import { formatModelSize, plainModelName } from "./control-center/ai-view.js";

export const SETUP_PHASE = Object.freeze({
  READY: "ready",
  PREPARING: "preparing",
  ENGINE_DOWNLOAD: "engineDownload",
  ENGINE_INSTALL: "engineInstall",
  MODEL_DOWNLOAD: "modelDownload",
  CHECKING: "checking",
  STARTING: "starting",
  DONE: "done",
  PAUSED: "paused",
  PROBLEM: "problem",
  WORKING: "working",
});

const RUNNING_PHASES = new Set([
  SETUP_PHASE.PREPARING,
  SETUP_PHASE.ENGINE_DOWNLOAD,
  SETUP_PHASE.ENGINE_INSTALL,
  SETUP_PHASE.MODEL_DOWNLOAD,
  SETUP_PHASE.CHECKING,
  SETUP_PHASE.STARTING,
  SETUP_PHASE.WORKING,
]);
// The backend reads the pause request only while it downloads. While the setup prepares, Pause
// stays where Install was but cannot be pressed yet, so a second press of Install (a double-click)
// neither pauses nor lands on the button beside it.
const PAUSABLE_PHASES = new Set([SETUP_PHASE.ENGINE_DOWNLOAD, SETUP_PHASE.MODEL_DOWNLOAD]);

// runtime-setup-progress statuses. A download status without byte counts has not started yet
// (no progress) or is checking the downloaded file (progress already reported).
const DOWNLOAD_STATUS_PHASES = {
  downloading_server: SETUP_PHASE.ENGINE_DOWNLOAD,
  downloading_model: SETUP_PHASE.MODEL_DOWNLOAD,
};
const STATUS_PHASES = {
  extracting_server: SETUP_PHASE.ENGINE_INSTALL,
  // Sent when the files are in place; the backend then checks the model file before starting.
  files_verified: SETUP_PHASE.CHECKING,
  starting_server: SETUP_PHASE.STARTING,
  completed: SETUP_PHASE.DONE,
  paused: SETUP_PHASE.PAUSED,
};

const STAGE_KEYS = {
  ready: "aiSetup.stage.ready",
  preparing: "aiSetup.stage.preparing",
  engineDownload: "aiSetup.stage.engineDownload",
  engineInstall: "aiSetup.stage.engineInstall",
  modelDownload: "aiSetup.stage.modelDownload",
  checking: "aiSetup.stage.checking",
  starting: "aiSetup.stage.starting",
  done: "aiSetup.stage.done",
  paused: "aiSetup.stage.paused",
  problem: "aiSetup.stage.problem",
  working: "aiSetup.stage.working",
};
const STATUS_TEXT_KEYS = {
  checking: "aiSetup.detail.checking",
  starting: "aiSetup.detail.starting",
  paused: "aiSetup.detail.paused",
  done: "aiSetup.detail.done",
};
const RUNNING_TONE = "accent";
const PHASE_TONES = { ready: "muted", done: "success", paused: "warning", problem: "danger" };
const RUNNING_COMPANION = { pose: "model-installing", messageKey: "kotone.setupWorking" };
const PHASE_COMPANIONS = {
  ready: { pose: "model-installing", messageKey: "kotone.setupReady" },
  paused: { pose: "idle", messageKey: "kotone.setupPaused" },
  done: { pose: "success", messageKey: "kotone.setupDone" },
  problem: { pose: "error", messageKey: "kotone.setupProblem" },
};

const PERCENT_MAX = 100;
const SECONDS_PER_MINUTE = 60;
const MINUTES_PER_HOUR = 60;
const INSTALLED_STATE = "installed";

/** Progress with nothing reported yet. */
export const NO_PROGRESS = Object.freeze({
  percent: null,
  downloadedBytes: null,
  totalBytes: null,
  speedBps: null,
  etaSeconds: null,
});

function nonNegative(value) {
  if (value == null) return null;
  const number = Number(value);
  return Number.isFinite(number) && number >= 0 ? number : null;
}

function positive(value) {
  const number = nonNegative(value);
  return number !== null && number > 0 ? number : null;
}

function clampPercent(value) {
  return Math.max(0, Math.min(PERCENT_MAX, value));
}

/**
 * The phase and numbers of one runtime-setup-progress event. Numbers are real backend values:
 * a percent, byte counts, speed and time left only while a download reports its byte counts
 * (100 once the setup completed); null otherwise, which the window shows as indeterminate.
 */
export function setupProgressView(payload) {
  const status = typeof payload?.status === "string" ? payload.status : "";
  const downloaded = nonNegative(payload?.downloaded_bytes);
  const total = positive(payload?.total_bytes);
  const counted = downloaded !== null && total !== null;
  let phase = STATUS_PHASES[status] ?? SETUP_PHASE.WORKING;
  if (Object.hasOwn(DOWNLOAD_STATUS_PHASES, status)) {
    const progressed = Number(payload.progress) > 0;
    phase = counted || !progressed ? DOWNLOAD_STATUS_PHASES[status] : SETUP_PHASE.CHECKING;
  }
  if (phase === SETUP_PHASE.DONE) return { ...NO_PROGRESS, phase, percent: PERCENT_MAX };
  if (!counted) return { ...NO_PROGRESS, phase };
  const reported = Number(payload.progress);
  return {
    phase,
    percent: clampPercent(Number.isFinite(reported) ? reported : (downloaded / total) * PERCENT_MAX),
    downloadedBytes: downloaded,
    totalBytes: total,
    speedBps: positive(payload.speed_bps),
    etaSeconds: positive(payload.eta_seconds),
  };
}

/** The last numbers of a run that stopped: the amounts stay, the speed and time left do not. */
export function stoppedProgress(progress) {
  return { ...progress, speedBps: null, etaSeconds: null };
}

export function setupStageKey(phase) {
  return STAGE_KEYS[phase];
}

/**
 * What the window shows in `phase`: the step text and its tone, a plain status line, Kotone's
 * pose and line, whether the closing note shows, and the buttons that apply. The start button
 * installs, pauses or resumes, and is disabled while it waits; the cancel button cancels before a
 * setup starts and otherwise closes the window, which leaves a running setup running.
 */
export function setupScreen(phase, { developerMode = false } = {}) {
  const running = RUNNING_PHASES.has(phase);
  let start = null;
  if (phase === SETUP_PHASE.READY) start = { labelKey: "aiSetup.action.install", primary: true, disabled: false };
  else if (phase === SETUP_PHASE.PAUSED) start = { labelKey: "aiSetup.action.resume", primary: true, disabled: false };
  else if (PAUSABLE_PHASES.has(phase)) start = { labelKey: "aiSetup.action.pause", primary: false, disabled: false };
  else if (phase === SETUP_PHASE.PREPARING) start = { labelKey: "aiSetup.action.pause", primary: false, disabled: true };
  let cancelKey = "dialogue.close";
  if (phase === SETUP_PHASE.READY) cancelKey = "dialogue.cancel";
  else if (phase === SETUP_PHASE.DONE) cancelKey = null;
  return {
    running,
    stageKey: STAGE_KEYS[phase],
    tone: running ? RUNNING_TONE : PHASE_TONES[phase],
    statusKey: STATUS_TEXT_KEYS[phase] ?? null,
    companion: running ? RUNNING_COMPANION : PHASE_COMPANIONS[phase],
    closeNote: running,
    actions: {
      start,
      cancelKey,
      retry: phase === SETUP_PHASE.PROBLEM,
      finish: phase === SETUP_PHASE.DONE,
      copy: phase === SETUP_PHASE.PROBLEM && developerMode,
    },
  };
}

/** The selected model's plain name, its download size and what pressing Install will do. */
export function setupModelView(model) {
  const bytes = model.download_size_bytes || model.installed_size_estimate_bytes;
  return {
    name: plainModelName(model),
    sizeKey: bytes > 0 ? "aiSetup.model.size" : "aiSetup.model.sizeUnknown",
    sizeParams: bytes > 0 ? { size: formatModelSize(bytes) } : {},
    planKey: model.installation_state === INSTALLED_STATE ? "aiSetup.model.planInstalled" : "aiSetup.model.plan",
  };
}

/** The time left as a text key and params, or null when the backend did not report it. */
export function etaText(seconds) {
  const left = positive(seconds);
  if (left === null) return null;
  const wholeSeconds = Math.floor(left);
  const minutes = Math.floor(wholeSeconds / SECONDS_PER_MINUTE);
  const secondsPart = wholeSeconds % SECONDS_PER_MINUTE;
  if (minutes === 0) return { key: "aiSetup.eta.seconds", params: { seconds: secondsPart } };
  const hours = Math.floor(minutes / MINUTES_PER_HOUR);
  if (hours === 0) return { key: "aiSetup.eta.minutes", params: { minutes, seconds: secondsPart } };
  return { key: "aiSetup.eta.hours", params: { hours, minutes: minutes % MINUTES_PER_HOUR } };
}

/** Error text with access tokens and API keys removed, for the technical details. */
export function sanitizeDetail(value) {
  return String(value ?? "")
    .replace(/Authorization:\s*Bearer\s+[^\s]+/gi, "Authorization: Bearer [redacted]")
    .replace(/--api-key\s+[^\s]+/gi, "--api-key [redacted]")
    .replace(/Bearer\s+[A-Za-z0-9._~+/-]+/g, "Bearer [redacted]");
}

// The backend's bracketed codes ("message [CODE]") and the rule that explains each.
const BACKEND_CODE_RULES = {
  DISK_SPACE: "DISK_SPACE",
  TIMEOUT: "TIMEOUT",
  NETWORK_OFFLINE: "NETWORK_OFFLINE",
  DNS_FAILURE: "NETWORK_OFFLINE",
  HTTP_404: "HTTP_404",
  HTTP_FAILURE: "HTTP_FAILURE",
  INCOMPLETE_DOWNLOAD: "INCOMPLETE_DOWNLOAD",
  CHECKSUM_MISMATCH: "SHA256_MISMATCH",
  FILE_WRITE_FAILED: "FILE_WRITE_FAILED",
  LLAMA_SERVER_EXITED: "LLAMA_SERVER_START_FAILED",
  LLAMA_SERVER_START_FAILED: "LLAMA_SERVER_START_FAILED",
  MODEL_VERIFICATION_FAILED: "MODEL_VERIFICATION_FAILED",
  MODEL_FILE_POSTCONDITION_FAILED: "MODEL_VERIFICATION_FAILED",
  RUNTIME_FILE_NOT_READABLE: "MODEL_VERIFICATION_FAILED",
};
const BACKEND_CODE_PATTERN = /\[([A-Z][A-Z0-9_]*)\]/g;
// For an error without a known code, checked in order; the first rule whose words appear in the
// lower-cased error decides.
const ERROR_RULES = [
  { code: "DISK_SPACE", name: "diskSpace", words: ["insufficient disk space", "free disk space", "disk_space"] },
  { code: "TIMEOUT", name: "timeout", words: ["timed out", "timeout"] },
  { code: "NETWORK_OFFLINE", name: "network", words: ["download request failed", "connect", "dns", "dns_failure", "network_offline"] },
  { code: "HTTP_404", name: "notFound", words: ["http_404", "not found"] },
  { code: "HTTP_FAILURE", name: "server", words: ["http ", "http_failure"] },
  { code: "INCOMPLETE_DOWNLOAD", name: "incomplete", words: ["download incomplete", "incomplete_download"] },
  { code: "SHA256_MISMATCH", name: "checksum", words: ["checksum", "sha-256", "sha256", "checksum_mismatch"] },
  { code: "FILE_WRITE_FAILED", name: "writeFailed", words: ["failed to write", "failed to create", "failed to sync", "failed to finalize", "file_write_failed"] },
  { code: "FILE_LOCKED", name: "fileLocked", words: ["being used", "access is denied", "lock", "file_locked"] },
  { code: "LLAMA_SERVER_START_FAILED", name: "startFailed", words: ["llama-server", "failed to spawn", "failed to become ready", "llama_server_start_failed"] },
  { code: "MODEL_VERIFICATION_FAILED", name: "verifyFailed", words: ["ai runtime files not found", "model verification", "model_verification_failed"] },
];
const ERROR_TEXT_KEYS = {
  diskSpace: { titleKey: "aiSetup.error.diskSpace.title", adviceKey: "aiSetup.error.diskSpace.advice" },
  timeout: { titleKey: "aiSetup.error.timeout.title", adviceKey: "aiSetup.error.timeout.advice" },
  network: { titleKey: "aiSetup.error.network.title", adviceKey: "aiSetup.error.network.advice" },
  notFound: { titleKey: "aiSetup.error.notFound.title", adviceKey: "aiSetup.error.notFound.advice" },
  server: { titleKey: "aiSetup.error.server.title", adviceKey: "aiSetup.error.server.advice" },
  incomplete: { titleKey: "aiSetup.error.incomplete.title", adviceKey: "aiSetup.error.incomplete.advice" },
  checksum: { titleKey: "aiSetup.error.checksum.title", adviceKey: "aiSetup.error.checksum.advice" },
  writeFailed: { titleKey: "aiSetup.error.writeFailed.title", adviceKey: "aiSetup.error.writeFailed.advice" },
  fileLocked: { titleKey: "aiSetup.error.fileLocked.title", adviceKey: "aiSetup.error.fileLocked.advice" },
  startFailed: { titleKey: "aiSetup.error.startFailed.title", adviceKey: "aiSetup.error.startFailed.advice" },
  verifyFailed: { titleKey: "aiSetup.error.verifyFailed.title", adviceKey: "aiSetup.error.verifyFailed.advice" },
};

/**
 * The kind of a failed setup and its plain explanation: { code, titleKey, adviceKey }. The code
 * is for the technical details; any error no rule knows is SETUP_FAILED.
 */
export function classifySetupError(errorText) {
  if (isAiSourceLockedError(errorText)) {
    return { code: "AI_SOURCE_LOCKED", titleKey: "error.aiSourceLocked", adviceKey: "aiSetup.error.aiSourceLocked.advice" };
  }
  const text = String(errorText ?? "");
  // A file name or an address inside the message must not decide, so a code goes first.
  const code = [...text.matchAll(BACKEND_CODE_PATTERN)]
    .map(([, name]) => name)
    .find((name) => Object.hasOwn(BACKEND_CODE_RULES, name));
  const rule = code
    ? ERROR_RULES.find((item) => item.code === BACKEND_CODE_RULES[code])
    : ERROR_RULES.find((item) => item.words.some((word) => text.toLowerCase().includes(word)));
  if (!rule) return { code: "SETUP_FAILED", titleKey: "aiSetup.error.failed.title", adviceKey: "aiSetup.error.failed.advice" };
  return { code: rule.code, ...ERROR_TEXT_KEYS[rule.name] };
}
