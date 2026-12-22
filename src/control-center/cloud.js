// Cloud provider keys and curated models, the active AI source label and the cloud chat test
// provider and model lists.

import { setTranslatedAttribute, setTranslatedText } from "../i18n.js";
import {
  activeAiSourceLabel,
  normalizeCloudProviderKeyTestResult,
  normalizeConfiguredCloudProviderList,
  savedCloudKeyKeptText,
  userFacingErrorMessage,
  userFacingErrorText,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import {
  appendTranslatedMeta,
  labelFor,
  setOptionalMessage,
  setOptionalTranslatedMessage,
  statusColor,
} from "./dom.js";
import { activeAiSource, assignActiveAiSource } from "./state.js";
import { normalizeActiveAiSource, normalizeCuratedCloudCatalog } from "./model-catalog.js";
import { updateCloudChatReadyState } from "./chat-test.js";

const CLOUD_PROVIDER_IDS = ["openai", "gemini", "deepseek", "qwen", "claude"];
export const CLOUD_PROVIDERS = new Set(CLOUD_PROVIDER_IDS);
const CLOUD_NONE_VALUE = "";

export const cloudProviderConfigured = Object.fromEntries(
  CLOUD_PROVIDER_IDS.map((providerKind) => [providerKind, false]),
);
const cloudProviderCatalog = Object.fromEntries(
  CLOUD_PROVIDER_IDS.map((providerKind) => [providerKind, []]),
);
// Selectable model IDs after a provider key is validated. Values come from the
// curated K3 brief catalog, not the provider's noisy /models response.
export const cloudProviderModelCache = Object.fromEntries(
  CLOUD_PROVIDER_IDS.map((providerKind) => [providerKind, []]),
);

function cloudKeyTestStatusState(status) {
  if (status === "passed") return "complete";
  if (status === "failed" || status === "provider_unreachable") return "error";
  return "unknown";
}

// Text keys for the key check states (cloud_provider_smoke.rs CloudProviderAuthStatus) and the
// check that is running.
const KEY_TEST_STATUS_KEYS = {
  testing: "developer.cloud.status.testing",
  passed: "developer.cloud.status.passed",
  failed: "developer.cloud.status.failed",
  unverified: "developer.cloud.status.unverified",
  rate_limited: "developer.cloud.status.rateLimited",
  provider_unreachable: "developer.cloud.status.providerUnreachable",
};

// A state this window does not know is shown as the backend reports it.
function keyTestStatusText(status) {
  return Object.hasOwn(KEY_TEST_STATUS_KEYS, status) ? { key: KEY_TEST_STATUS_KEYS[status] } : { text: labelFor(status) };
}

function showStatusText(element, value) {
  if (value.key) setTranslatedText(element, value.key, value.params);
  else {
    element.removeAttribute("data-i18n");
    element.textContent = value.text;
  }
}

function setCloudKeyTestStatus(providerKind, status) {
  const badge = document.querySelector(`[data-cloud-status="${providerKind}"]`);
  if (!badge) return;
  badge.dataset.state = cloudKeyTestStatusState(status);
  showStatusText(badge, keyTestStatusText(status));
}

function renderCloudKeyTestDetails(providerKind, result) {
  setCloudKeyTestStatus(providerKind, result.auth_status);
  const list = document.querySelector(`[data-cloud-result="${providerKind}"]`);
  if (!list) return;
  list.replaceChildren();
  appendTranslatedMeta(list, "developer.cloud.result.status", keyTestStatusText(result.auth_status));
  appendTranslatedMeta(list, "developer.cloud.result.endpoint", { text: result.tested_endpoint_or_model });
  appendTranslatedMeta(list, "developer.cloud.result.reachable", { key: result.reachable ? "developer.cloud.yes" : "developer.cloud.no" });
  appendTranslatedMeta(
    list,
    "developer.cloud.result.latency",
    Number.isFinite(result.latency_ms) ? { key: "developer.cloud.latencyValue", params: { ms: Math.round(result.latency_ms) } } : { text: "\u2014" },
  );
  appendTranslatedMeta(list, "developer.cloud.result.usage", result.usage_summary ? { text: result.usage_summary } : { key: "developer.cloud.usageNone" });
  appendTranslatedMeta(list, "developer.cloud.result.models", { text: String(result.available_model_ids.length) });
  appendTranslatedMeta(list, "developer.cloud.result.key", { text: result.key_fingerprint });
  if (result.sanitized_error_code) appendTranslatedMeta(list, "developer.cloud.result.errorCode", { text: result.sanitized_error_code });
  if (result.sanitized_error_message) appendTranslatedMeta(list, "developer.cloud.result.error", { text: result.sanitized_error_message });
}

/** Shows a failed key check for `providerKind`: `message` is the error text, or { key, params }. */
export function renderCloudKeyTestError(providerKind, message) {
  setCloudKeyTestStatus(providerKind, "failed");
  const list = document.querySelector(`[data-cloud-result="${providerKind}"]`);
  if (!list) return;
  list.replaceChildren();
  appendTranslatedMeta(list, "developer.cloud.result.status", keyTestStatusText("failed"));
  const error = typeof message === "string"
    ? (message ? { text: message } : { key: "developer.cloud.testFailed" })
    : message;
  appendTranslatedMeta(list, "developer.cloud.result.error", error);
}

function getCuratedCloudModels(providerKind) {
  return Array.isArray(cloudProviderCatalog[providerKind]) ? cloudProviderCatalog[providerKind] : [];
}

function getCuratedCloudModelIds(providerKind) {
  return getCuratedCloudModels(providerKind).map((model) => model.model_id);
}

function findCuratedCloudModel(providerKind, modelId) {
  return getCuratedCloudModels(providerKind).find((model) => model.model_id === modelId) || null;
}

function cloudModelDisplayName(providerKind, modelId) {
  return findCuratedCloudModel(providerKind, modelId)?.display_name || modelId;
}

function cacheCloudProviderModels(providerKind, configured) {
  cloudProviderModelCache[providerKind] = configured ? getCuratedCloudModelIds(providerKind) : [];
  renderCloudModelSelect(providerKind);
  populateCloudChatTestProviderOptions();
}

// The eye button's pressed state shows whether the typed key is visible.
export function toggleCloudKeyVisibility(providerKind) {
  const input = document.querySelector(`[data-cloud-key-input="${providerKind}"]`);
  const toggle = document.querySelector(`[data-cloud-key-toggle="${providerKind}"]`);
  if (!input || !toggle) return;
  const nowVisible = input.type === "password";
  input.type = nowVisible ? "text" : "password";
  toggle.setAttribute("aria-pressed", nowVisible ? "true" : "false");
  setTranslatedAttribute(toggle, "title", nowVisible ? "developer.cloud.hideKey" : "developer.cloud.showKey");
}

function resetCloudKeyVisibility(providerKind) {
  const input = document.querySelector(`[data-cloud-key-input="${providerKind}"]`);
  const toggle = document.querySelector(`[data-cloud-key-toggle="${providerKind}"]`);
  if (input) input.type = "password";
  if (toggle) {
    toggle.setAttribute("aria-pressed", "false");
    setTranslatedAttribute(toggle, "title", "developer.cloud.showKey");
  }
}

function setCloudKeyEntryVisible(providerKind, visible) {
  const card = document.querySelector(`[data-cloud-provider-card="${providerKind}"]`);
  const row = card?.querySelector(".cc-cloud-key-row");
  const saveBtn = document.querySelector(`[data-cloud-save-provider="${providerKind}"]`);
  const input = document.querySelector(`[data-cloud-key-input="${providerKind}"]`);
  if (row) row.classList.toggle("hidden", !visible);
  if (saveBtn) saveBtn.classList.toggle("hidden", !visible);
  if (!visible && input) input.value = "";
  if (!visible) resetCloudKeyVisibility(providerKind);
}

function setCloudProviderConfiguredUi(providerKind, configured, keyFingerprint) {
  cloudProviderConfigured[providerKind] = Boolean(configured);
  setCloudKeyEntryVisible(providerKind, !configured);
  const removeBtn = document.querySelector(`[data-cloud-remove-provider="${providerKind}"]`);
  if (removeBtn) {
    removeBtn.disabled = !configured;
    setTranslatedAttribute(removeBtn, "title", configured ? "developer.cloud.removeTitle" : "developer.cloud.removeTitleNoKey");
  }
  const badge = document.querySelector(`[data-cloud-status="${providerKind}"]`);
  if (badge) {
    badge.dataset.state = configured ? "complete" : "unknown";
    setTranslatedText(badge, configured ? "developer.cloud.configured" : "developer.cloud.notConfigured");
  }
  const chip = document.querySelector(`[data-cloud-key-chip="${providerKind}"]`);
  if (chip) {
    if (configured && keyFingerprint) {
      setTranslatedText(chip, "developer.cloud.savedKey", { fingerprint: keyFingerprint });
      chip.classList.remove("hidden");
    } else {
      hideKeyChip(chip);
    }
  }
  renderCloudModelSelect(providerKind);
}

function hideKeyChip(chip) {
  chip.removeAttribute("data-i18n");
  chip.textContent = "";
  chip.classList.add("hidden");
}

// A saved key that could not be read is neither configured nor missing, so no key action is offered.
function setCloudProviderKeyUnreadableUi(providerKind) {
  cloudProviderConfigured[providerKind] = false;
  setCloudKeyEntryVisible(providerKind, false);
  const removeBtn = document.querySelector(`[data-cloud-remove-provider="${providerKind}"]`);
  if (removeBtn) {
    removeBtn.disabled = true;
    setTranslatedAttribute(removeBtn, "title", "developer.cloud.keyUnreadable");
  }
  const badge = document.querySelector(`[data-cloud-status="${providerKind}"]`);
  if (badge) {
    badge.dataset.state = "error";
    setTranslatedText(badge, "developer.cloud.keyUnreadable");
  }
  const chip = document.querySelector(`[data-cloud-key-chip="${providerKind}"]`);
  if (chip) hideKeyChip(chip);
  cacheCloudProviderModels(providerKind, false);
}

export function renderActiveAiSource(source = activeAiSource) {
  const label = document.querySelector("#active-ai-source");
  if (!label) return;
  label.textContent = activeAiSourceLabel(source);
  const active = source.source_kind === "local" || source.source_kind === "cloud";
  label.style.color = statusColor(active ? "success" : "warning");
}

export async function refreshActiveAiSource() {
  try {
    assignActiveAiSource(normalizeActiveAiSource(await invoke("get_active_ai_source")));
  } catch (error) {
    console.warn("Failed to load active AI source:", error);
    assignActiveAiSource({ source_kind: "none" });
  }
  renderActiveAiSource();
  renderAllCloudModelSelects();
}

export function renderAllCloudModelSelects() {
  for (const providerKind of CLOUD_PROVIDER_IDS) renderCloudModelSelect(providerKind);
}

function renderCloudModelSelect(providerKind) {
  const select = document.querySelector(`[data-cloud-model-select="${providerKind}"]`);
  if (!select) return;
  const configured = cloudProviderConfigured[providerKind] === true;
  const models = getCuratedCloudModels(providerKind);
  const activeModelId = activeAiSource.source_kind === "cloud"
    && activeAiSource.provider_kind === providerKind
    ? activeAiSource.model_id
    : CLOUD_NONE_VALUE;

  select.innerHTML = "";
  const noneOption = document.createElement("option");
  noneOption.value = CLOUD_NONE_VALUE;
  setTranslatedText(noneOption, "developer.cloud.none");
  select.append(noneOption);

  for (const model of models) {
    const option = document.createElement("option");
    option.value = model.model_id;
    option.textContent = model.display_name || model.model_id;
    select.append(option);
  }

  select.disabled = !configured;
  select.value = configured && models.some((model) => model.model_id === activeModelId)
    ? activeModelId
    : CLOUD_NONE_VALUE;
  setTranslatedAttribute(select, "title", configured ? "developer.cloud.selectTitle" : "developer.cloud.selectTitleNoKey");
}

async function refreshConfiguredCloudProviders() {
  let statuses;
  try {
    statuses = normalizeConfiguredCloudProviderList(await invoke("list_configured_cloud_providers"));
  } catch (err) {
    console.warn("Failed to load configured cloud providers:", err);
    for (const providerKind of CLOUD_PROVIDER_IDS) setCloudProviderKeyUnreadableUi(providerKind);
    setOptionalTranslatedMessage("#cloud-provider-error", "developer.cloud.loadError", { reason: userFacingErrorMessage(err) });
    return;
  }
  setOptionalMessage("#cloud-provider-error", "");
  const refreshes = [];
  for (const status of statuses) {
    setCloudProviderConfiguredUi(status.provider_kind, status.configured, status.key_fingerprint);
    cacheCloudProviderModels(status.provider_kind, status.configured);
    if (status.configured && CLOUD_PROVIDERS.has(status.provider_kind)) {
      refreshes.push(refreshSavedCloudProviderModels(status.provider_kind));
    }
  }
  if (refreshes.length) await Promise.allSettled(refreshes);
  await refreshActiveAiSource();
  populateCloudChatTestProviderOptions();
}

// A saved key is only ever removed by the Remove button; a failed check keeps it and offers replacement.
export async function refreshSavedCloudProviderModels(providerKind) {
  if (!CLOUD_PROVIDERS.has(providerKind)) return false;
  try {
    setCloudKeyTestStatus(providerKind, "testing");
    const payload = await invoke("refresh_saved_cloud_provider_models", { providerKind });
    const result = normalizeCloudProviderKeyTestResult(payload);
    renderCloudKeyTestDetails(providerKind, result);
    cacheCloudProviderModels(providerKind, result.auth_status === "passed");
    const keptText = savedCloudKeyKeptText(result);
    if (keptText) {
      const list = document.querySelector(`[data-cloud-result="${providerKind}"]`);
      if (list) appendTranslatedMeta(list, "developer.cloud.result.savedKey", keptText);
      setCloudKeyEntryVisible(providerKind, true);
    }
    return result.auth_status === "passed";
  } catch (error) {
    cacheCloudProviderModels(providerKind, false);
    renderCloudKeyTestError(providerKind, userFacingErrorText(error));
    return false;
  }
}

async function refreshCloudProviderCatalog() {
  try {
    const providers = normalizeCuratedCloudCatalog(await invoke("list_curated_cloud_models"));
    for (const provider of providers) {
      if (!CLOUD_PROVIDERS.has(provider.provider_kind)) continue;
      cloudProviderCatalog[provider.provider_kind] = provider.models;
      cacheCloudProviderModels(provider.provider_kind, cloudProviderConfigured[provider.provider_kind] === true);
    }
  } catch (error) {
    console.warn("Failed to load curated cloud model catalog:", error);
  }
}

export async function refreshCloudProviderControls() {
  await refreshCloudProviderCatalog();
  await refreshConfiguredCloudProviders();
}

export async function saveCloudProviderKey(providerKind) {
  if (!CLOUD_PROVIDERS.has(providerKind)) return;
  const input = document.querySelector(`[data-cloud-key-input="${providerKind}"]`);
  const saveButton = document.querySelector(`[data-cloud-save-provider="${providerKind}"]`);
  const apiKey = input?.value?.trim() || "";
  if (!apiKey) {
    renderCloudKeyTestError(providerKind, { key: "developer.cloud.keyRequired" });
    return;
  }

  setCloudKeyTestStatus(providerKind, "testing");
  if (saveButton) saveButton.disabled = true;
  try {
    const payload = await invoke("save_cloud_provider_api_key", { providerKind, apiKey });
    const result = normalizeCloudProviderKeyTestResult(payload);
    const passed = result.auth_status === "passed";
    renderCloudKeyTestDetails(providerKind, result);
    if (passed || !cloudProviderConfigured[providerKind]) {
      setCloudProviderConfiguredUi(providerKind, passed, result.key_fingerprint);
      cacheCloudProviderModels(providerKind, passed);
    } else {
      const list = document.querySelector(`[data-cloud-result="${providerKind}"]`);
      if (list) appendTranslatedMeta(list, "developer.cloud.result.savedKey", { key: "developer.cloud.keyNotReplaced" });
    }
  } catch (error) {
    renderCloudKeyTestError(providerKind, userFacingErrorText(error));
  } finally {
    if (input) input.value = "";
    if (saveButton) saveButton.disabled = false;
    resetCloudKeyVisibility(providerKind);
  }
}

export async function removeCloudProviderKey(providerKind) {
  if (!CLOUD_PROVIDERS.has(providerKind)) return;
  const removeButton = document.querySelector(`[data-cloud-remove-provider="${providerKind}"]`);
  if (removeButton) removeButton.disabled = true;
  try {
    await invoke("remove_cloud_provider_api_key", { providerKind });
    cacheCloudProviderModels(providerKind, false);
    setCloudProviderConfiguredUi(providerKind, false, null);
    document.querySelector(`[data-cloud-result="${providerKind}"]`)?.replaceChildren();
    await refreshActiveAiSource();
    populateCloudChatTestProviderOptions();
  } catch (error) {
    renderCloudKeyTestError(providerKind, userFacingErrorText(error));
    if (removeButton) removeButton.disabled = false;
  }
}

export function populateCloudChatTestProviderOptions() {
  const select = document.querySelector("#cloud-chat-test-provider");
  if (!select) return;
  const previousValue = select.value;
  select.innerHTML = "";

  const placeholder = document.createElement("option");
  placeholder.value = "";
  const available = Object.entries(cloudProviderModelCache).filter(([, models]) => models.length > 0);
  setTranslatedText(placeholder, available.length ? "developer.chat.chooseProvider" : "developer.chat.noProvider");
  select.append(placeholder);

  for (const [providerKind, models] of available) {
    const option = document.createElement("option");
    option.value = providerKind;
    setTranslatedText(option, "developer.chat.providerOption", { provider: labelFor(providerKind), count: models.length });
    select.append(option);
  }

  select.value = available.some(([kind]) => kind === previousValue) ? previousValue : "";
  onCloudChatTestProviderChange();
}

export function onCloudChatTestProviderChange() {
  const providerSelect = document.querySelector("#cloud-chat-test-provider");
  const modelSelect = document.querySelector("#cloud-chat-test-model");
  const providerKind = providerSelect?.value || "";
  const models = cloudProviderModelCache[providerKind] || [];
  const previousModel = modelSelect?.value || "";

  if (!modelSelect) return;
  modelSelect.innerHTML = "";
  const placeholder = document.createElement("option");
  placeholder.value = "";
  setTranslatedText(placeholder, providerKind ? "developer.chat.chooseModel" : "developer.chat.chooseProviderFirst");
  modelSelect.append(placeholder);
  for (const modelId of models) {
    const option = document.createElement("option");
    option.value = modelId;
    option.textContent = cloudModelDisplayName(providerKind, modelId);
    modelSelect.append(option);
  }
  if (models.length > 0) {
    modelSelect.value = models.includes(previousModel) ? previousModel : models[0];
  }
  modelSelect.disabled = models.length === 0;

  updateCloudChatReadyState();
}
