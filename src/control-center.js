// Control Center entry module, loaded by control-center.html. Import-time order: register the
// page refresh, the library card action handler, the add-game wizard's entry points and redraw,
// the redraw after a language switch, then the navigation clicks, the Ctrl+digit shortcuts, the
// first translation pass and the DOMContentLoaded handler.

import { applyTranslations, isSupportedUiLanguage, setUiLanguage } from "./i18n.js";
import {
  DEVELOPER_PAGES,
  developerModeEnabled,
  navigateTo,
  setPageRefresh,
  showPageSection,
} from "./control-center/navigation.js";
import { setGameProfileActionHandler } from "./control-center/library.js";
import { setOtherTranslationViewsRedraw } from "./control-center/dashboard.js";
import { renderEngineChoosers } from "./control-center/engine.js";
import { setAiChoiceRedraw } from "./control-center/k4-pipeline.js";
import { handleGameProfileAction, setGameSetupWizard } from "./control-center/game-profiles.js";
import { setLanguageRedraw } from "./control-center/settings.js";
import {
  addGameWizardOpen,
  continueGameSetup,
  relinkGame,
  renderAddGameWizard,
} from "./control-center/wizard.js";
import { initControlCenter, redrawTranslatedViews, refreshPage } from "./control-center/init.js";

setPageRefresh(refreshPage);
setGameProfileActionHandler(handleGameProfileAction);
setGameSetupWizard({ continueSetup: continueGameSetup, relink: relinkGame });
setOtherTranslationViewsRedraw(renderAddGameWizard);
setAiChoiceRedraw(() => {
  renderEngineChoosers();
  renderAddGameWizard();
});
setLanguageRedraw(redrawTranslatedViews);

document.querySelectorAll(".cc-nav-btn").forEach((btn) => {
  btn.addEventListener("click", () => navigateTo(btn.dataset.page));
});

// Ctrl+digit opens a page; 5 and 6 keep the pages they had before the Library and Game pages
// replaced the Dashboard, Library & History and Translation pages, and 7 and 8 open the Developer
// page at its local and cloud chat tests. 2 and 4 are unused since the add-game wizard replaced
// the Add game page.
const SHORTCUT_PAGES = {
  1: "library",
  3: "game",
  5: "model",
  6: "settings",
  7: "developer",
  8: "developer",
};
const SHORTCUT_SECTIONS = {
  7: "#developer-local-chat-title",
  8: "#developer-cloud-chat-title",
};

// While one of these modal dialogs is open, the page behind it stays as it is.
const MODAL_DIALOG_SELECTORS = ["#kotone-dialogue", "#licenses-dialog", "#colab-dialog"];

document.addEventListener("keydown", (e) => {
  if (!e.ctrlKey) return;
  const pageName = Object.hasOwn(SHORTCUT_PAGES, e.key) ? SHORTCUT_PAGES[e.key] : null;
  if (!pageName || (DEVELOPER_PAGES.includes(pageName) && !developerModeEnabled())) return;
  // The add-game wizard covers the pages, so a page switch behind it would not be seen.
  if (addGameWizardOpen()) return;
  if (MODAL_DIALOG_SELECTORS.some((selector) => document.querySelector(selector)?.open)) return;
  e.preventDefault();
  navigateTo(pageName);
  if (Object.hasOwn(SHORTCUT_SECTIONS, e.key)) showPageSection(SHORTCUT_SECTIONS[e.key]);
});

// Until settings load, use the language theme-boot.js read from the last session.
if (isSupportedUiLanguage(document.documentElement.lang)) {
  setUiLanguage(document.documentElement.lang);
  applyTranslations(document);
}

window.addEventListener("DOMContentLoaded", initControlCenter);
