// Library page: one card per saved game with its cover, status and next step, the per-game facts
// the cards are built from, patch marker status, and the Game page's character review panel.
// The entry module registers the card action handler, because the actions sit above this module.

import { clearTranslatedText, setMessageText, setTranslatedAttribute, setTranslatedLabel, setTranslatedText, t } from "../i18n.js";
import {
  characterSkipTarget,
  isRecord,
  k4GenerationProgressOutcome,
  k4LiveJobIdAfterEvent,
  mergePatchMarkerStatuses,
  normalizeActiveK4Generation,
  normalizeCharacterMetadataList,
  normalizeGameProfilePatchMarkerStatus,
  normalizeK4JobProgressSummary,
  normalizeK4StaticPatchArtifactStatus,
  normalizeProfileList,
  normalizeTranslationJobList,
  optionalString,
  userFacingErrorMessage,
} from "../control-center-profile-validation.js";
import { invoke, invokeProfileCommand } from "./tauri.js";
import {
  labelFor,
  selectedTargetLanguage,
  setOptionalTranslatedMessage,
  userFacingGameName,
} from "./dom.js";
import {
  activeGameProfile,
  assignActiveGameProfile,
  assignActiveTranslationInstall,
  assignCharacterMetadataLoading,
  assignCharacterMetadataProfileId,
  assignCharacterMetadataRows,
  assignGameLibraryProfiles,
  assignPatchMarkerStatusByProfileId,
  assignRunningGeneration,
  characterMetadataLoading,
  characterMetadataProfileId,
  characterMetadataRows,
  gameFactsByProfileId,
  gameLibraryProfiles,
  patchMarkerStatusByProfileId,
  runningGeneration,
} from "./state.js";
import { renderK4RunPanel, renderSetupChecklist } from "./dashboard.js";
import { libraryCompanionView, renderKotoneCompanion } from "./kotone-companion.js";
import {
  GAME_CARD_ACTION_LABEL_KEYS,
  GENERATION_FAILED,
  GENERATION_KNOWN,
} from "./game-card-state.js";
import { gameStatusFor } from "./game-status.js";
import { normalizeGameSetupFacts, normalizeInstallStatus } from "./translation-view.js";
import { ensureGameCover, forgetGameCover, loadGameCovers, renderGameCover } from "./covers.js";
import { renderGamePage } from "./game-page.js";
import { showToast } from "./toast.js";

let runGameProfileAction;

export function setGameProfileActionHandler(handler) {
  runGameProfileAction = handler;
}

const CHARACTER_PAGE_SIZE = 5;
let gameLibraryLoad = null;
let gameLibraryLoadReadsAllGames = false;
let gameLibraryLoading = false;
let gameLibraryLoaded = false;
let gameLibraryLoadFailed = false;
let gameLibraryErrorShown = false;
let patchMarkerRequestSeq = 0;
const patchMarkerLatestRequestByProfileId = new Map();
const activeProfileOperations = new Set();
let characterMetadataSavingSpeaker = null;
export const characterAnalysisBackfillAttemptedProfiles = new Set();
// A character load or analysis asked for while one runs, as { profileId, refresh }, or null.
let characterMetadataQueuedRequest = null;
let characterMetadataStatus = { state: "idle", key: null, params: {} };
// The last character analysis error as a message (i18n.js), or null.
let characterMetadataError = null;
const characterPageByProfileId = new Map();
// What the user typed or chose on a character's card and has not confirmed yet, as
// { displayNameTh, gender } by characterDraftKey. The panel is rebuilt on every render.
const characterDrafts = new Map();
// The running or last save of a character, which resolves to whether it was saved.
let characterSave = Promise.resolve(true);

// Only the latest read of a game's facts (state.js gameFactsByProfileId) may store its result,
// and a newer library load stops an older sequential read.
const latestGameFactsRequestByProfileId = new Map();
let gameFactsRequestSeq = 0;
let gameFactsLoadEpoch = 0;
let runningGenerationRequestSeq = 0;
let installActivityRequestSeq = 0;

// Cards stay in place between renders, so an open menu and keyboard focus survive updates.
const gameCards = new Map();
let gameCardSeq = 0;

const GAME_CARD_MENU_ITEMS = [
  { action: "open", labelKey: "gameCard.menuOpen" },
  { action: "rename", labelKey: "gameCard.menuRename" },
  { action: "cover-choose", labelKey: "gameCard.menuChooseCover" },
  { action: "cover-reset", labelKey: "gameCard.menuAutoCover" },
  { action: "remove", labelKey: "gameCard.menuRemove", danger: true },
];
const GAME_CARD_STATE_TONES = {
  checking: "muted",
  unknown: "warning",
  translating: "accent",
  paused: "warning",
  ready: "accent",
  needs_characters: "warning",
  setup_ai: "warning",
  translated: "success",
  installing: "accent",
  installed: "success",
  update_available: "accent",
  changed: "warning",
  remove_first: "warning",
  missing: "danger",
  error: "danger",
};
// A game whose next step has to make its game folder whole again (gameCardState `attention`).
const GAME_CARD_ATTENTION_TONE = "warning";
const GAME_CARD_PROGRESS_STATES = ["translating", "paused"];
const LIBRARY_STATUS_KEYS = {
  loading: "library.statusLoading",
  count: "library.statusCount",
  error: "library.statusError",
};

export function characterMetadataNeedsAnalysisBackfill(rows = characterMetadataRows) {
  return rows.some((row) => (
    !row.bio_th
    || !row.personality_th
    || Number(row.evidence_count || 0) <= 0
  ));
}

function characterPageForProfile(profileId, totalRows) {
  const pageCount = Math.max(1, Math.ceil(totalRows / CHARACTER_PAGE_SIZE));
  const current = Number(characterPageByProfileId.get(profileId) || 1);
  return Math.max(1, Math.min(pageCount, current));
}

