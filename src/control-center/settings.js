// Appearance (theme, UI language, developer mode), app settings, storage readout, mini mode,
// cached text removal and third-party notices.

import { applyTranslations, setUiLanguage, t, uiLanguage } from "../i18n.js";
import {
  appSettingsUpdate,
  clearCacheResultText,
  isRecord,
  normalizeAppSettings,
  sqliteStorageStatusText,
  userFacingErrorMessage,
  userFacingPath,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { setOptionalMessage, setOptionalTranslatedMessage, setText } from "./dom.js";
import { appSettings, assignAppSettings } from "./state.js";
import {
  optionalCatalogNumber,
  optionalCatalogString,
  requireCatalogBoolean,
  requireCatalogNumber,
  requireCatalogString,
} from "./model-catalog.js";
import { DEVELOPER_PAGES, navigateTo } from "./navigation.js";
import { askKotone, restoreFocus } from "./kotone-dialogue.js";

let appStorageRefreshSeq = 0;
// The last storage readout, so a language switch draws it again without reading it again.
// While `checking`, the values of the previous readout stay shown.
let appStorage = { checking: true, stats: null, diagnostics: null };
const APPEARANCE_STORAGE_KEYS = { theme: "kotone.theme", uiLanguage: "kotone.uiLanguage" };
// Draws again every view that sets text or labels from script; the entry module registers it.
let redrawAfterLanguageChange;

export function setLanguageRedraw(redraw) {
  redrawAfterLanguageChange = redraw;
}

// The saved copy lets theme-boot.js paint the next window in the right theme before
// settings load; SQLite stays the source of truth.
function rememberAppearance(settings) {
  try {
    localStorage.setItem(APPEARANCE_STORAGE_KEYS.theme, settings.theme);
    localStorage.setItem(APPEARANCE_STORAGE_KEYS.uiLanguage, settings.ui_language);
  } catch (err) {
    console.warn("[Kotone] Appearance could not be remembered for the next window:", err);
  }
}

function applyDeveloperMode(enabled) {
  document.querySelectorAll("[data-developer-only]").forEach((element) => {
    element.classList.toggle("hidden", !enabled);
  });
  const activePage = document.querySelector(".cc-page.active")?.id?.replace(/^page-/, "");
  if (!enabled && DEVELOPER_PAGES.includes(activePage)) navigateTo("library");
}

function applyAppearance(settings) {
  const root = document.documentElement;
  if (settings.theme === "system") delete root.dataset.theme;
  else root.dataset.theme = settings.theme;
  const languageChanged = uiLanguage() !== settings.ui_language;
  setUiLanguage(settings.ui_language);
  root.lang = settings.ui_language;
  applyTranslations(document);
  applyDeveloperMode(settings.developer_mode);
  rememberAppearance(settings);
  if (languageChanged) redrawAfterLanguageChange();
}

function formatStorageBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes < 0) return "\u2014";
  if (bytes === 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(unit === 0 ? 0 : 1)} ${units[unit]}`;
}

function normalizeAppStorageStats(value) {
  if (!isRecord(value)) throw new Error("Backend app storage payload is invalid");
  const payloadName = "app storage";
  return {
    app_local_data_dir: requireCatalogString(value.app_local_data_dir, "app_local_data_dir", payloadName),
    total_bytes: requireCatalogNumber(value.total_bytes, "total_bytes", payloadName),
    ai_runtime_bytes: requireCatalogNumber(value.ai_runtime_bytes, "ai_runtime_bytes", payloadName),
    model_bytes: requireCatalogNumber(value.model_bytes, "model_bytes", payloadName),
    translation_cache_bytes: requireCatalogNumber(value.translation_cache_bytes, "translation_cache_bytes", payloadName),
    skipped_entries: requireCatalogNumber(value.skipped_entries, "skipped_entries", payloadName),
  };
}

function normalizeAppStorageDiagnostics(value) {
  if (!isRecord(value) || !isRecord(value.cache)) {
    throw new Error("Backend app storage diagnostics payload is invalid");
  }
  const cache = value.cache;
  const payloadName = "app storage diagnostics";
  return {
    app_local_data_dir: requireCatalogString(value.app_local_data_dir, "app_local_data_dir", payloadName),
    cache: {
      database_path: optionalCatalogString(cache.database_path),
      integrity_check: optionalCatalogString(cache.integrity_check),
      connection_autocommit: requireCatalogBoolean(
        cache.connection_autocommit,
        "cache.connection_autocommit",
        payloadName,
      ),
      profile_count: requireCatalogNumber(cache.profile_count, "cache.profile_count", payloadName),
      translation_job_count: requireCatalogNumber(
        cache.translation_job_count,
        "cache.translation_job_count",
        payloadName,
      ),
      character_metadata_count: requireCatalogNumber(
        cache.character_metadata_count,
        "cache.character_metadata_count",
        payloadName,
      ),
      durable_profile_count: optionalCatalogNumber(
        cache.durable_profile_count,
        "cache.durable_profile_count",
        payloadName,
      ),
      durable_translation_job_count: optionalCatalogNumber(
        cache.durable_translation_job_count,
        "cache.durable_translation_job_count",
        payloadName,
      ),
      durable_character_metadata_count: optionalCatalogNumber(
        cache.durable_character_metadata_count,
        "cache.durable_character_metadata_count",
        payloadName,
      ),
      durable_read_error: optionalCatalogString(cache.durable_read_error),
    },
  };
}

function setAppStorageValue(selector, value) {
  const el = document.querySelector(selector);
  if (el) el.textContent = value;
}

function sqlitePathText(diagnostics) {
  return diagnostics.cache.database_path
    ? userFacingPath(diagnostics.cache.database_path)
    : t("settings.dataNoDatabaseFile");
}

/**
 * Draws the last storage readout: the plain rows (data on disk, AI engine and models, translation
 * database, data folder) and the developer-only technical rows.
 */
export function renderAppStorage() {
  const { checking, stats, diagnostics } = appStorage;
  const pending = t("settings.dataChecking");
  const unavailable = t("settings.dataUnavailable");
  const size = (bytes) => (stats ? formatStorageBytes(bytes) : "\u2014");
  setAppStorageValue("#app-data-total", checking ? pending : stats ? formatStorageBytes(stats.total_bytes) : unavailable);
  setAppStorageValue("#app-data-runtime", size(stats?.ai_runtime_bytes));
  setAppStorageValue("#app-data-cache", size(stats?.translation_cache_bytes));
  setAppStorageValue("#app-data-path", stats ? userFacingPath(stats.app_local_data_dir) : "\u2014");
  setAppStorageValue("#app-data-models", size(stats?.model_bytes));
  setAppStorageValue("#app-data-skipped", stats ? String(stats.skipped_entries) : "\u2014");
  setAppStorageValue("#app-data-sqlite-path", checking ? pending : diagnostics ? sqlitePathText(diagnostics) : unavailable);
  setAppStorageValue("#app-data-sqlite-status", checking ? pending : diagnostics ? sqliteStorageStatusText(diagnostics) : unavailable);
}

export async function refreshAppStorageStats() {
  const requestSeq = ++appStorageRefreshSeq;
  appStorage = { ...appStorage, checking: true };
  renderAppStorage();
  const [statsResult, diagnosticsResult] = await Promise.allSettled([
    invoke("get_app_storage_stats").then(normalizeAppStorageStats),
    invoke("get_app_storage_diagnostics").then(normalizeAppStorageDiagnostics),
  ]);
  if (diagnosticsResult.status === "rejected") {
    console.error("Failed to refresh app storage diagnostics:", diagnosticsResult.reason);
  }
  if (statsResult.status === "rejected") {
    console.error("Failed to refresh app storage stats:", statsResult.reason);
  }
  if (requestSeq !== appStorageRefreshSeq) return;
  appStorage = {
    checking: false,
    stats: statsResult.status === "fulfilled" ? statsResult.value : null,
    diagnostics: diagnosticsResult.status === "fulfilled" ? diagnosticsResult.value : null,
  };
  renderAppStorage();
}

export async function loadAppVersion() {
  try {
    return await window.__TAURI__.app.getVersion();
  } catch (err) {
    console.warn("App version check failed:", err);
    return null;
  }
}

// Unknown settings keep the controls disabled; a failed save re-renders the last saved value.
function renderAppSettings() {
  document.querySelectorAll("[data-app-setting]").forEach((control) => {
    control.disabled = !appSettings;
    if (!appSettings) return;
    const value = appSettings[control.dataset.appSetting];
    if (control.type === "checkbox") control.checked = value;
    else control.value = value;
  });
}

export async function loadAppSettings() {
  try {
    assignAppSettings(normalizeAppSettings(await invoke("get_app_settings")));
    setOptionalMessage("#app-settings-error", "");
    applyAppearance(appSettings);
  } catch (err) {
    assignAppSettings(null);
    setOptionalTranslatedMessage("#app-settings-error", "settings.loadError", { reason: userFacingErrorMessage(err) });
  }
  renderAppSettings();
}

export async function saveAppSetting(control) {
  control.disabled = true;
  try {
    const value = control.type === "checkbox" ? control.checked : control.value;
    assignAppSettings(normalizeAppSettings(await invoke("set_app_settings", {
      update: appSettingsUpdate(control.dataset.appSetting, value),
    })));
    setOptionalMessage("#app-settings-error", "");
    applyAppearance(appSettings);
  } catch (err) {
    setOptionalTranslatedMessage("#app-settings-error", "settings.saveError", { reason: userFacingErrorMessage(err) });
  }
  renderAppSettings();
}

export async function showAppVersion() {
  const version = await loadAppVersion();
  setText("#app-version-sidebar", version);
  setText("#app-version-about", version && `v${version}`);
}

export async function enterMiniMode() {
  setOptionalMessage("#mini-mode-error", "");
  try {
    await invoke("enter_mini_mode");
  } catch (err) {
    setOptionalTranslatedMessage("#mini-mode-error", "sidebar.miniModeError", { reason: userFacingErrorMessage(err) });
  }
}

export async function clearTranslationCache() {
  const answer = await askKotone({
    message: t("kotone.confirmClearCache"),
    choices: [
      { id: "clear", label: t("dialogue.clearCache"), tone: "danger" },
      { id: "cancel", label: t("dialogue.cancel"), cancel: true },
    ],
  });
  if (answer !== "clear") return;
  const button = document.querySelector("#btn-clear-cache");
  setOptionalMessage("#clear-cache-result", "");
  setOptionalMessage("#clear-cache-error", "");
  if (button) button.disabled = true;
  try {
    const cleared = clearCacheResultText(await invoke("clear_translation_cache"));
    setOptionalTranslatedMessage("#clear-cache-result", cleared.key, cleared.params);
  } catch (err) {
    setOptionalTranslatedMessage("#clear-cache-error", "settings.clearCacheError", { reason: userFacingErrorMessage(err) });
  } finally {
    if (button) button.disabled = false;
  }
  await refreshAppStorageStats();
}

export async function showThirdPartyNotices() {
  const dialog = document.querySelector("#licenses-dialog");
  const text = document.querySelector("#licenses-text");
  if (!dialog || !text) return;
  const opener = document.activeElement;
  text.textContent = "";
  setOptionalMessage("#licenses-error", "");
  try {
    const notices = await invoke("get_third_party_notices");
    if (typeof notices !== "string" || !notices.trim()) throw new Error("The license notices file is empty.");
    text.textContent = notices;
  } catch (err) {
    setOptionalTranslatedMessage("#licenses-error", "licenses.loadError", { reason: userFacingErrorMessage(err) });
  }
  text.classList.toggle("hidden", !text.textContent);
  if (dialog.open) return;
  // Esc and the Close button both close the dialog; focus then returns to the button that opened it.
  dialog.addEventListener("close", () => restoreFocus(opener), { once: true });
  dialog.showModal();
}
