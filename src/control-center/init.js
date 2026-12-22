// Control Center startup: the DOMContentLoaded handler, the refresh run when a page is shown, the
// redraw after a language switch, and listener cleanup.

import { invoke, listen } from "./tauri.js";
import { activeGameAnalysisId, assignActiveGameAnalysisId } from "./state.js";
import { navigateTo } from "./navigation.js";
import {
  clearTranslationCache,
  enterMiniMode,
  loadAppSettings,
  refreshAppStorageStats,
  renderAppStorage,
  saveAppSetting,
  showAppVersion,
  showThirdPartyNotices,
} from "./settings.js";
import {
  onKotoneModeChanged,
  refreshLocalChatModelOptions,
  resetChatSession,
  sendCloudChatTestMessage,
  sendLocalChatTestMessage,
  stopChatTest,
  updateCloudChatReadyState,
  updateLocalChatReadyState,
} from "./chat-test.js";
import {
  CLOUD_PROVIDERS,
  onCloudChatTestProviderChange,
  populateCloudChatTestProviderOptions,
  refreshCloudProviderControls,
  removeCloudProviderKey,
  saveCloudProviderKey,
  toggleCloudKeyVisibility,
} from "./cloud.js";
import { refreshDashboard, renderSetupChecklist } from "./dashboard.js";
import {
  refreshGameLibrary,
  refreshRunningGeneration,
  renderCharacterMetadataPanel,
  renderGameLibrary,
  revisitGameLibrary,
  trackLibraryGenerationProgress,
} from "./library.js";
import { refreshK4Gate, refreshK4StaticPipelineStatus } from "./k4-pipeline.js";
import { handleK4GenerationProgress } from "./k4-progress.js";
import { runK4DashboardOperation, startTranslation } from "./k4-run.js";
import { initColab } from "./colab.js";
import { handleInstallFinished, handleInstallProgress } from "./install.js";
import { saveManualCorrection } from "./corrections.js";
import {
  checkHealth,
  openSetup,
  refreshModelAndStorageStatus,
  refreshModelStatus,
  renderAiPage,
  RUNTIME_START_BUTTON_SELECTOR,
  selectCloudModel,
  startInstalledRuntime,
  stopLocalAi,
} from "./model.js";
import { copyDiagnostics } from "./diagnostics.js";
import {
  handleGamePageAction,
  reattachRunningTranslationOnStartup,
  refreshTranslationHistory,
  runGamePagePrimaryAction,
  runSetupChecklistAction,
} from "./game-profiles.js";
import { renderGamePage } from "./game-page.js";
import { AI_READY } from "./game-card-state.js";
import { aiReadiness } from "./game-status.js";
import { addGameWizardOpen, initAddGameWizard, openAddGameWizard, renderAddGameWizard } from "./wizard.js";

const RUNTIME_STARTING_CHECKPOINT = "runtime_starting";
const activeListeners = [];
function trackUnlisten(unlistenFn) {
  if (typeof unlistenFn === "function") activeListeners.push(unlistenFn);
}
async function cleanupAllListeners() {
  for (const fn of activeListeners) {
    try { await fn(); } catch (_) {}
  }
  activeListeners.length = 0;
}

// Runs after navigation shows a page; registered with navigation.js by the entry module.
export function refreshPage(pageName) {
  if (pageName === "library") revisitGameLibrary();
  if (pageName === "game") {
    renderGamePage();
    renderCharacterMetadataPanel();
    refreshTranslationHistory();
  }
  if (pageName === "model") refreshModelStatus();
  if (pageName === "developer") {
    refreshLocalChatModelOptions();
    refreshCloudProviderControls();
    populateCloudChatTestProviderOptions();
    refreshModelStatus();
  }
  if (pageName === "settings") refreshAppStorageStats();
}

/**
 * Runs after a language switch: every view that sets text, labels or values from script draws
 * again in the new language. Toasts already shown keep their text.
 */
export function redrawTranslatedViews() {
  renderGameLibrary();
  renderGamePage();
  renderCharacterMetadataPanel();
  // The checklist redraw includes the Game page's progress view and the wizard's.
  renderSetupChecklist({ redraw: true });
  if (addGameWizardOpen()) renderAddGameWizard();
  renderAiPage();
  renderAppStorage();
}