function importantCharacterRows(rows) {
  return [...rows].sort((left, right) => {
    const evidenceDelta = Number(right.evidence_count || 0) - Number(left.evidence_count || 0);
    if (evidenceDelta !== 0) return evidenceDelta;
    return String(left.speaker_name || "").localeCompare(String(right.speaker_name || ""));
  });
}

function setCharacterPage(profileId, page, totalRows) {
  const pageCount = Math.max(1, Math.ceil(totalRows / CHARACTER_PAGE_SIZE));
  characterPageByProfileId.set(profileId, Math.max(1, Math.min(pageCount, page)));
  renderCharacterMetadataPanel();
}

export function showGameLibraryError(err) {
  const element = document.querySelector("#game-library-error");
  if (element) {
    setMessageText(element, userFacingErrorMessage(err));
    element.classList.remove("hidden");
  }
  gameLibraryErrorShown = true;
  renderGameLibrary();
}

/** Shows the text of `key` as the Library's error; a language switch translates it again. */
export function showGameLibraryNotice(key, params = {}) {
  setOptionalTranslatedMessage("#game-library-error", key, params);
  gameLibraryErrorShown = true;
  renderGameLibrary();
}

export function clearGameLibraryError() {
  document.querySelector("#game-library-error")?.classList.add("hidden");
  gameLibraryErrorShown = false;
  renderGameLibrary();
}

// The review panel is rebuilt on every render, so its status and error live in state.
function applyCharacterMetadataFeedback(statusEl, errorEl) {
  if (statusEl) {
    statusEl.dataset.state = characterMetadataStatus.state;
    if (characterMetadataStatus.key) {
      setTranslatedText(statusEl, characterMetadataStatus.key, characterMetadataStatus.params);
    } else {
      clearTranslatedText(statusEl);
      statusEl.textContent = "";
    }
  }
  if (errorEl) {
    if (characterMetadataError) {
      setMessageText(errorEl, characterMetadataError);
    } else {
      clearTranslatedText(errorEl);
      errorEl.textContent = "";
    }
    errorEl.classList.toggle("hidden", !characterMetadataError);
  }
}

function renderCharacterMetadataFeedback() {
  applyCharacterMetadataFeedback(
    document.querySelector("#character-metadata-status"),
    document.querySelector("#character-metadata-error"),
  );
}

function setCharacterMetadataStatus(state, key, params = {}) {
  characterMetadataStatus = { state, key, params };
  renderCharacterMetadataFeedback();
}

function showCharacterCount() {
  const count = characterMetadataRows.length;
  setCharacterMetadataStatus(count ? "complete" : "idle", "character.statusCount", { count });
}

export function showCharacterMetadataError(err) {
  characterMetadataError = userFacingErrorMessage(err);
  setCharacterMetadataStatus("error", "character.statusError");
  renderSetupChecklist();
}

function clearCharacterMetadataError() {
  characterMetadataError = null;
  renderCharacterMetadataFeedback();
}

function characterMetadataUpsertPayload(row, overrides = {}) {
  const merged = {
    profileId: row.profile_id,
    speakerName: row.speaker_name,
    displayNameTh: row.display_name_th,
    gender: row.gender || "unknown",
    honorificUsage: row.honorific_usage,
    firstSeenSource: row.first_seen_source,
    firstSeenLine: row.first_seen_line,
    bioTh: row.bio_th,
    personalityTh: row.personality_th,
    analysisConfidence: row.analysis_confidence,
    analysisSource: row.analysis_source,
    evidenceCount: row.evidence_count,
    extractSource: row.extract_source || "user_manual",
    userVerified: Boolean(row.user_verified),
    ...overrides,
  };
  return merged;
}

export async function refreshCharacterMetadata(options = {}) {
  if (characterMetadataLoading) {
    // The latest request runs once the load ends; an analysis asked for the same game is kept,
    // so a queued list never replaces it.
    const profileId = options.profileId || activeGameProfile?.profile_id || null;
    const queued = characterMetadataQueuedRequest;
    const refresh = Boolean(options.refresh) || (queued?.profileId === profileId && queued.refresh);
    characterMetadataQueuedRequest = { profileId, refresh };
    return;
  }
  const profileId = options.profileId || activeGameProfile?.profile_id || null;
  if (!profileId) {
    assignCharacterMetadataRows([]);
    assignCharacterMetadataProfileId(null);
    renderCharacterMetadataPanel();
    return;
  }

  assignCharacterMetadataLoading(true);
  clearCharacterMetadataError();
  setCharacterMetadataStatus("analyzing", options.refresh ? "character.statusAnalyzing" : "character.statusLoading");
  renderCharacterMetadataPanel();
  // An analysis records when it ran, which decides the game's character step.
  let analyzed = false;
  try {
    const command = options.refresh ? "refresh_character_metadata_from_profile" : "list_character_metadata";
    if (options.refresh) {
      characterAnalysisBackfillAttemptedProfiles.add(profileId);
    }
    assignCharacterMetadataRows(await invokeProfileCommand(
      command,
      { profileId },
      normalizeCharacterMetadataList,
    ));
    analyzed = Boolean(options.refresh);
    if (
      !options.refresh
      && options.autoBackfill !== false
      && characterMetadataRows.length > 0
      && characterMetadataNeedsAnalysisBackfill(characterMetadataRows)
      && !characterAnalysisBackfillAttemptedProfiles.has(profileId)
    ) {
      characterAnalysisBackfillAttemptedProfiles.add(profileId);
      setCharacterMetadataStatus("analyzing", "character.statusCompleting");
      assignCharacterMetadataRows(await invokeProfileCommand(
        "refresh_character_metadata_from_profile",
        { profileId },
        normalizeCharacterMetadataList,
      ));
      analyzed = true;
    }
    assignCharacterMetadataProfileId(profileId);
    showCharacterCount();
  } catch (err) {
    showCharacterMetadataError(err);
  } finally {
    assignCharacterMetadataLoading(false);
    renderCharacterMetadataPanel();
  }
  if (analyzed) await loadGameFacts(profileId);
  const queued = characterMetadataQueuedRequest;
  if (queued) {
    characterMetadataQueuedRequest = null;
    await refreshCharacterMetadata(queued);
  }
}

