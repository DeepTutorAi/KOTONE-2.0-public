import {
  applyTranslations,
  clearTranslatedText,
  isSupportedUiLanguage,
  setTranslatedText,
  setUiLanguage,
  t,
} from "./i18n.js";
import { isRecord, normalizeAppSettings, userFacingPath } from "./control-center-profile-validation.js";
import { hasLoadedRuntimeModel, formatModelSize } from "./control-center/ai-view.js";
import { renderKotoneCompanion } from "./control-center/kotone-companion.js";
import { redrawKeepingFocus } from "./control-center/kotone-dialogue.js";
import {
  NO_PROGRESS,
  SETUP_PHASE,
  classifySetupError,
  etaText,
  sanitizeDetail,
  setupModelView,
  setupProgressView,
  setupScreen,
  setupStageKey,
  stoppedProgress,
} from "./setup-view.js";

const { invoke } = window.__TAURI__.core;
const { getCurrentWindow } = window.__TAURI__.window;
const { listen } = window.__TAURI__.event;

const appWindow = getCurrentWindow();

const el = {
  cancel: document.querySelector("#setup-cancel-btn"),
  start: document.querySelector("#setup-start-btn"),
  retry: document.querySelector("#setup-retry-btn"),
  finish: document.querySelector("#setup-finish-btn"),
  copy: document.querySelector("#setup-copy-btn"),
  companion: document.querySelector("#setup-companion"),
  stage: document.querySelector("#setup-stage"),
  progress: document.querySelector("#setup-progress"),
  bar: document.querySelector("#setup-progress-bar"),
  percent: document.querySelector("#setup-percent"),
  sizeRow: document.querySelector("#setup-size-row"),
  size: document.querySelector("#setup-size"),
  speedRow: document.querySelector("#setup-speed-row"),
  speed: document.querySelector("#setup-speed"),
  etaRow: document.querySelector("#setup-eta-row"),
  eta: document.querySelector("#setup-eta"),
  statusText: document.querySelector("#setup-status-text"),
  closeNote: document.querySelector("#setup-close-note"),
  notice: document.querySelector("#setup-notice"),
  modelName: document.querySelector("#setup-model-name"),
  modelSize: document.querySelector("#setup-model-size"),
  modelPlan: document.querySelector("#setup-model-plan"),
  currentModel: document.querySelector("#setup-current-model"),
  installTarget: document.querySelector("#setup-install-target"),
  runtimeExecutablePath: document.querySelector("#setup-runtime-executable-path"),
  modelFilePath: document.querySelector("#setup-model-file-path"),
  errorCard: document.querySelector("#setup-error-card"),
  errorTitle: document.querySelector("#setup-error-title"),
  errorAdvice: document.querySelector("#setup-error-advice"),
  errorStage: document.querySelector("#setup-error-stage"),
  errorCode: document.querySelector("#setup-error-code"),
  errorDetail: document.querySelector("#setup-error-detail"),
};

// Takes keyboard focus when a redraw hides the focused button, for example Pause or Try again.
const FOCUS_FALLBACK_SELECTOR = "#setup-progress-heading";
const COPIED_LABEL_MS = 1400;
const PERCENT_DECIMALS = 1;

// True from Install, Resume or Try again until the setup completes or its start_runtime_setup call ends.
let setupRunning = false;
let phase = SETUP_PHASE.READY;
let progress = NO_PROGRESS;
let setupError = null;
let lastTechnicalDetail = "";
let selectedSetupModel = null;
let modelContextFailed = false;
let developerMode = false;
// A text key shown when this window could not hand the user back to the Control Center.
let windowNoticeKey = null;

function setHidden(node, hidden) {
  node.classList.toggle("hidden", hidden);
}

function showText(node, key, params = {}) {
  setHidden(node, !key);
  if (key) setTranslatedText(node, key, params);
  else {
    clearTranslatedText(node);
    node.textContent = "";
  }
}

function scrollSetupToSummary() {
  const main = document.querySelector(".setup-main");
  const reset = () => {
    if (main) main.scrollTop = 0;
    document.documentElement.scrollTop = 0;
    document.body.scrollTop = 0;
    window.scrollTo(0, 0);
  };
  reset();
  requestAnimationFrame(reset);
  setTimeout(reset, 0);
}

function requireString(value, fieldName) {
  if (typeof value !== "string" || !value.trim()) {
    throw new Error(`Setup model payload missing ${fieldName}`);
  }
  return value;
}

