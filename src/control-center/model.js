// AI page: the local AI that translates games in plain words, with only the actions that apply
// (set up, start now, check again) and the model list; the cloud model choice of the Developer
// page's provider cards; and the technical runtime facts the Developer page shows.

import { clearTranslatedText, setTranslatedText, t } from "../i18n.js";
import {
  errorMessageText,
  isAiSourceLockedError,
  userFacingErrorMessage,
  userFacingErrorText,
  withComputeBackendLabel,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { setOptionalMessage, setOptionalTranslatedMessage, setStatusValue, statusColor } from "./dom.js";
import {
  activeAiSource,
  assignActiveAiSource,
  assignCloudHeartbeatState,
  cloudHeartbeatState,
  runningGeneration,
} from "./state.js";
import {
  loadedRuntimeModelName,
  loadRuntimeReadiness,
  modelRuntimeStatusErrorText,
  normalizeActiveAiSource,
  normalizeActiveModelSelection,
  normalizeModelCatalog,
  normalizeModelRuntimeStatus,
} from "./model-catalog.js";
import { hasLoadedRuntimeModel, localAiView, modelFacts, plainModelName } from "./ai-view.js";
import { refreshAppStorageStats } from "./settings.js";
import {
  CLOUD_PROVIDERS,
  cloudProviderConfigured,
  cloudProviderModelCache,
  refreshActiveAiSource,
  refreshSavedCloudProviderModels,
  renderActiveAiSource,
  renderAllCloudModelSelects,
  renderCloudKeyTestError,
} from "./cloud.js";
import { refreshDashboard } from "./dashboard.js";
import { refreshK4Gate } from "./k4-pipeline.js";
import { GENERATION_KNOWN } from "./game-card-state.js";
import { redrawKeepingFocus } from "./kotone-dialogue.js";
import { renderEngineChooser } from "./engine.js";

export const RUNTIME_START_BUTTON_SELECTOR = "#btn-reconnect"; // Legacy DOM id; the button starts the local AI now.
export let lastErrorMsg = "None";
let modelCatalogLoading = false;
let modelCatalogSnapshot = [];
// The model the AI page shows: the one chosen from the list, else the model translations use.
let selectedSetupModelId = null;
let activeModelId = null;
let chosenRuntimeStatus = null;
let runtimeStatusError = null;
let catalogError = null;
let runtimeReadiness = null;
let startInFlight = false;
let startError = null;
let modelRuntimeStatusRequest = 0;
const STARTING_GENERATION_STATUS = "starting";
const AI_HEADING_SELECTOR = "#ai-current-title";
const NOTICE_SELECTOR = "#model-catalog-error";
const RUNTIME_READINESS_TONES = {
  setup_required: "warning",
  installed_not_loaded: "warning",
  running: "success",
  health_failed: "error",
};

function isInstallableSetupModel(model) {
  return Boolean(model)
    && model.manifest_verification_state === "verified_production_manifest"
    && model.installability_state === "existing_setup_flow_available";
}

function chooseSelectedModel(models, persistedModelId) {
  const installableModels = models.filter(isInstallableSetupModel);
  return installableModels.find((model) => model.model_id === selectedSetupModelId)
    || installableModels.find((model) => model.model_id === persistedModelId)
    || null;
}

function chosenModel() {
  return modelCatalogSnapshot.find((model) => model.model_id === selectedSetupModelId) || null;
}

// A translation that is starting the local AI shows the AI as starting.
function translationStartsAi() {
  return runningGeneration.status === GENERATION_KNOWN
    && runningGeneration.generation?.status === STARTING_GENERATION_STATUS;
}

function currentAiView() {
  return localAiView({
    model: chosenModel(),
    runtimeStatus: chosenRuntimeStatus,
    checking: modelCatalogLoading,
    startInFlight,
    translationStarting: translationStartsAi(),
    catalogError: catalogError ? userFacingErrorText(catalogError) : null,
    statusError: runtimeStatusError ? userFacingErrorText(runtimeStatusError) : null,
    startError: startError ? userFacingErrorText(startError) : null,
  });
}

function setShown(element, shown) {
  element?.classList.toggle("hidden", !shown);
}

function factItem(fact) {
  const item = document.createElement("li");
  if (fact.badge) item.className = "cc-ai-badge";
  setTranslatedText(item, fact.key, fact.params);
  return item;
}

function renderAiOverview() {
  const model = chosenModel();
  const view = currentAiView();
  const name = document.querySelector("#ai-model-name");
  if (name) name.textContent = model ? plainModelName(model) : "—";
  document.querySelector("#ai-model-facts")?.replaceChildren(...(model ? modelFacts(model) : []).map(factItem));
  const state = document.querySelector("#ai-state");
  if (state) {
    state.dataset.tone = view.tone;
    setTranslatedText(state, view.stateKey);
  }
  if (view.reasonKey) setOptionalTranslatedMessage("#ai-state-reason", view.reasonKey, view.reasonParams);
  else setOptionalMessage("#ai-state-reason", "");
  const setup = document.querySelector("#btn-open-setup");
  if (setup) {
    setShown(setup, view.actions.setup);
    setTranslatedText(setup, view.setupKey);
    setup.classList.toggle("cc-btn-primary", view.setupPrimary);
    setup.classList.toggle("cc-btn-secondary", !view.setupPrimary);
  }
  setShown(document.querySelector(RUNTIME_START_BUTTON_SELECTOR), view.actions.start);
  setShown(document.querySelector("#btn-stop-ai"), view.actions.stop);
  setShown(document.querySelector("#btn-check-health"), view.actions.check);
}

function modelOption(model, selected) {
  const option = document.createElement("button");
  option.type = "button";
  option.className = "cc-model-option";
  option.id = `model-option-${model.model_id}`;
  option.setAttribute("role", "option");
  option.setAttribute("aria-selected", String(selected));
  option.dataset.modelId = model.model_id;
  const name = document.createElement("span");
  name.className = "cc-model-option-name";
  name.textContent = plainModelName(model);
  const meta = document.createElement("span");
  meta.className = "cc-model-option-meta";
  for (const fact of modelFacts(model, { installed: true })) {
    const part = document.createElement("span");
    if (fact.badge) part.className = "cc-ai-badge";
    setTranslatedText(part, fact.key, fact.params);
    meta.appendChild(part);
  }
  option.append(name, meta);
  return option;
}

// The model list: a compact listbox of the models that can be set up, opened from one button.
function renderModelCatalog() {
  const list = document.querySelector("#model-catalog-list");
  if (!list) return;
  list.replaceChildren();
  const installableModels = modelCatalogSnapshot.filter(isInstallableSetupModel);
  if (!installableModels.length) {
    if (catalogError) return;
    const empty = document.createElement("div");
    empty.className = "cc-empty-state";
    setTranslatedText(empty, modelCatalogLoading ? "ai.modelsLoading" : "ai.modelsEmpty");
    list.appendChild(empty);
    return;
  }

  const selectedModel = chosenModel();
  const label = document.createElement("span");
  label.className = "cc-field-label";
  label.id = "model-selector-label";
  setTranslatedText(label, "ai.picker");

  const picker = document.createElement("div");
  picker.className = "cc-model-picker";
  const button = document.createElement("button");
  button.id = "model-selector";
  button.type = "button";
  button.className = "cc-model-picker-button";
  button.setAttribute("aria-haspopup", "listbox");
  button.setAttribute("aria-expanded", "false");
  button.setAttribute("aria-labelledby", "model-selector-label model-selector");
  button.setAttribute("aria-describedby", "model-selector-help");
  if (selectedModel) button.textContent = plainModelName(selectedModel);
  else setTranslatedText(button, "ai.pickerPrompt");

  const listbox = document.createElement("div");
  listbox.className = "cc-model-listbox hidden";
  listbox.id = "model-selector-listbox";
  listbox.setAttribute("role", "listbox");
  listbox.setAttribute("aria-labelledby", "model-selector-label");
  listbox.tabIndex = -1;

  const selectedIndex = Math.max(0, installableModels.findIndex((model) => model.model_id === selectedSetupModelId));
  let activeIndex = selectedIndex;
  const optionButtons = installableModels.map((model, index) => {
    const option = modelOption(model, model.model_id === selectedSetupModelId);
    option.tabIndex = index === selectedIndex ? 0 : -1;
    option.addEventListener("click", () => {
      void selectSetupModel(model);
    });
    listbox.appendChild(option);
    return option;
  });

  function setListboxExpanded(expanded) {
    button.setAttribute("aria-expanded", String(expanded));
    listbox.classList.toggle("hidden", !expanded);
  }

  function focusOption(index) {
    activeIndex = (index + optionButtons.length) % optionButtons.length;
    optionButtons.forEach((option, optionIndex) => {
      option.tabIndex = optionIndex === activeIndex ? 0 : -1;
    });
    optionButtons[activeIndex]?.focus();
  }

  button.addEventListener("click", () => {
    const expanded = button.getAttribute("aria-expanded") === "true";
    setListboxExpanded(!expanded);
    if (!expanded) focusOption(activeIndex);
  });
  button.addEventListener("keydown", (event) => {
    if (event.key === "Enter" || event.key === " " || event.key === "ArrowDown") {
      event.preventDefault();
      setListboxExpanded(true);
      focusOption(event.key === "ArrowDown" ? activeIndex + 1 : activeIndex);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setListboxExpanded(true);
      focusOption(activeIndex - 1);
    } else if (event.key === "Escape") {
      setListboxExpanded(false);
    }
  });
  listbox.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      setListboxExpanded(false);
      button.focus();
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      focusOption(activeIndex + 1);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      focusOption(activeIndex - 1);
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      void selectSetupModel(installableModels[activeIndex]);
    }
  });

  picker.append(button, listbox);
  list.append(label, picker);
}