function characterDraftKey(row) {
  return JSON.stringify([row.profile_id, row.speaker_name]);
}

// Resolves to true when the character was saved.
function upsertCharacterMetadata(row, overrides) {
  if (characterMetadataSavingSpeaker) return Promise.resolve(false);
  characterSave = saveCharacterMetadata(row, overrides);
  return characterSave;
}

async function saveCharacterMetadata(row, overrides) {
  characterMetadataSavingSpeaker = row.speaker_name;
  renderCharacterMetadataPanel();
  clearCharacterMetadataError();
  try {
    assignCharacterMetadataRows(await invokeProfileCommand(
      "upsert_character_metadata",
      { metadata: characterMetadataUpsertPayload(row, overrides) },
      normalizeCharacterMetadataList,
    ));
    assignCharacterMetadataProfileId(row.profile_id);
    characterDrafts.delete(characterDraftKey(row));
    showCharacterCount();
    void loadGameFacts(row.profile_id);
    return true;
  } catch (err) {
    showCharacterMetadataError(err);
    return false;
  } finally {
    characterMetadataSavingSpeaker = null;
    renderCharacterMetadataPanel();
  }
}

/**
 * Saves the names and genders the user entered for `profileId` without pressing Confirm. Returns
 * false when one could not be saved; the error shows in the character panel.
 */
export async function saveCharacterEdits(profileId) {
  await characterSave;
  const edited = characterMetadataRows.filter((row) => row.profile_id === profileId && characterDrafts.has(characterDraftKey(row)));
  for (const row of edited) {
    const { displayNameTh, gender } = characterDrafts.get(characterDraftKey(row));
    const saved = await upsertCharacterMetadata(row, {
      displayNameTh: displayNameTh.trim() || null,
      gender,
      userVerified: true,
      extractSource: "user_manual",
    });
    if (!saved) return false;
  }
  return true;
}

/**
 * Records that the user finished the character review of `profileId`, as "reviewed" or
 * "skipped". Returns true when it was saved; an error shows in the character panel.
 */
export async function finishCharacterReview(profileId, review) {
  if (review === "reviewed" && !(await saveCharacterEdits(profileId))) return false;
  clearCharacterMetadataError();
  try {
    const setup = normalizeGameSetupFacts(await invoke("finish_character_review", { profileId, review }));
    const facts = gameFactsByProfileId.get(profileId);
    if (facts?.status === "loaded") gameFactsByProfileId.set(profileId, { ...facts, setup });
    // A read that started before the review was saved must not bring back the old facts.
    void loadGameFacts(profileId);
    return true;
  } catch (err) {
    showCharacterMetadataError(err);
    return false;
  } finally {
    renderGameLibrary();
    renderCharacterMetadataPanel();
  }
}

export function renderCharacterMetadataPanel() {
  renderCharacterReviewPanel();
  renderSetupChecklist();
}

// Confirm and Skip move on to the next character, turning the page if needed.
function reviewNextCharacter(profileId, rowIndex, rowCount) {
  const target = characterSkipTarget(rowIndex, rowCount, CHARACTER_PAGE_SIZE);
  if (!target) {
    setCharacterMetadataStatus("complete", "character.statusEnd");
    return;
  }
  characterPageByProfileId.set(profileId, target.page);
  renderCharacterReviewPanel();
  document.querySelector(`[data-character-index="${target.index}"] [data-character-field="name"]`)?.focus();
}

// Where the open game's character review shows: on the Game page, which also finishes or skips
// the review, or in the add-game wizard, whose own buttons do that. It shows in one place at a
// time, so its status and error elements keep unique ids.
const CHARACTER_REVIEW_HOSTS = {
  game: { container: "#game-characters", finishButtons: true },
  wizard: { container: "#wizard-characters", finishButtons: false },
};
let characterReviewHost = CHARACTER_REVIEW_HOSTS.game;

/** Shows the open game's character review on the Game page ("game") or in the add-game wizard ("wizard"). */
export function setCharacterReviewHost(name) {
  const host = CHARACTER_REVIEW_HOSTS[name];
  if (host === characterReviewHost) return;
  document.querySelector(characterReviewHost.container)?.replaceChildren();
  characterReviewHost = host;
  renderCharacterReviewPanel();
}