function optionalString(value) {
  return typeof value === "string" ? value : null;
}

function optionalNumber(value) {
  if (value == null) return null;
  const number = Number(value);
  return Number.isFinite(number) && number >= 0 ? number : null;
}

function normalizeSetupModel(value) {
  if (!isRecord(value)) throw new Error("Setup model payload is invalid");
  return {
    model_id: requireString(value.model_id, "model_id"),
    display_name: requireString(value.display_name, "display_name"),
    quantization: optionalString(value.quantization),
    download_size_bytes: optionalNumber(value.download_size_bytes),
    installed_size_estimate_bytes: optionalNumber(value.installed_size_estimate_bytes),
    installation_state: requireString(value.installation_state, "installation_state"),
  };
}

function normalizeActiveModel(value) {
  if (!isRecord(value)) throw new Error("Setup active model payload is invalid");
  return {
    model_id: requireString(value.model_id, "active_model.model_id"),
    display_name: requireString(value.display_name, "active_model.display_name"),
  };
}

function normalizeSetupRuntimeStatus(value) {
  if (!isRecord(value)) throw new Error("Setup runtime status payload is invalid");
  return {
    active_model: normalizeActiveModel(value.active_model),
    loaded_state: requireString(value.loaded_state, "runtime_status.loaded_state"),
    running_state: requireString(value.running_state, "runtime_status.running_state"),
    health_state: requireString(value.health_state, "runtime_status.health_state"),
    provider_state: requireString(value.provider_state, "runtime_status.provider_state"),
  };
}

function loadedRuntimeNameFromStatus(status) {
  return hasLoadedRuntimeModel(status) ? status.active_model.display_name : "—";
}

function normalizeSetupModelContext(value) {
  if (!isRecord(value)) throw new Error("Setup model context payload is invalid");
  return {
    selected_model: normalizeSetupModel(value.selected_model),
    active_model: normalizeActiveModel(value.active_model),
    install_target_dir: requireString(value.install_target_dir, "install_target_dir"),
    runtime_executable_path: requireString(value.runtime_executable_path, "runtime_executable_path"),
    model_file_path: requireString(value.model_file_path, "model_file_path"),
  };
}

function renderSetupModelContext(context) {
  // The result and the error shown belong to the model they came from.
  if (!setupRunning && selectedSetupModel && selectedSetupModel.model_id !== context.selected_model.model_id) {
    phase = SETUP_PHASE.READY;
    progress = NO_PROGRESS;
    setupError = null;
    lastTechnicalDetail = "";
  }
  selectedSetupModel = context.selected_model;
  modelContextFailed = false;
  el.currentModel.textContent = "—";
  el.installTarget.textContent = userFacingPath(context.install_target_dir);
  el.runtimeExecutablePath.textContent = userFacingPath(context.runtime_executable_path);
  el.modelFilePath.textContent = userFacingPath(context.model_file_path);
  redraw();
}

async function loadSetupModelContext() {
  const context = normalizeSetupModelContext(await invoke("get_runtime_setup_model"));
  renderSetupModelContext(context);
  await refreshLoadedRuntimeReadout();
}

async function refreshLoadedRuntimeReadout() {
  try {
    const status = normalizeSetupRuntimeStatus(await invoke("get_model_runtime_status"));
    el.currentModel.textContent = loadedRuntimeNameFromStatus(status);
  } catch (_) {
    el.currentModel.textContent = "—";
  }
}

function renderModel() {
  if (!selectedSetupModel) {
    setTranslatedText(el.modelName, modelContextFailed ? "aiSetup.model.unavailable" : "aiSetup.model.loading");
    showText(el.modelSize, null);
    showText(el.modelPlan, null);
    return;
  }
  const view = setupModelView(selectedSetupModel);
  clearTranslatedText(el.modelName);
  el.modelName.textContent = view.name;
  showText(el.modelSize, view.sizeKey, view.sizeParams);
  showText(el.modelPlan, view.planKey);
}