function renderLoadedRuntimeContext(status, models) {
  const contextEl = document.querySelector("#model-context");
  if (!contextEl) return;
  const loadedModel = hasLoadedRuntimeModel(status)
    ? models.find((model) => model.model_id === status.active_model.model_id)
    : null;
  if (loadedModel) {
    setTranslatedText(contextEl, "developer.tech.tokens", { count: loadedModel.context_window_tokens });
  } else {
    clearTranslatedText(contextEl);
    contextEl.textContent = "—";
  }
  contextEl.style.color = loadedModel ? statusColor("success") : "";
}

// The heartbeat of the selected cloud model, in place of the local runtime facts.
function renderCloudRuntimeState() {
  const isOk = cloudHeartbeatState.state === "ok";
  const isError = cloudHeartbeatState.state === "error";
  setStatusValue("#runtime-status", activeAiSource.source_kind, isError ? "warning" : "success");
  setStatusValue(
    "#model-api-health",
    cloudHeartbeatState.detail || t(cloudHeartbeatState.messageKey),
    isOk ? "success" : "warning",
  );
  setStatusValue("#model-state", `${activeAiSource.provider_label}: ${activeAiSource.display_name}`, isError ? "warning" : "success");
  setStatusValue("#model-keepalive", cloudHeartbeatState.state, isOk ? "success" : "warning");
}