// The character review for the open game.
function renderCharacterReviewPanel() {
  const container = document.querySelector(characterReviewHost.container);
  if (!container) return;
  container.replaceChildren();
  const profile = activeGameProfile;
  if (!profile) return;

  const rows = characterMetadataProfileId === profile.profile_id ? importantCharacterRows(characterMetadataRows) : [];
  const actions = uiElement("div", "cc-profile-actions cc-character-actions");
  const refreshButton = uiElement("button", "cc-btn cc-btn-secondary");
  refreshButton.type = "button";
  setTranslatedText(refreshButton, characterMetadataLoading ? "character.analyzing" : "character.analyze");
  refreshButton.disabled = characterMetadataLoading;
  refreshButton.addEventListener("click", () => {
    refreshCharacterMetadata({ refresh: true, profileId: profile.profile_id }).catch(showCharacterMetadataError);
  });
  actions.appendChild(refreshButton);
  const status = uiElement("span", "cc-analysis-status");
  status.id = "character-metadata-status";
  status.setAttribute("role", "status");
  actions.appendChild(status);
  if (rows.length > CHARACTER_PAGE_SIZE) {
    const page = characterPageForProfile(profile.profile_id, rows.length);
    const pageCount = Math.max(1, Math.ceil(rows.length / CHARACTER_PAGE_SIZE));
    const pager = uiElement("div", "cc-character-pager");
    const pagerButtons = [
      { text: "<<", labelKey: "character.pageFirst", page: 1, disabled: page <= 1 },
      { text: "<", labelKey: "character.pagePrevious", page: page - 1, disabled: page <= 1 },
      { text: `${page} / ${pageCount}`, labelKey: "character.pageCurrent", page, disabled: true, current: true },
      { text: ">", labelKey: "character.pageNext", page: page + 1, disabled: page >= pageCount },
      { text: ">>", labelKey: "character.pageLast", page: pageCount, disabled: page >= pageCount },
    ];
    for (const spec of pagerButtons) {
      const button = uiElement("button", spec.current ? "cc-btn cc-btn-secondary cc-page-indicator" : "cc-btn cc-btn-secondary");
      button.type = "button";
      button.textContent = spec.text;
      setTranslatedLabel(button, spec.labelKey, { page, pageCount });
      button.disabled = spec.disabled;
      button.addEventListener("click", () => setCharacterPage(profile.profile_id, spec.page, rows.length));
      pager.appendChild(button);
    }
    actions.appendChild(pager);
  }
  container.appendChild(actions);
  const error = uiElement("div", "cc-analysis-error");
  error.id = "character-metadata-error";
  error.setAttribute("role", "alert");
  container.appendChild(error);
  applyCharacterMetadataFeedback(status, error);

  const list = uiElement("div", "cc-character-list");
  if ((characterMetadataLoading && characterMetadataProfileId !== profile.profile_id) || !rows.length) {
    const empty = uiElement("div", "cc-empty-state");
    setTranslatedText(empty, characterMetadataLoading ? "character.loading" : "character.empty");
    list.appendChild(empty);
  } else {
    const page = characterPageForProfile(profile.profile_id, rows.length);
    const firstIndex = (page - 1) * CHARACTER_PAGE_SIZE;
    const visibleRows = rows.slice(firstIndex, page * CHARACTER_PAGE_SIZE);
    visibleRows.forEach((row, offset) => {
      const rowIndex = firstIndex + offset;
      const saving = characterMetadataSavingSpeaker === row.speaker_name;
      const { item, confirmButton, skipButton, edits } = characterReviewItem(row, saving);
      item.dataset.characterIndex = String(rowIndex);
      const next = () => reviewNextCharacter(profile.profile_id, rowIndex, rows.length);
      confirmButton.addEventListener("click", async () => {
        const saved = await upsertCharacterMetadata(row, { ...edits(), userVerified: true, extractSource: "user_manual" });
        if (saved && activeGameProfile?.profile_id === profile.profile_id) next();
      });
      skipButton.addEventListener("click", next);
      list.appendChild(item);
    });
  }
  container.appendChild(list);
  if (rows.length && gameFactsByProfileId.get(profile.profile_id)?.job) {
    const note = uiElement("p", "cc-settings-note");
    setTranslatedText(note, "character.usedFromNowOn");
    container.appendChild(note);
  }
  if (characterReviewHost.finishButtons) container.appendChild(characterReviewEnd(profile.profile_id));
}

// The end of the review: how it was finished, or the buttons that finish or skip it.
function characterReviewEnd(profileId) {
  const end = uiElement("div", "cc-profile-actions cc-character-review-end");
  const recorded = gameFactsByProfileId.get(profileId)?.setup?.character_review;
  if (recorded) {
    const note = uiElement("p", "cc-settings-note");
    setTranslatedText(note, recorded === "reviewed" ? "character.reviewFinished" : "character.reviewSkipped");
    end.appendChild(note);
    return end;
  }
  for (const [review, key, className] of [
    ["reviewed", "character.finishReview", "cc-btn cc-btn-primary"],
    ["skipped", "character.skipReview", "cc-btn cc-btn-secondary"],
  ]) {
    const button = uiElement("button", className);
    button.type = "button";
    button.dataset.review = review;
    setTranslatedText(button, key);
    button.disabled = characterMetadataLoading;
    button.addEventListener("click", async () => {
      // The panel is drawn again without these buttons, so focus moves to its heading.
      if (await finishCharacterReview(profileId, review)) document.querySelector("#game-characters-title")?.focus();
    });
    end.appendChild(button);
  }
  return end;
}

function uiElement(tag, className = "") {
  const node = document.createElement(tag);
  if (className) node.className = className;
  return node;
}

// The genders the backend stores, in the order the list offers them. They decide the pronouns and
// polite words of the translation.
const CHARACTER_GENDER_KEYS = {
  unknown: "character.unknown",
  male: "character.male",
  female: "character.female",
  narrator: "character.narrator",
};
const MAX_THAI_NAME_LENGTH = 80;

// A labelled control of a character's card.
function characterField(labelKey, control) {
  const field = uiElement("label", "cc-character-field");
  const label = uiElement("span");
  setTranslatedText(label, labelKey);
  field.append(label, control);
  return field;
}

/**
 * One character's card: the name the game shows, its Thai name and gender to fill in, and the
 * Confirm and Skip buttons for the caller to wire. `edits()` returns what the card holds now as
 * { displayNameTh, gender }.
 */