export async function initControlCenter() {
  const navIcon = document.querySelector("#cc-nav-icon");
  const navFallback = document.querySelector("#cc-nav-icon-fallback");
  const showNavIconFallback = () => {
    navIcon?.classList.add("hidden");
    navFallback?.classList.remove("hidden");
    console.warn("[Kotone] Rail icon failed to load");
  };
  // The icon can fail before this listener exists; a completed image with no size failed.
  navIcon?.addEventListener("error", showNavIconFallback);
  if (navIcon?.complete && navIcon.naturalWidth === 0) showNavIconFallback();

  navigateTo("library");

  // Library page; Add game opens the add-game wizard.
  document.querySelector("#btn-refresh-game-library")?.addEventListener("click", () => refreshGameLibrary());
  document.querySelector("#btn-library-add-game")?.addEventListener("click", openAddGameWizard);
  document.querySelector("#btn-library-empty-add-game")?.addEventListener("click", openAddGameWizard);
  initAddGameWizard();

  // Game page
  document.querySelector("#btn-game-back")?.addEventListener("click", () => navigateTo("library"));
  document.querySelector("#btn-game-rename")?.addEventListener("click", () => handleGamePageAction("rename"));
  document.querySelector("#game-rename-form")?.addEventListener("submit", (event) => {
    event.preventDefault();
    handleGamePageAction("rename-save");
  });
  document.querySelector("#btn-game-rename-cancel")?.addEventListener("click", () => handleGamePageAction("rename-cancel"));
  document.querySelector("#game-rename-input")?.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    handleGamePageAction("rename-cancel");
  });
  document.querySelector("#btn-game-cover-choose")?.addEventListener("click", () => handleGamePageAction("cover-choose"));
  document.querySelector("#btn-game-cover-reset")?.addEventListener("click", () => handleGamePageAction("cover-reset"));
  document.querySelector("#btn-game-reanalyze")?.addEventListener("click", () => handleGamePageAction("reanalyze"));
  document.querySelector("#btn-game-remove")?.addEventListener("click", () => handleGamePageAction("remove"));
  document.querySelector("#btn-game-uninstall")?.addEventListener("click", () => handleGamePageAction("uninstall"));
  document.querySelector("#game-setup-checklist")?.addEventListener("click", (event) => {
    const button = event.target.closest("button[data-setup-action]");
    if (button) runSetupChecklistAction(button.dataset.setupAction);
  });

  document.querySelector("#btn-k4-primary")?.addEventListener("click", runGamePagePrimaryAction);
  document.querySelector("#btn-k4-dry-run")?.addEventListener("click", () => runK4DashboardOperation("dry_run"));
  document.querySelector("#btn-k4-apply")?.addEventListener("click", () => runK4DashboardOperation("apply"));
  document.querySelector("#btn-k4-verify")?.addEventListener("click", () => runK4DashboardOperation("verify"));
  document.querySelector("#btn-k4-remove")?.addEventListener("click", () => runK4DashboardOperation("remove"));
  document.querySelector("#btn-translate-rest")?.addEventListener("click", () => startTranslation());
  initColab();
  document.querySelector("#target-lang-select")?.addEventListener("change", () => {
    renderSetupChecklist();
    refreshK4StaticPipelineStatus();
  });

  document.querySelector("#btn-save-correction")?.addEventListener("click", saveManualCorrection);
  document.querySelector("#btn-enter-mini-mode")?.addEventListener("click", enterMiniMode);

  // AI page, and the Developer page's diagnostics
  document.querySelector("#btn-open-setup").addEventListener("click", openSetup);
  document.querySelector("#btn-check-health").addEventListener("click", checkHealth);
  const reconnectBtn = document.querySelector(RUNTIME_START_BUTTON_SELECTOR);
  if (reconnectBtn) reconnectBtn.addEventListener("click", startInstalledRuntime);
  document.querySelector("#btn-stop-ai")?.addEventListener("click", stopLocalAi);
  const copyDiagBtn = document.querySelector("#btn-copy-diag");
  if (copyDiagBtn) copyDiagBtn.addEventListener("click", copyDiagnostics);
  const unlistenSetupFinished = await listen("runtime-setup-finished", () => {
    refreshModelAndStorageStatus().catch((err) => {
      console.error("Failed to refresh after runtime setup finished:", err);
    });
    refreshK4Gate();
  });
  trackUnlisten(unlistenSetupFinished);
  // The setup window reports only its Finish button. Coming back from it after closing it another
  // way reads the AI state again.
  window.addEventListener("focus", () => {
    if (aiReadiness() !== AI_READY) refreshK4Gate();
  });
  const unlistenK4GenerationProgress = await listen("k4-generation-progress", (event) => {
    handleK4GenerationProgress(event.payload);
    trackLibraryGenerationProgress(event.payload);
    // The local AI start notice comes before the job exists; the backend already lists the run.
    if (event.payload?.checkpoint === RUNTIME_STARTING_CHECKPOINT) void refreshRunningGeneration();
  });
  trackUnlisten(unlistenK4GenerationProgress);
  trackUnlisten(await listen("k4-translation-install-progress", (event) => handleInstallProgress(event.payload)));
  trackUnlisten(await listen("k4-translation-install-finished", (event) => handleInstallFinished(event.payload)));
  document.querySelectorAll("[data-cloud-save-provider]").forEach((button) => {
    const providerKind = button.getAttribute("data-cloud-save-provider") || "";
    if (CLOUD_PROVIDERS.has(providerKind)) {
      button.addEventListener("click", () => saveCloudProviderKey(providerKind));
    }
  });
  document.querySelectorAll("[data-cloud-remove-provider]").forEach((button) => {
    const providerKind = button.getAttribute("data-cloud-remove-provider") || "";
    if (CLOUD_PROVIDERS.has(providerKind)) {
      button.addEventListener("click", () => removeCloudProviderKey(providerKind));
    }
  });
  document.querySelectorAll("[data-cloud-key-toggle]").forEach((button) => {
    const providerKind = button.getAttribute("data-cloud-key-toggle") || "";
    if (CLOUD_PROVIDERS.has(providerKind)) {
      button.addEventListener("click", () => toggleCloudKeyVisibility(providerKind));
    }
  });
  document.querySelectorAll("[data-cloud-model-select]").forEach((select) => {
    const providerKind = select.getAttribute("data-cloud-model-select") || "";
    if (CLOUD_PROVIDERS.has(providerKind)) {
      select.addEventListener("change", () => selectCloudModel(providerKind, select.value));
    }
  });

  // Chat test (local)
  document.querySelector("#chat-test-model")?.addEventListener("change", updateLocalChatReadyState);
  document.querySelector("#chat-test-send")?.addEventListener("click", sendLocalChatTestMessage);
  document.querySelector("#chat-test-stop")?.addEventListener("click", () => stopChatTest("local"));
  document.querySelector("#chat-test-reset")?.addEventListener("click", () => resetChatSession("local"));
  document.querySelector("#chat-test-refresh-models")?.addEventListener("click", refreshLocalChatModelOptions);
  document.querySelector("#chat-test-kotone-mode")?.addEventListener("change", () => onKotoneModeChanged("local"));
  document.querySelector("#chat-test-input")?.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); sendLocalChatTestMessage(); }
  });

  // Cloud chat test
  document.querySelector("#cloud-chat-test-provider")?.addEventListener("change", onCloudChatTestProviderChange);
  document.querySelector("#cloud-chat-test-model")?.addEventListener("change", updateCloudChatReadyState);
  document.querySelector("#cloud-chat-test-send")?.addEventListener("click", sendCloudChatTestMessage);
  document.querySelector("#cloud-chat-test-stop")?.addEventListener("click", () => stopChatTest("cloud"));
  document.querySelector("#cloud-chat-test-reset")?.addEventListener("click", () => resetChatSession("cloud"));
  document.querySelector("#cloud-chat-test-kotone-mode")?.addEventListener("change", () => onKotoneModeChanged("cloud"));
  document.querySelector("#cloud-chat-test-input")?.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); sendCloudChatTestMessage(); }
  });

  // Settings
  document.querySelectorAll("[data-app-setting]").forEach((control) => {
    control.addEventListener("change", () => saveAppSetting(control));
  });
  loadAppSettings();
  showAppVersion();
  document.querySelector("#btn-refresh-storage")?.addEventListener("click", refreshAppStorageStats);
  document.querySelector("#btn-clear-cache")?.addEventListener("click", clearTranslationCache);
  document.querySelector("#btn-show-licenses")?.addEventListener("click", showThirdPartyNotices);
  document.querySelector("#btn-close-licenses")?.addEventListener("click", () => {
    document.querySelector("#licenses-dialog")?.close();
  });

  // Declared before the unload handler: the window can close while the startup checks below
  // are still awaiting, before the periodic refresh exists.
  let dashboardTimer = null;

  // Cleanup on app close — ensure listeners and timers are released
  window.addEventListener("beforeunload", () => {
    if (activeGameAnalysisId) {
      console.info(`[Kotone][GameAnalysis] close/unload cleanup analysis_id=${activeGameAnalysisId}`);
      invoke("cancel_game_analysis", { analysisId: activeGameAnalysisId }).catch(() => {});
      assignActiveGameAnalysisId(null);
    }
    cleanupAllListeners();
    if (dashboardTimer) clearInterval(dashboardTimer);
  });

  // Initial checks. The model gate says whether the local AI is set up, which the Library cards
  // need before any game is opened.
  renderCharacterMetadataPanel();
  renderSetupChecklist();
  void refreshK4StaticPipelineStatus();
  await reattachRunningTranslationOnStartup();
  await refreshCloudProviderControls();
  // The storage diagnostics run a full SQLite quick_check, so startup does not wait for them.
  refreshAppStorageStats().catch((err) => {
    console.error("Failed to refresh app storage stats:", err);
  });
  await refreshModelStatus().catch((err) => {
    console.error("Failed to refresh model status:", err);
  });
  await refreshDashboard();

  // Periodic refresh (every 5 seconds): runtime status, and which game is translating, which the
  // Library cards and the one-translation-at-a-time check on the Game page read.
  dashboardTimer = setInterval(() => {
    refreshDashboard();
    refreshRunningGeneration();
  }, 5000);

  console.log("[Kotone] Control Center initialized");
}