// Developer page: the runtime facts as the backend reports them.
function renderTechnicalFacts() {
  const status = chosenRuntimeStatus;
  const setupTarget = document.querySelector("#model-setup-selection");
  if (setupTarget) setupTarget.textContent = chosenModel()?.display_name || "—";
  const modelName = document.querySelector("#model-name");
  if (modelName) modelName.textContent = loadedRuntimeModelName(status);
  renderLoadedRuntimeContext(status, modelCatalogSnapshot);
  renderActiveAiSource();
  if (activeAiSource.source_kind === "cloud") {
    renderCloudRuntimeState();
    return;
  }
  const readinessState = runtimeReadiness?.runtimeState || "—";
  setStatusValue(
    "#runtime-status",
    hasLoadedRuntimeModel(status) ? withComputeBackendLabel(readinessState, status.compute_backend) : readinessState,
    RUNTIME_READINESS_TONES[runtimeReadiness?.runtimeState] || "warning",
  );
  setStatusValue("#model-api-health", runtimeReadiness?.apiHealth || "—", runtimeReadiness?.healthOk ? "success" : "warning");
  const modelState = status
    ? `${status.loaded_state} / ${status.running_state} / ${status.health_state}`
    : runtimeStatusError ? modelRuntimeStatusErrorText(runtimeStatusError) : "—";
  setStatusValue("#model-state", modelState, status?.running_state === "running" ? "success" : "warning");
  setStatusValue("#model-keepalive", status?.provider_state || "—", status?.provider_state === "provider_ready" ? "success" : "warning");
}

/**
 * Draws the AI page and the Developer page's runtime facts from what this window last read. A
 * pressed button that the redraw hides gives keyboard focus to the AI section's heading.
 */
export function renderAiPage() {
  renderEngineChooser(document.querySelector("#ai-engine"), document.querySelector("#ai-local"));
  redrawKeepingFocus(() => {
    renderAiOverview();
    renderModelCatalog();
    renderTechnicalFacts();
  }, AI_HEADING_SELECTOR);
}