function characterReviewItem(row, saving) {
  const draftKey = characterDraftKey(row);
  const draft = characterDrafts.get(draftKey);
  const item = uiElement("article", "cc-character-item");
  item.dataset.verified = row.user_verified ? "true" : "false";
  item.setAttribute("aria-label", row.speaker_name);
  const main = uiElement("div", "cc-character-main");
  const speaker = uiElement("strong");
  speaker.textContent = row.speaker_name;
  const state = uiElement("span");
  setTranslatedText(state, row.user_verified ? "character.reviewed" : "character.needsReview");
  main.append(speaker, state);

  const name = uiElement("input", "cc-text-input");
  name.type = "text";
  name.dataset.characterField = "name";
  name.maxLength = MAX_THAI_NAME_LENGTH;
  name.autocomplete = "off";
  name.spellcheck = false;
  name.value = draft?.displayNameTh ?? row.display_name_th ?? "";
  setTranslatedAttribute(name, "placeholder", "character.thaiNamePlaceholder");
  const gender = uiElement("select", "cc-select");
  gender.dataset.characterField = "gender";
  for (const [value, key] of Object.entries(CHARACTER_GENDER_KEYS)) {
    const option = uiElement("option");
    option.value = value;
    setTranslatedText(option, key);
    gender.appendChild(option);
  }
  const storedGender = Object.hasOwn(CHARACTER_GENDER_KEYS, row.gender) ? row.gender : "unknown";
  gender.value = draft?.gender ?? storedGender;
  const edits = () => ({ displayNameTh: name.value.trim() || null, gender: gender.value });
  const keepDraft = () => characterDrafts.set(draftKey, { displayNameTh: name.value, gender: gender.value });
  name.addEventListener("input", keepDraft);
  gender.addEventListener("change", keepDraft);
  const fields = uiElement("div", "cc-character-fields");
  fields.append(characterField("character.thaiName", name), characterField("character.gender", gender));

  const buttons = uiElement("div", "cc-profile-actions");
  const button = (action, key) => {
    const node = uiElement("button", "cc-btn cc-btn-secondary");
    node.type = "button";
    node.dataset.action = action;
    setTranslatedText(node, key);
    buttons.appendChild(node);
    return node;
  };
  const confirmButton = button("confirm", "character.confirm");
  const skipButton = button("skip", "character.skip");
  for (const control of [name, gender, confirmButton, skipButton]) control.disabled = saving;
  item.append(main, fields, buttons);
  return { item, confirmButton, skipButton, edits };
}

export async function refreshPatchMarkerStatuses(profiles, { prune = false } = {}) {
  const requests = (Array.isArray(profiles) ? profiles : [])
    .map((profile) => (isRecord(profile) ? optionalString(profile.profile_id) : null))
    .filter(Boolean)
    .map((profileId) => {
      patchMarkerRequestSeq += 1;
      patchMarkerLatestRequestByProfileId.set(profileId, patchMarkerRequestSeq);
      return { profileId, seq: patchMarkerRequestSeq };
    });
  const entries = await Promise.all(requests.map(async ({ profileId, seq }) => {
    try {
      const status = normalizeGameProfilePatchMarkerStatus(await invoke("get_game_profile_patch_marker_status", {
        profileId,
      }));
      return { profileId, seq, status };
    } catch (err) {
      console.warn("Failed to load game patch marker status:", err);
      return {
        profileId,
        seq,
        status: {
          profile_id: profileId,
          marker_path: "",
          state: "error",
          blockers: [{ code: "marker_status_error", reason: String(err) }],
          marker: null,
        },
      };
    }
  }));
  assignPatchMarkerStatusByProfileId(mergePatchMarkerStatuses(
    patchMarkerStatusByProfileId,
    entries,
    patchMarkerLatestRequestByProfileId,
    { prune, libraryProfileIds: gameLibraryProfiles.map((profile) => profile.profile_id) },
  ));
  if (gameLibraryLoaded && !gameLibraryLoading) renderGameLibrary();
  renderK4RunPanel();
}

function applyRunningGeneration(next) {
  const previous = runningGeneration.status === GENERATION_KNOWN ? runningGeneration.generation : null;
  assignRunningGeneration(next);
  // A translation that ended changed its game's saved progress.
  if (previous && previous.profile_id !== next.generation?.profile_id) void loadGameFacts(previous.profile_id);
  renderGameLibrary();
  renderK4RunPanel();
}

/** Asks the backend which game, if any, is translating now. */
export async function refreshRunningGeneration() {
  runningGenerationRequestSeq += 1;
  const request = runningGenerationRequestSeq;
  let next;
  try {
    // A translation counts from the moment it is requested, while the local AI still starts.
    next = {
      status: GENERATION_KNOWN,
      generation: normalizeActiveK4Generation(await invoke("get_active_k4_generation", { includeStarting: true })),
    };
  } catch (err) {
    console.warn("[Kotone] Active translation check failed:", err);
    next = { status: GENERATION_FAILED, generation: null };
  }
  if (request !== runningGenerationRequestSeq) return;
  applyRunningGeneration(next);
}

// The open game's page shows how its translation ended; for any other game a toast says it, since
// the user may have moved on long before. A pause was the user's own press.
function announceFinishedTranslation(profileId, outcome, status) {
  const profile = gameLibraryProfiles.find((item) => item.profile_id === profileId);
  if (!profile || activeGameProfile?.profile_id === profileId) return;
  const name = userFacingGameName(profile);
  if (outcome === "completed") showToast(t("toast.translationDone", { name }));
  else if (status === "stopped") showToast(t("toast.translationStopped", { name }));
}

