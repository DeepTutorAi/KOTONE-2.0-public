// What a Library game card shows, decided from per-game backend facts, and the cover rules.
// No DOM and no Tauri access, so node tests can load it.

import {
  isRecord,
  k4CanPlayFromMarkerStatus,
  optionalString,
  requireString,
} from "../control-center-profile-validation.js";

// Translation job states that stop work until the user acts on the Game page.
const BLOCKED_JOB_STATES = ["blocked_needs_font_plan", "blocked_manual_review"];
const SOURCE_CHANGED_JOB_STATE = "stale_source_changed";
const ARTIFACT_OUTDATED_BLOCKER = "artifact_outdated";
// Marker operation statuses that mean Kotone's translation files are in the game folder. A
// "blocked" marker is written when the final check of an applied translation failed, so its
// files may be in the folder but are not known to be whole (translation_job.rs
// static_patch_marker_holds_applied_patch).
const PATCH_IN_GAME_STATUSES = ["applied", "verified", "blocked"];
const PATCH_CHECK_FAILED_STATUS = "blocked";

const STATE_LABEL_KEYS = {
  checking: "gameCard.state.checking",
  unknown: "gameCard.state.unknown",
  translating: "gameCard.state.translating",
  paused: "gameCard.state.paused",
  ready: "gameCard.state.ready",
  needs_characters: "gameCard.state.needsCharacters",
  setup_ai: "gameCard.state.setupAi",
  translated: "gameCard.state.translated",
  installing: "gameCard.state.installing",
  installed: "gameCard.state.installed",
  update_available: "gameCard.state.updateAvailable",
  changed: "gameCard.state.changed",
  remove_first: "gameCard.state.removeFirst",
  missing: "gameCard.state.missing",
  error: "gameCard.state.error",
};
const TRANSLATED_PARTLY_LABEL_KEY = "gameCard.state.translatedPartly";
const STARTING_LABEL_KEY = "gameCard.state.starting";
const INSTALL_PROBLEM_LABEL_KEY = "gameCard.state.installProblem";
const INSTALLING_LABEL_KEYS = {
  install: "gameCard.state.installing",
  update: "gameCard.state.updating",
  uninstall: "gameCard.state.removing",
};

const STATE_ACTIONS = {
  checking: "open",
  unknown: "refresh",
  translating: "pause",
  paused: "resume",
  ready: "start",
  // A game whose characters or local AI still need the user continues in the add-game wizard.
  needs_characters: "continue_setup",
  setup_ai: "continue_setup",
  translated: "install",
  installing: "open",
  installed: "play",
  update_available: "update",
  // The game was updated after it was translated: only its new lines are left to translate.
  changed: "resume",
  // An earlier translation is in the game, whose translated files cannot be read as its text.
  remove_first: "uninstall",
  missing: "locate",
  error: "fix",
};

export const GAME_CARD_ACTION_LABEL_KEYS = Object.freeze({
  open: "gameCard.action.open",
  refresh: "gameCard.action.refresh",
  pause: "gameCard.action.pause",
  resume: "gameCard.action.resume",
  start: "gameCard.action.start",
  continue_setup: "gameCard.action.continueSetup",
  review_characters: "gameCard.action.reviewCharacters",
  setup_ai: "gameCard.action.setupAi",
  install: "gameCard.action.install",
  play: "gameCard.action.play",
  update: "gameCard.action.update",
  uninstall: "gameCard.action.uninstall",
  locate: "gameCard.action.locate",
  fix: "gameCard.action.fix",
});

export const GAME_CARD_STATES = Object.freeze(Object.keys(STATE_LABEL_KEYS));

const ONE_TRANSLATION_AT_A_TIME_KEY = "gameCard.reason.oneAtATime";
const ANOTHER_INSTALL_KEY = "gameCard.reason.anotherInstall";
// The patch marker state of Kotone's files in the game folder that match their record, and of a
// game whose translated files were all replaced since, for example by an update.
const MARKER_CURRENT = "current";
const MARKER_REMOVED = "removed";