function renderProgress(screen) {
  const { percent } = progress;
  const shown = screen.running || percent !== null;
  setHidden(el.progress, !shown);
  el.progress.classList.toggle("cc-progress-shell--indeterminate", shown && percent === null);
  el.progress.classList.toggle("cc-progress-shell--running", screen.running);
  const stage = t(screen.stageKey);
  const percentText = percent === null ? "" : percent.toFixed(PERCENT_DECIMALS);
  if (percent === null) el.progress.removeAttribute("aria-valuenow");
  else el.progress.setAttribute("aria-valuenow", String(Math.round(percent)));
  el.progress.setAttribute("aria-valuetext", percent === null ? stage : t("aiSetup.progress.value", { stage, percent: percentText }));
  el.bar.style.width = percent === null ? "" : `${percent}%`;
  el.percent.textContent = percent === null ? "" : `${percentText}%`;
  setHidden(el.percent, percent === null);

  const counted = progress.downloadedBytes !== null && progress.totalBytes !== null;
  showFact(el.sizeRow, el.size, counted
    ? { key: "aiSetup.progress.downloadedValue", params: { done: formatModelSize(progress.downloadedBytes), total: formatModelSize(progress.totalBytes) } }
    : null);
  showFact(el.speedRow, el.speed, progress.speedBps === null
    ? null
    : { key: "aiSetup.progress.speedValue", params: { speed: formatModelSize(progress.speedBps) } });
  showFact(el.etaRow, el.eta, etaText(progress.etaSeconds));
}

// A progress fact row shows only while the backend reports its value.
function showFact(row, value, text) {
  setHidden(row, !text);
  showText(value, text?.key ?? null, text?.params);
}

function renderError() {
  setHidden(el.errorCard, !setupError);
  if (!setupError) return;
  setTranslatedText(el.errorTitle, setupError.titleKey);
  setTranslatedText(el.errorAdvice, setupError.adviceKey);
  setTranslatedText(el.errorStage, setupStageKey(setupError.phase));
  el.errorCode.textContent = setupError.code;
  el.errorDetail.textContent = lastTechnicalDetail;
}

function renderActions(actions) {
  setHidden(el.start, !actions.start);
  if (actions.start) {
    setTranslatedText(el.start, actions.start.labelKey);
    el.start.disabled = actions.start.disabled;
    el.start.classList.toggle("cc-btn-primary", actions.start.primary);
    el.start.classList.toggle("cc-btn-secondary", !actions.start.primary);
  }
  setHidden(el.cancel, !actions.cancelKey);
  if (actions.cancelKey) setTranslatedText(el.cancel, actions.cancelKey);
  setHidden(el.retry, !actions.retry);
  setHidden(el.finish, !actions.finish);
  setHidden(el.copy, !actions.copy);
}

function render() {
  const screen = setupScreen(phase, { developerMode });
  renderKotoneCompanion(el.companion, screen.companion);
  el.stage.dataset.tone = screen.tone;
  setTranslatedText(el.stage, screen.stageKey);
  renderProgress(screen);
  showText(el.statusText, screen.statusKey);
  setHidden(el.closeNote, !screen.closeNote);
  renderModel();
  renderError();
  renderActions(screen.actions);
  showText(el.notice, windowNoticeKey);
}

function redraw() {
  redrawKeepingFocus(render, FOCUS_FALLBACK_SELECTOR);
  // Focus that waited on the progress heading moves on to Finish once the setup is done.
  if (phase === SETUP_PHASE.DONE && document.activeElement === document.querySelector(FOCUS_FALLBACK_SELECTOR)) {
    el.finish.focus();
  }
}

// Theme, language and developer mode come from the saved app settings, as in the Control Center.
function applyAppearance(settings) {
  const root = document.documentElement;
  if (settings.theme === "system") delete root.dataset.theme;
  else root.dataset.theme = settings.theme;
  setUiLanguage(settings.ui_language);
  root.lang = settings.ui_language;
  developerMode = settings.developer_mode;
  document.querySelectorAll("[data-developer-only]").forEach((element) => {
    element.classList.toggle("hidden", !developerMode);
  });
  applyTranslations(document);
  redraw();
}

async function refreshAppearance() {
  try {
    applyAppearance(normalizeAppSettings(await invoke("get_app_settings")));
  } catch (err) {
    // theme-boot.js already applied the theme and language saved by the Control Center.
    console.warn("[Kotone] Setup window settings could not be read; the saved appearance stays:", err);
  }
}

function updateProgress(payload) {
  // Events after this window's setup call ended are late copies of a run that already stopped.
  if (!setupRunning) return;
  // A pause keeps the percent and amount of the download it stopped.
  if (payload.status === "paused") {
    setPausedUi();
    return;
  }
  const view = setupProgressView(payload);
  phase = view.phase;
  progress = view;
  if (payload.status === "completed") {
    setupRunning = false;
    void refreshLoadedRuntimeReadout();
    scrollSetupToSummary();
  }
  redraw();
}