export async function selectCloudModel(providerKind, modelId) {
  if (!CLOUD_PROVIDERS.has(providerKind)) return;
  const select = document.querySelector(`[data-cloud-model-select="${providerKind}"]`);
  if (select) select.disabled = true;
  try {
    const payload = modelId
      ? await invoke("set_active_cloud_model", { providerKind, modelId })
      : await invoke("clear_active_ai_source");
    assignActiveAiSource(normalizeActiveAiSource(payload));
    setOptionalMessage("#cloud-provider-error", "");
    renderActiveAiSource();
    renderAllCloudModelSelects();
    if (activeAiSource.source_kind === "cloud") {
      await runActiveCloudHeartbeat(activeAiSource.provider_kind, activeAiSource.model_id);
    } else {
      assignCloudHeartbeatState({ state: "idle", providerKind: "", modelId: "", messageKey: "developer.tech.heartbeat.idle", detail: "" });
    }
    refreshK4Gate();
    await refreshModelStatus();
    await refreshDashboard();
  } catch (error) {
    if (isAiSourceLockedError(error)) {
      setOptionalTranslatedMessage("#cloud-provider-error", "error.aiSourceLocked");
    } else {
      renderCloudKeyTestError(providerKind, userFacingErrorText(error));
    }
    await refreshActiveAiSource();
  } finally {
    if (select) select.disabled = cloudProviderConfigured[providerKind] !== true;
  }
}

async function runActiveCloudHeartbeat(providerKind, modelId) {
  if (!providerKind || !modelId) return;
  assignCloudHeartbeatState({ state: "checking", providerKind, modelId, messageKey: "developer.tech.heartbeat.checking", detail: "" });
  renderTechnicalFacts();
  try {
    const heartbeatOk = await refreshSavedCloudProviderModels(providerKind);
    const models = cloudProviderModelCache[providerKind] || [];
    const modelStillAvailable = heartbeatOk && models.includes(modelId);
    assignCloudHeartbeatState({
      state: modelStillAvailable ? "ok" : "error",
      providerKind,
      modelId,
      messageKey: modelStillAvailable ? "developer.tech.heartbeat.ok" : "developer.tech.heartbeat.failed",
      detail: "",
    });
  } catch (error) {
    assignCloudHeartbeatState({
      state: "error",
      providerKind,
      modelId,
      messageKey: "developer.tech.heartbeat.failed",
      detail: error?.message || "",
    });
  }
  if (
    activeAiSource.source_kind === "cloud"
    && activeAiSource.provider_kind === providerKind
    && activeAiSource.model_id === modelId
  ) {
    renderTechnicalFacts();
  }
}

async function loadModelRuntimeStatusForModel(modelId) {
  return normalizeModelRuntimeStatus(await invoke("get_model_runtime_status_for_model", { modelId }));
}

// Reads the chosen model's runtime status; a newer read or a newer choice wins.
async function readChosenRuntimeStatus(requestId) {
  const model = chosenModel();
  let status = null;
  let error = null;
  if (model) {
    try {
      status = await loadModelRuntimeStatusForModel(model.model_id);
    } catch (err) {
      error = err;
    }
  }
  if (requestId !== modelRuntimeStatusRequest || chosenModel() !== model) return;
  chosenRuntimeStatus = status;
  runtimeStatusError = error;
}

/**
 * Chooses `model` from the list: it becomes the model translations use and the setup target,
 * and its runtime status is read. Choosing another model stops the running local AI.
 */
async function selectSetupModel(model) {
  if (!isInstallableSetupModel(model) || model.model_id === selectedSetupModelId) return;
  const previousSetupModelId = selectedSetupModelId;
  selectedSetupModelId = model.model_id;
  chosenRuntimeStatus = null;
  runtimeStatusError = null;
  startError = null;
  setOptionalMessage(NOTICE_SELECTOR, "");
  renderAiPage();
  document.querySelector("#model-selector")?.focus();

  const requestId = ++modelRuntimeStatusRequest;
  try {
    assignActiveAiSource(normalizeActiveAiSource(await invoke("clear_active_ai_source")));
    await invoke("set_active_model", { modelId: model.model_id });
    await invoke("set_runtime_setup_model", { modelId: model.model_id });
  } catch (err) {
    if (requestId !== modelRuntimeStatusRequest) return;
    // The backend refused or failed the switch, so the previous choice is read again.
    selectedSetupModelId = previousSetupModelId;
    setOptionalTranslatedMessage(NOTICE_SELECTOR, "ai.notice.chooseError", { reason: userFacingErrorMessage(err) });
    await refreshModelCatalog();
    return;
  }
  activeModelId = model.model_id;
  refreshK4Gate();
  renderActiveAiSource();
  renderAllCloudModelSelects();
  await readChosenRuntimeStatus(requestId);
  renderAiPage();
}