// Status of the running-translation check (state.js runningGeneration.status).
export const GENERATION_UNCHECKED = "unchecked";
export const GENERATION_KNOWN = "known";
export const GENERATION_FAILED = "failed";

// Whether the local AI model can translate: installed, missing (the user has to set it up), not
// known yet, or not known because the last read of the model gate failed.
export const AI_READY = "ready";
export const AI_MISSING = "missing";
export const AI_UNKNOWN = "unknown";
export const AI_FAILED = "failed";

/** The local AI readiness from the model gate of get_k4_static_pipeline_status. */
export function aiReadinessFromGate(gate) {
  if (!isRecord(gate) || !isRecord(gate.runtime_status)) return AI_UNKNOWN;
  return gate.runtime_status.installed_state === "installed" ? AI_READY : AI_MISSING;
}

// Character review progress of a game that has no translation yet.
export const CHARACTERS_DONE = "done";
export const CHARACTERS_NEEDED = "needed";
export const CHARACTERS_UNKNOWN = "unknown";

/**
 * Whether the character step of a game without a translation is done. `facts.setup` holds
 * get_game_setup_facts ({ characters_analyzed_at, character_review }) and `facts.characters`
 * the saved rows as { total, verified }. The step is done when the user finished or skipped the
 * review, confirmed a character, or the analysis found no named speakers; an analysis that never
 * ran still needs the user.
 */
export function characterReviewState(facts) {
  const setup = isRecord(facts) ? facts.setup : null;
  if (!isRecord(setup)) return CHARACTERS_UNKNOWN;
  if (setup.character_review) return CHARACTERS_DONE;
  if (!setup.characters_analyzed_at) return CHARACTERS_NEEDED;
  if (!isRecord(facts.characters)) return CHARACTERS_UNKNOWN;
  if (facts.characters.total === 0 || facts.characters.verified > 0) return CHARACTERS_DONE;
  return CHARACTERS_NEEDED;
}

/** The job whose translation files the game folder holds, from its patch marker, or null. */
export function installedPatchJobId(markerStatus) {
  if (!isRecord(markerStatus) || !isRecord(markerStatus.marker) || markerStatus.state === MARKER_REMOVED) return null;
  if (!PATCH_IN_GAME_STATUSES.includes(markerStatus.marker.operation_status)) return null;
  return optionalString(markerStatus.marker.job_id);
}

/**
 * True when the marker records Kotone's translation as in the game folder but the files are not
 * known to be whole: an install that stopped partway, files changed afterwards, or a final check
 * that failed.
 */
export function installedPatchIncomplete(markerStatus) {
  return Boolean(installedPatchJobId(markerStatus))
    && (markerStatus.state !== MARKER_CURRENT || markerStatus.marker.operation_status === PATCH_CHECK_FAILED_STATUS);
}

/**
 * True when a finished install, update or removal left the game folder in a state the user has
 * to act on: translated files that were not recorded or not checked, a mix of translated and
 * original files, an unknown state, or a removal that did not finish. An update that removed the
 * old translation and then stopped leaves the original game, which installing again fixes.
 */
export function installResultNeedsAttention(result) {
  if (!isRecord(result) || result.succeeded || result.game_folder === "unchanged") return false;
  return !(result.game_folder === "original" && result.mode !== "uninstall");
}

/** Whole percent of `completed` out of `total`, never above 100; 0 when the total is unknown. */
export function gameProgressPercent(completed, total) {
  const done = Number(completed);
  const all = Number(total);
  if (!Number.isFinite(done) || !Number.isFinite(all) || all <= 0) return 0;
  return Math.max(0, Math.min(100, Math.floor((done / all) * 100)));
}