function showError(error) {
  setupRunning = false;
  const detail = sanitizeDetail(error);
  const classified = classifySetupError(detail);
  setupError = { ...classified, phase };
  lastTechnicalDetail = [
    `Category: ${classified.code}`,
    `Stage: ${phase}`,
    `Detail: ${detail}`,
  ].join("\n");
  phase = SETUP_PHASE.PROBLEM;
  progress = stoppedProgress(progress);
  redraw();
}

function setRunningUi() {
  setupRunning = true;
  phase = SETUP_PHASE.PREPARING;
  progress = NO_PROGRESS;
  setupError = null;
  windowNoticeKey = null;
  redraw();
}

function setPausedUi() {
  setupRunning = false;
  phase = SETUP_PHASE.PAUSED;
  progress = stoppedProgress(progress);
  redraw();
}

async function startSetup() {
  if (setupRunning) {
    // Pause works only while a download runs; a press that reached the button before then, such
    // as the second click of a double-click on Install, does nothing.
    const pause = setupScreen(phase).actions.start;
    if (!pause || pause.disabled) return;
    try {
      await invoke("pause_runtime_setup");
    } catch (err) {
      console.error("Failed to pause setup:", err);
    }
    return;
  }
  setRunningUi();
  try {
    if (!selectedSetupModel) {
      await loadSetupModelContext();
    }
    await invoke("start_runtime_setup", { modelId: selectedSetupModel.model_id });
  } catch (error) {
    if (error === "PAUSED" || (typeof error === "string" && error.includes("PAUSED"))) {
      setPausedUi();
    } else {
      showError(error);
    }
  }
}

// Hides this window and shows the Control Center; a running setup keeps running.
async function returnToControlCenter() {
  try {
    await invoke("show_control_center");
    await appWindow.hide();
    windowNoticeKey = null;
  } catch (err) {
    console.error("Failed to return to Control Center:", err);
    windowNoticeKey = "aiSetup.returnFailed";
  }
  redraw();
}

async function finishSetup() {
  try {
    await invoke("finish_runtime_setup");
  } catch (err) {
    console.error("Failed to finish setup:", err);
    windowNoticeKey = "aiSetup.returnFailed";
    redraw();
  }
}

async function copyTechnicalDetails() {
  if (!lastTechnicalDetail) return;
  await navigator.clipboard.writeText(lastTechnicalDetail);
  setTranslatedText(el.copy, "aiSetup.action.copied");
  setTimeout(() => {
    setTranslatedText(el.copy, "aiSetup.action.copyDetails");
  }, COPIED_LABEL_MS);
}

listen("runtime-setup-progress", (event) => updateProgress(event.payload || {}));
listen("runtime-setup-model-changed", (event) => {
  try {
    const context = normalizeSetupModelContext(event.payload || {});
    // A running setup keeps showing the model it installs; another model is shown once it ends.
    if (!setupRunning || context.selected_model.model_id === selectedSetupModel?.model_id) {
      renderSetupModelContext(context);
    }
    refreshLoadedRuntimeReadout();
  } catch (err) {
    console.error("Failed to update setup model context:", err);
  }
  // The window is shown again: the language or theme may have changed while it was hidden.
  void refreshAppearance();
});
// Settings change in the Control Center, so they are read again whenever this window gets focus.
window.addEventListener("focus", () => {
  void refreshAppearance();
});

el.cancel.addEventListener("click", returnToControlCenter);
el.start.addEventListener("click", startSetup);
el.retry.addEventListener("click", startSetup);
el.finish.addEventListener("click", finishSetup);
el.copy.addEventListener("click", copyTechnicalDetails);

// First paint in the language theme-boot.js read from the Control Center's saved copy.
const bootLanguage = document.documentElement.lang;
if (isSupportedUiLanguage(bootLanguage)) setUiLanguage(bootLanguage);
applyTranslations(document);
render();

window.addEventListener("DOMContentLoaded", async () => {
  // Guarantee window capabilities and state on startup
  try {
    await appWindow.setIgnoreCursorEvents(false);
    await appWindow.setFocusable(true);
    await appWindow.setFocus();
    await appWindow.show();
    await appWindow.center();
  } catch (err) {
    console.error("Failed to initialize setup window capabilities:", err);
  }

  await refreshAppearance();
  try {
    await loadSetupModelContext();
  } catch (err) {
    modelContextFailed = true;
    showError(err);
  }
});