/** Follows a translation progress event for any game, so its card and Kotone stay current. */
export function trackLibraryGenerationProgress(payload) {
  if (!isRecord(payload)) return;
  const profileId = optionalString(payload.profile_id);
  const jobId = optionalString(payload.job_id);
  // The local AI start notice comes before the job exists.
  if (!profileId || !jobId) return;
  const status = optionalString(payload.status) || "running";
  const checkpoint = optionalString(payload.checkpoint)
    || (status === "completed" ? "translation_completed" : "translation_in_progress");
  const outcome = k4GenerationProgressOutcome(status, checkpoint, optionalString(payload.last_error) || "");
  // An event is newer than any running-translation check still waiting for its answer.
  runningGenerationRequestSeq += 1;
  const previous = runningGeneration.status === GENERATION_KNOWN ? runningGeneration.generation : null;
  if (!k4LiveJobIdAfterEvent(jobId, outcome)) {
    if (!previous || previous.profile_id === profileId) {
      applyRunningGeneration({ status: GENERATION_KNOWN, generation: null });
    }
    announceFinishedTranslation(profileId, outcome, status);
    return;
  }
  const profile = gameLibraryProfiles.find((item) => item.profile_id === profileId);
  applyRunningGeneration({
    status: GENERATION_KNOWN,
    generation: {
      profile_id: profileId,
      job_id: jobId,
      game_name: previous?.profile_id === profileId
        ? previous.game_name
        : profile ? userFacingGameName(profile) : profileId,
      completed: Math.max(0, Number(payload.completed_unit_count || 0)),
      total: Math.max(0, Number(payload.requested_unit_count || 0)),
      status,
    },
  });
}

async function readGameFacts(profileId) {
  const [job] = normalizeTranslationJobList(await invoke("list_translation_jobs", { profileId }));
  const setup = normalizeGameSetupFacts(await invoke("get_game_setup_facts", { profileId }));
  // The latest finished install, update or removal; the backend keeps it until Kotone restarts.
  const lastInstall = normalizeInstallStatus(await invoke("get_k4_translation_install_status", { profileId })).last_result;
  if (!job) {
    const rows = normalizeCharacterMetadataList(await invoke("list_character_metadata", { profileId }));
    return {
      status: "loaded",
      job: null,
      setup,
      lastInstall,
      characters: { total: rows.length, verified: rows.filter((row) => row.user_verified).length },
    };
  }
  const progress = normalizeK4JobProgressSummary(await invoke("get_translation_job_progress", { jobId: job.job_id }));
  const artifact = normalizeK4StaticPatchArtifactStatus(await invoke("get_k4_static_patch_artifact_status", {
    jobId: job.job_id,
    targetLanguage: selectedTargetLanguage(),
  }));
  return { status: "loaded", job, setup, lastInstall, progress, artifact };
}

/**
 * Reads one game's job, setup, install result, progress, artifact and character facts again;
 * earlier facts stay shown meanwhile.
 */
export async function loadGameFacts(profileId) {
  gameFactsRequestSeq += 1;
  const request = gameFactsRequestSeq;
  latestGameFactsRequestByProfileId.set(profileId, request);
  if (!gameFactsByProfileId.has(profileId)) gameFactsByProfileId.set(profileId, { status: "loading" });
  let facts;
  try {
    facts = await readGameFacts(profileId);
  } catch (err) {
    console.warn(`[Kotone] The status of ${profileId} could not be read:`, err);
    facts = { status: "failed" };
  }
  if (latestGameFactsRequestByProfileId.get(profileId) !== request) return;
  gameFactsByProfileId.set(profileId, facts);
  renderGameLibrary();
  if (profileId === activeGameProfile?.profile_id) renderSetupChecklist();
}

/** Shows `active` as the install, update or removal running now; an install event is newer than any status read. */
export function showTranslationInstallActivity(active) {
  installActivityRequestSeq += 1;
  assignActiveTranslationInstall(active);
  renderGameLibrary();
  renderK4RunPanel();
}

/** Reads which install, update or removal runs now, for any game. */
export async function refreshTranslationInstallActivity() {
  installActivityRequestSeq += 1;
  const request = installActivityRequestSeq;
  let active;
  try {
    active = normalizeInstallStatus(await invoke("get_k4_translation_install_status", {})).active;
  } catch (err) {
    console.warn("[Kotone] The install status could not be read:", err);
    return;
  }
  if (request !== installActivityRequestSeq) return;
  assignActiveTranslationInstall(active);
  renderGameLibrary();
  renderK4RunPanel();
}

// One game at a time, the open game first, because it is the one most likely to have changed.
async function loadAllGameFacts(profiles) {
  gameFactsLoadEpoch += 1;
  const epoch = gameFactsLoadEpoch;
  const openFirst = [...profiles].sort((left, right) => (
    Number(right.profile_id === activeGameProfile?.profile_id) - Number(left.profile_id === activeGameProfile?.profile_id)
  ));
  for (const profile of openFirst) {
    if (epoch !== gameFactsLoadEpoch) return;
    await loadGameFacts(profile.profile_id);
  }
}

/** Reads a card's facts, its patch marker and the running translation again. */
export async function refreshGameCard(profileId) {
  const profile = gameLibraryProfiles.find((item) => item.profile_id === profileId);
  if (!profile) return;
  if (runningGeneration.status !== GENERATION_KNOWN) void refreshRunningGeneration();
  await Promise.all([
    loadGameFacts(profileId),
    refreshPatchMarkerStatuses([profile]).catch((err) => console.warn("Failed to refresh game patch marker:", err)),
  ]);
}

// A cover shows on its card and, for the open game, in the Game page header.
function renderCoverViews() {
  renderGameLibrary();
  renderGamePage();
}

/** Fills in a newly added game's cover and shows it. */
export async function prepareGameCover(profileId) {
  if (await ensureGameCover(profileId)) renderCoverViews();
}

/** Drops a removed game's facts and cover from this window. */
export function forgetLibraryGame(profileId) {
  gameFactsByProfileId.delete(profileId);
  latestGameFactsRequestByProfileId.delete(profileId);
  forgetGameCover(profileId);
}