// `attention` marks a state whose action is still the next step but whose game folder needs that
// step to be whole again; its label and tone say so. `untranslated` counts the lines of a finished
// translation that stay in the game's own language.
function cardView(state, { labelKey = STATE_LABEL_KEYS[state], percent = null, untranslated = 0, disabledReason = null, attention = false } = {}) {
  return {
    state,
    labelKey,
    labelParams: percent === null ? { count: untranslated } : { percent },
    percent,
    untranslated,
    action: STATE_ACTIONS[state],
    disabledReasonKey: disabledReason ? disabledReason.key : null,
    disabledReasonParams: disabledReason ? disabledReason.params : {},
    attention,
  };
}

/**
 * The state, label, single next-step action and disabled reason of one saved game. Its Library
 * card and its Game page both show this.
 *
 * - profileId: the card's game.
 * - installationStatus: the profile's installation_status ("available" when its files are there).
 * - generation: { status, generation } for the translation the backend runs for any game;
 *   status is "unchecked" before the first check, "known" when `generation` holds the
 *   normalized get_active_k4_generation result (or null), and "failed" when the check failed.
 * - facts: undefined or { status: "loading" } while loading, { status: "failed" } when a read
 *   failed, or { status: "loaded", job, setup, characters, progress, artifact, lastInstall } where
 *   `job` is the latest translation job (null when none), `setup` the game's setup facts,
 *   `characters` is { total, verified } (read only without a job), `progress` and `artifact` are
 *   that job's progress summary and artifact status, and `lastInstall` is the latest finished
 *   install, update or removal (or null).
 * - marker: the game's patch marker status, or undefined when it has not been checked.
 * - targetLanguage: the selected target language.
 * - ai: AI_READY, AI_MISSING, AI_UNKNOWN or AI_FAILED for the local AI model.
 * - activeInstall: the install, update or removal running now for any game, or null.
 *
 * Missing or failed facts, and an AI readiness not known, give "checking" or "unknown", never a
 * ready state.
 */
