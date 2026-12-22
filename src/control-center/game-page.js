// Game page header: the open game's cover, name, engine and folder, the inline rename form, and
// the header's buttons and error line.

import { setTranslatedText } from "../i18n.js";
import { userFacingPath } from "../control-center-profile-validation.js";
import { labelFor, setOptionalMessage, setOptionalTranslatedMessage, userFacingGameName } from "./dom.js";
import { activeGameProfile } from "./state.js";
import { renderGameCover } from "./covers.js";

const GAME_PAGE_ACTION_BUTTONS = [
  "#btn-game-rename",
  "#btn-game-rename-save",
  "#btn-game-cover-choose",
  "#btn-game-cover-reset",
  "#btn-game-remove",
];
const REANALYZE_BUTTON_SELECTOR = "#btn-game-reanalyze";
/** The id of the visible reason why Analyze again and Locate game wait. */
export const RELINK_REASON_ID = "game-relink-reason";
let gamePageBusy = false;
let relinkBlockedKey = null;

// Analyze again waits, with its reason shown beside it, while the game translates or its files change.
function renderRelinkControls(profile) {
  const blockedKey = profile ? relinkBlockedKey : null;
  const button = document.querySelector(REANALYZE_BUTTON_SELECTOR);
  if (button) {
    button.disabled = gamePageBusy || !profile || Boolean(blockedKey);
    if (blockedKey) button.setAttribute("aria-describedby", RELINK_REASON_ID);
    else button.removeAttribute("aria-describedby");
  }
  if (blockedKey) setOptionalTranslatedMessage(`#${RELINK_REASON_ID}`, blockedKey);
  else setOptionalMessage(`#${RELINK_REASON_ID}`, "");
}

/**
 * Sets why Analyze again and Locate game wait for the open game, as a text key, or null when
 * they can run (translation-view.js relinkBlockedReasonKey).
 */
export function setGameRelinkBlocked(key) {
  if (key === relinkBlockedKey) return;
  relinkBlockedKey = key;
  renderRelinkControls(activeGameProfile);
}

/** Draws the header for the open game, or the note that no game is open. */
export function renderGamePage() {
  const profile = activeGameProfile;
  document.querySelector("#game-empty")?.classList.toggle("hidden", Boolean(profile));
  document.querySelector("#game-content")?.classList.toggle("hidden", !profile);
  for (const selector of GAME_PAGE_ACTION_BUTTONS) {
    const button = document.querySelector(selector);
    if (button) button.disabled = gamePageBusy || !profile;
  }
  renderRelinkControls(profile);
  if (!profile) {
    closeGameRename();
    return;
  }
  const title = document.querySelector("#game-title");
  if (title) title.textContent = userFacingGameName(profile);
  const engine = document.querySelector("#game-engine");
  if (engine && profile.engine === "unknown") {
    setTranslatedText(engine, "gameCard.engineUnknown");
  } else if (engine) {
    engine.removeAttribute("data-i18n");
    engine.textContent = labelFor(profile.engine);
  }
  const path = document.querySelector("#game-install-path");
  if (path) path.textContent = userFacingPath(profile.canonical_installation_path);
  renderGameCover(document.querySelector("#game-cover"), profile);
}

/** Disables the header's buttons while one of their operations runs. */
export function setGamePageBusy(busy) {
  gamePageBusy = Boolean(busy);
  renderGamePage();
}

/** Shows the rename field in place of the title, filled with the current name. */
export function openGameRename() {
  const profile = activeGameProfile;
  const input = document.querySelector("#game-rename-input");
  if (!profile || !input) return;
  input.value = userFacingGameName(profile);
  setOptionalMessage("#game-rename-error", "");
  document.querySelector("#game-title-row")?.classList.add("hidden");
  document.querySelector("#game-rename-form")?.classList.remove("hidden");
  input.focus();
  input.select();
}

export function closeGameRename({ restoreFocus = false } = {}) {
  document.querySelector("#game-rename-form")?.classList.add("hidden");
  document.querySelector("#game-title-row")?.classList.remove("hidden");
  setOptionalMessage("#game-rename-error", "");
  if (restoreFocus) document.querySelector("#btn-game-rename")?.focus();
}

export function showGameRenameError(key, params = {}) {
  setOptionalTranslatedMessage("#game-rename-error", key, params);
}

export function showGamePageError(key, params = {}) {
  setOptionalTranslatedMessage("#game-page-error", key, params);
}

export function clearGamePageError() {
  setOptionalMessage("#game-page-error", "");
}