// Games whose status a load reads again. Marker checks hash patched files, so a return to the
// Library reads only the open game and games whose status is not known yet; a full load reads
// every game.
function gamesToRead(profiles, allGames) {
  if (allGames) return profiles;
  return profiles.filter((profile) => (
    profile.profile_id === activeGameProfile?.profile_id
    || gameFactsByProfileId.get(profile.profile_id)?.status !== "loaded"
    || !patchMarkerStatusByProfileId.has(profile.profile_id)
  ));
}

async function loadGameLibrary(allGames) {
  gameLibraryLoading = true;
  clearGameLibraryError();
  try {
    const profiles = await invokeProfileCommand("list_game_profiles", {}, normalizeProfileList);
    assignGameLibraryProfiles(profiles);
    gameLibraryLoaded = true;
    gameLibraryLoadFailed = false;
    // The open game keeps its place, but takes the reloaded revision and name.
    const reloadedActive = profiles.find((profile) => profile.profile_id === activeGameProfile?.profile_id);
    if (reloadedActive) assignActiveGameProfile(reloadedActive);
    const libraryIds = new Set(profiles.map((profile) => profile.profile_id));
    for (const profileId of [...gameFactsByProfileId.keys()]) {
      if (!libraryIds.has(profileId)) forgetLibraryGame(profileId);
    }
    const games = gamesToRead(profiles, allGames);
    // Marker checks hash patched files, so the list renders first and the marker rows follow.
    refreshPatchMarkerStatuses(games, { prune: true }).catch((err) => {
      console.warn("Failed to refresh game patch markers:", err);
    });
    void refreshRunningGeneration();
    void refreshTranslationInstallActivity();
    void loadAllGameFacts(games);
    if (allGames) void loadGameCovers(profiles, renderCoverViews);
  } catch (err) {
    gameLibraryLoadFailed = true;
    showGameLibraryError(err);
  } finally {
    gameLibraryLoading = false;
    renderGameLibrary();
  }
}

/**
 * Reloads the saved games. A full load (`allGames`, used at startup, by Refresh and after a
 * stale rename) reads every game's status and cover; otherwise only the games gamesToRead picks
 * are read. A call made while a load runs waits for that load, and a full load asked for
 * during a partial one runs after it.
 */
export function refreshGameLibrary({ allGames = true } = {}) {
  if (gameLibraryLoad && (gameLibraryLoadReadsAllGames || !allGames)) return gameLibraryLoad;
  const runningLoad = gameLibraryLoad;
  const load = (runningLoad ? runningLoad.then(() => loadGameLibrary(allGames)) : loadGameLibrary(allGames))
    .finally(() => {
      if (gameLibraryLoad === load) gameLibraryLoad = null;
    });
  gameLibraryLoad = load;
  gameLibraryLoadReadsAllGames = allGames;
  renderGameLibrary();
  return load;
}

/** Shows the Library again: a full load until one has succeeded, otherwise a partial one. */
export function revisitGameLibrary() {
  return refreshGameLibrary({ allGames: !gameLibraryLoaded || gameLibraryLoadFailed });
}

function setGameMenuOpen(card, open) {
  card.menu.classList.toggle("hidden", !open);
  card.menuButton.setAttribute("aria-expanded", String(open));
  card.root.classList.toggle("cc-game-card--menu-open", open);
}

function closeOtherGameMenus(openCard) {
  for (const card of gameCards.values()) {
    if (card !== openCard) setGameMenuOpen(card, false);
  }
}

function createGameCard(profileId) {
  gameCardSeq += 1;
  const domId = `game-card-${gameCardSeq}`;
  const actionButton = (className, action) => {
    const button = uiElement("button", className);
    button.type = "button";
    button.dataset.action = action;
    button.dataset.profileId = profileId;
    return button;
  };

  const root = uiElement("li", "cc-game-card");
  root.dataset.profileId = profileId;
  const open = actionButton("cc-game-card-open", "open");
  const cover = uiElement("span", "cc-game-cover");
  const name = uiElement("span", "cc-game-card-name");
  open.append(cover, name);
  open.addEventListener("click", () => runGameProfileAction("open", profileId));

  const body = uiElement("div", "cc-game-card-body");
  const tags = uiElement("div", "cc-game-card-tags");
  const engine = uiElement("span", "cc-badge");
  const chip = uiElement("span", "cc-chip");
  tags.append(engine, chip);
  const progress = uiElement("div", "cc-game-progress");
  progress.setAttribute("role", "progressbar");
  progress.setAttribute("aria-valuemin", "0");
  progress.setAttribute("aria-valuemax", "100");
  const bar = uiElement("div", "cc-game-progress-bar");
  progress.appendChild(bar);

  const actions = uiElement("div", "cc-game-card-actions");
  const primary = actionButton("cc-btn cc-btn-primary cc-game-card-primary", "primary");
  primary.addEventListener("click", () => {
    if (!primary.disabled) runGameProfileAction(primary.dataset.cardAction, profileId);
  });
  const menuWrap = uiElement("div", "cc-game-menu-wrap");
  const menuButton = actionButton("cc-icon-btn", "menu");
  menuButton.setAttribute("aria-expanded", "false");
  menuButton.setAttribute("aria-controls", `${domId}-menu`);
  const dots = uiElement("span", "cc-menu-dots");
  dots.setAttribute("aria-hidden", "true");
  dots.append(uiElement("span"), uiElement("span"), uiElement("span"));
  menuButton.appendChild(dots);
  const menu = uiElement("div", "cc-game-menu hidden");
  menu.id = `${domId}-menu`;
  const card = { root, cover, name, engine, chip, progress, bar, primary, menuButton, menu, menuItems: [] };
  for (const item of GAME_CARD_MENU_ITEMS) {
    const button = actionButton(item.danger ? "cc-game-menu-item cc-game-menu-item--danger" : "cc-game-menu-item", item.action);
    setTranslatedText(button, item.labelKey);
    button.addEventListener("click", () => {
      setGameMenuOpen(card, false);
      // Focus goes back to the menu button, as when Esc closes the menu, so it is not left on a
      // hidden item that a dialogue question would later return it to.
      menuButton.focus();
      runGameProfileAction(item.action, profileId);
    });
    menu.appendChild(button);
    card.menuItems.push(button);
  }
  menuButton.addEventListener("click", () => {
    const opening = menu.classList.contains("hidden");
    closeOtherGameMenus(card);
    setGameMenuOpen(card, opening);
    if (opening) card.menuItems[0].focus();
  });
  menuWrap.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || menu.classList.contains("hidden")) return;
    event.preventDefault();
    setGameMenuOpen(card, false);
    menuButton.focus();
  });
  // Moving focus or clicking outside the menu closes it.
  menuWrap.addEventListener("focusout", (event) => {
    if (!menuWrap.contains(event.relatedTarget)) setGameMenuOpen(card, false);
  });
  menuWrap.append(menuButton, menu);
  actions.append(primary, menuWrap);
  const reason = uiElement("p", "cc-game-card-reason hidden");
  reason.id = `${domId}-reason`;
  body.append(tags, progress, actions, reason);
  root.append(open, body);
  // A click on the card outside its buttons opens the game, like its name does.
  root.addEventListener("click", (event) => {
    if (!event.target.closest("button, .cc-game-menu")) runGameProfileAction("open", profileId);
  });
  card.reason = reason;
  return card;
}