export function gameCardState({
  profileId,
  installationStatus,
  generation,
  facts,
  marker,
  targetLanguage,
  ai = AI_UNKNOWN,
  activeInstall = null,
}) {
  const generationKnown = generation?.status === GENERATION_KNOWN;
  const running = generationKnown ? generation.generation : null;
  if (running && running.profile_id === profileId) {
    // The total is 0 while the local AI starts; no percent is shown until lines are counted.
    return running.total > 0
      ? cardView("translating", { percent: gameProgressPercent(running.completed, running.total) })
      : cardView("translating", { labelKey: STARTING_LABEL_KEY });
  }
  if (activeInstall?.profile_id === profileId) {
    return cardView("installing", { labelKey: INSTALLING_LABEL_KEYS[activeInstall.mode] });
  }
  if (installationStatus !== "available") return cardView("missing");
  if (generation?.status === GENERATION_FAILED) return cardView("unknown");
  if (!generationKnown || !isRecord(facts) || facts.status === "loading") return cardView("checking");
  if (facts.status !== "loaded") return cardView("unknown");
  if (installResultNeedsAttention(facts.lastInstall)) {
    return cardView("error", { labelKey: INSTALL_PROBLEM_LABEL_KEY });
  }

  const startReason = running
    ? { key: ONE_TRANSLATION_AT_A_TIME_KEY, params: { name: running.game_name } }
    : null;
  const installReason = activeInstall
    ? { key: ANOTHER_INSTALL_KEY, params: { name: activeInstall.game_name } }
    : null;
  // Starting or resuming needs the local AI: a readiness not known yet is still being checked,
  // and one whose read failed is unknown until it is checked again.
  const aiStateForTranslating = () => {
    if (ai === AI_MISSING) return cardView("setup_ai");
    if (ai === AI_FAILED) return cardView("unknown");
    if (ai !== AI_READY) return cardView("checking");
    return null;
  };
  const job = facts.job;
  const patchInGame = installedPatchJobId(marker);
  if (!job && patchInGame) return cardView("remove_first", { disabledReason: installReason });
  if (!job) {
    const characters = characterReviewState(facts);
    if (characters === CHARACTERS_UNKNOWN) return cardView("unknown");
    if (characters === CHARACTERS_NEEDED) return cardView("needs_characters");
    return aiStateForTranslating() || cardView("ready", { disabledReason: startReason });
  }
  if (BLOCKED_JOB_STATES.includes(job.job_state)) return cardView("error");
  if (!isRecord(facts.progress) || !isRecord(facts.artifact)) return cardView("unknown");
  if (marker === undefined) return cardView("checking");
  if (!isRecord(marker) || marker.state === "error") return cardView("unknown");
  if (job.job_state === SOURCE_CHANGED_JOB_STATE) {
    return patchInGame
      ? cardView("remove_first", { labelKey: STATE_LABEL_KEYS.changed, disabledReason: installReason })
      : aiStateForTranslating() || cardView("changed", { disabledReason: startReason });
  }

  const { attempted, completed, total } = facts.progress;
  const untranslated = Math.max(0, total - completed);
  if (k4CanPlayFromMarkerStatus(marker, { targetLanguage, jobId: job.job_id })) {
    const blockers = Array.isArray(facts.artifact.blockers) ? facts.artifact.blockers : [];
    const outdated = blockers.some((blocker) => blocker.code === ARTIFACT_OUTDATED_BLOCKER);
    return outdated
      ? cardView("update_available", { untranslated, disabledReason: installReason })
      : cardView("installed", { untranslated });
  }
  // Lines that kept failing their check stay in the game's own language and hold nothing back.
  if (completed > 0 && attempted >= total) {
    // Installing builds from the saved lines and never needs the AI. A game that holds an
    // earlier translation is updated, which removes that one first. Files that no longer match
    // their record are named a problem; installing this translation again completes them.
    const incomplete = installedPatchIncomplete(marker);
    const state = patchInGame && patchInGame !== job.job_id ? "update_available" : "translated";
    const partly = untranslated > 0 && state === "translated" ? TRANSLATED_PARTLY_LABEL_KEY : undefined;
    return cardView(state, {
      labelKey: incomplete ? INSTALL_PROBLEM_LABEL_KEY : partly,
      untranslated,
      disabledReason: installReason,
      attention: incomplete,
    });
  }
  // A translation goes on from the game's own files, never from translated ones.
  if (patchInGame) return cardView("remove_first", { disabledReason: installReason });
  return aiStateForTranslating()
    || cardView("paused", { percent: gameProgressPercent(completed, total), disabledReason: startReason });
}

const COVER_SOURCES = ["auto", "user", "none_found"];

/** Checks one GameCover payload from the cover commands. */
export function normalizeGameCover(value) {
  if (!isRecord(value)) throw new Error("Backend game cover payload is not an object");
  if (!COVER_SOURCES.includes(value.source)) throw new Error("Backend game cover payload has an unknown source");
  return {
    profile_id: requireString(value.profile_id, "cover.profile_id"),
    file_path: optionalString(value.file_path),
    source: value.source,
    updated_at: optionalString(value.updated_at),
  };
}

/**
 * True when ensure_game_cover should run for a game: it has no stored cover row, or its copied
 * file went missing. A stored "none_found" is final until the user resets it.
 */
export function coverNeedsEnsure(cover) {
  if (!isRecord(cover)) return true;
  return cover.file_path === null && cover.source !== "none_found";
}

const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });
// Thai vowels written before their consonant (เ แ โ ใ ไ); on its own such a vowel is no
// recognisable start of a name.
const LEADING_THAI_VOWEL = /^[เ-ไ]$/;

/**
 * The first character of a game name, shown on the cover placeholder. A leading Thai vowel is
 * shown with the character after it.
 */
export function gameInitial(name) {
  const segments = graphemes.segment(String(name ?? "").trim())[Symbol.iterator]();
  const first = segments.next();
  if (first.done) return "?";
  const initial = first.value.segment;
  if (!LEADING_THAI_VOWEL.test(initial)) return initial.toLocaleUpperCase();
  const next = segments.next();
  return next.done ? initial : `${initial}${next.value.segment}`;
}