async function refreshModelCatalog() {
  if (modelCatalogLoading) return;
  modelCatalogLoading = true;
  const requestId = ++modelRuntimeStatusRequest;
  try {
    const [modelsPayload, activePayload] = await Promise.all([
      invoke("list_models"),
      invoke("get_active_model"),
    ]);
    modelCatalogSnapshot = normalizeModelCatalog(modelsPayload);
    activeModelId = normalizeActiveModelSelection(activePayload).model_id;
    catalogError = null;
  } catch (err) {
    console.error("Failed to load the model catalog:", err);
    catalogError = err;
  }
  selectedSetupModelId = chooseSelectedModel(modelCatalogSnapshot, activeModelId)?.model_id || null;
  renderAiPage();
  try {
    if (!catalogError) await readChosenRuntimeStatus(requestId);
  } finally {
    modelCatalogLoading = false;
  }
  if (requestId === modelRuntimeStatusRequest) renderAiPage();
}

export async function refreshModelStatus() {
  await refreshActiveAiSource();
  runtimeReadiness = await loadRuntimeReadiness();
  if (
    activeAiSource.source_kind === "cloud"
    && (
      cloudHeartbeatState.providerKind !== activeAiSource.provider_kind
      || cloudHeartbeatState.modelId !== activeAiSource.model_id
      || cloudHeartbeatState.state === "idle"
    )
  ) {
    await runActiveCloudHeartbeat(activeAiSource.provider_kind, activeAiSource.model_id);
  }
  await refreshModelCatalog();
}

export async function refreshModelAndStorageStatus() {
  const results = await Promise.allSettled([
    refreshModelStatus(),
    refreshAppStorageStats(),
  ]);
  for (const result of results) {
    if (result.status === "rejected") {
      console.error("Failed to refresh model/storage status:", result.reason);
    }
  }
}

/** Check again: reads the AI's state again and forgets the last failed start. */
export async function checkHealth() {
  startError = null;
  setOptionalMessage(NOTICE_SELECTOR, "");
  await refreshModelStatus();
}

/**
 * Opens the Local AI Setup window for the local model `modelId`, or brings it to the front. The
 * AI page, the add-game wizard's AI step and the Game page checklist all open it here; a refusal
 * throws the backend's model selection error.
 */
export async function openRuntimeSetupWindow(modelId) {
  await invoke("set_runtime_setup_model", { modelId });
  await invoke("open_runtime_setup_window", { modelId });
}

export async function openSetup() {
  const selectedModel = chosenModel();
  if (!isInstallableSetupModel(selectedModel)) {
    setOptionalTranslatedMessage(NOTICE_SELECTOR, "ai.notice.chooseModelFirst");
    return;
  }
  setOptionalMessage(NOTICE_SELECTOR, "");
  try {
    await openRuntimeSetupWindow(selectedModel.model_id);
  } catch (err) {
    console.error("Failed to open setup:", err);
    setOptionalTranslatedMessage(NOTICE_SELECTOR, "wizard.ai.setupError", { reason: userFacingErrorMessage(err) });
  }
}

/** Stop AI now: frees the graphics card and memory; the next translation starts the AI again. */
export async function stopLocalAi() {
  setOptionalMessage(NOTICE_SELECTOR, "");
  try {
    assignActiveAiSource(normalizeActiveAiSource(await invoke("clear_active_ai_source")));
  } catch (err) {
    setOptionalTranslatedMessage(NOTICE_SELECTOR, "ai.notice.stopError", { reason: userFacingErrorMessage(err) });
  }
  await refreshModelStatus();
  refreshK4Gate();
}

export async function startInstalledRuntime() {
  const selectedModel = chosenModel();
  if (!isInstallableSetupModel(selectedModel)) {
    setOptionalTranslatedMessage(NOTICE_SELECTOR, "ai.notice.chooseModelFirst");
    return;
  }
  setOptionalMessage(NOTICE_SELECTOR, "");
  startInFlight = true;
  startError = null;
  renderAiPage();
  try {
    await invoke("set_active_model", { modelId: selectedModel.model_id });
    await invoke("set_runtime_setup_model", { modelId: selectedModel.model_id });
    await invoke("start_installed_runtime");
  } catch (err) {
    startError = err;
    lastErrorMsg = `Could not start the local AI: ${errorMessageText(err)}`;
    console.error("Start runtime failed:", err);
  } finally {
    startInFlight = false;
  }
  await refreshModelStatus();
  refreshK4Gate();
}