function updateGameCard(card, profile, view, busy) {
  const name = userFacingGameName(profile);
  card.name.textContent = name;
  renderGameCover(card.cover, profile);
  if (profile.engine === "unknown") {
    setTranslatedText(card.engine, "gameCard.engineUnknown");
  } else {
    card.engine.removeAttribute("data-i18n");
    card.engine.textContent = labelFor(profile.engine);
  }
  card.root.dataset.state = view.state;
  card.chip.dataset.tone = view.attention ? GAME_CARD_ATTENTION_TONE : GAME_CARD_STATE_TONES[view.state];
  setTranslatedText(card.chip, view.labelKey, view.labelParams);

  // A run whose lines are not counted yet has no percent, so it shows no line.
  const showProgress = GAME_CARD_PROGRESS_STATES.includes(view.state) && view.percent !== null;
  card.progress.classList.toggle("hidden", !showProgress);
  if (showProgress) {
    card.progress.setAttribute("aria-valuenow", String(view.percent));
    setTranslatedLabel(card.progress, "gameCard.progress", { name });
    card.bar.style.width = `${view.percent}%`;
  }

  card.primary.dataset.cardAction = view.action;
  setTranslatedText(card.primary, GAME_CARD_ACTION_LABEL_KEYS[view.action]);
  card.primary.disabled = busy || Boolean(view.disabledReasonKey);
  if (view.disabledReasonKey) {
    setTranslatedText(card.reason, view.disabledReasonKey, view.disabledReasonParams);
    card.primary.setAttribute("aria-describedby", card.reason.id);
  } else {
    card.reason.textContent = "";
    card.reason.removeAttribute("data-i18n");
    card.primary.removeAttribute("aria-describedby");
  }
  card.reason.classList.toggle("hidden", !view.disabledReasonKey);

  setTranslatedLabel(card.menuButton, "gameCard.menu", { name });
  card.menuButton.disabled = busy;
  for (const item of card.menuItems) item.disabled = busy;
  if (busy) setGameMenuOpen(card, false);
}

function renderLibraryStatus() {
  const el = document.querySelector("#game-library-status");
  if (!el) return;
  const kind = gameLibraryErrorShown ? "error" : (!gameLibraryLoaded || gameLibraryLoading) ? "loading" : "count";
  el.dataset.state = kind === "error" ? "error" : kind === "loading" ? "analyzing" : "complete";
  setTranslatedText(el, LIBRARY_STATUS_KEYS[kind], kind === "count" ? { count: gameLibraryProfiles.length } : {});
}

export function renderGameLibrary() {
  const cardViews = gameLibraryProfiles.map((profile) => ({ profile, view: gameStatusFor(profile) }));
  renderKotoneCompanion(document.querySelector("#library-companion"), libraryCompanionView({
    loaded: gameLibraryLoaded,
    loading: gameLibraryLoading,
    failed: gameLibraryErrorShown,
    gameCount: gameLibraryProfiles.length,
    cards: cardViews.map(({ profile, view }) => ({
      name: userFacingGameName(profile),
      state: view.state,
      percent: view.percent,
    })),
  }));
  renderLibraryStatus();
  const list = document.querySelector("#game-library-list");
  if (!list) return;
  const empty = gameLibraryLoaded && !gameLibraryLoading && gameLibraryProfiles.length === 0;
  document.querySelector("#library-empty")?.classList.toggle("hidden", !empty);

  const shownIds = new Set();
  const cards = cardViews.map(({ profile, view }) => {
    let card = gameCards.get(profile.profile_id);
    if (!card) {
      card = createGameCard(profile.profile_id);
      gameCards.set(profile.profile_id, card);
    }
    shownIds.add(profile.profile_id);
    updateGameCard(card, profile, view, activeProfileOperations.has(profile.profile_id));
    return card.root;
  });
  for (const profileId of [...gameCards.keys()]) {
    if (!shownIds.has(profileId)) gameCards.delete(profileId);
  }
  // Re-inserting the same cards would drop keyboard focus, so the list changes only when needed.
  const current = [...list.children];
  if (current.length !== cards.length || cards.some((card, index) => current[index] !== card)) {
    list.replaceChildren(...cards);
  }
}

export function setProfileBusy(profileId, busy) {
  if (busy) activeProfileOperations.add(profileId);
  else activeProfileOperations.delete(profileId);
  renderGameLibrary();
}
