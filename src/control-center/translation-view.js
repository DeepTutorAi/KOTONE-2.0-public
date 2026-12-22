// What the Game page shows about a game's translation: the progress view, the setup checklist and
// the explanation of an install, update or removal result. Built from backend facts only, with no
// DOM and no Tauri access, so node tests can load it.

import {
  isRecord,
  optionalString,
  requireBoolean,
  requireChoice,
  requireString,
} from "../control-center-profile-validation.js";
import {
  AI_FAILED,
  AI_MISSING,
  AI_READY,
  CHARACTERS_DONE,
  CHARACTERS_NEEDED,
  characterReviewState,
  installedPatchIncomplete,
  installedPatchJobId,
  installResultNeedsAttention,
} from "./game-card-state.js";
import { ENGINE } from "./engine-view.js";

const INSTALL_MODES = Object.freeze(["install", "update", "uninstall"]);
const INSTALL_STEPS = ["remove", "build", "dry_run", "apply", "verify"];
const STEP_STATUSES = ["running", "done", "skipped", "failed"];
const GAME_FOLDER_STATES = ["unchanged", "original", "translated", "mixed", "unknown"];
const CHARACTER_REVIEWS = ["reviewed", "skipped"];

// The steps each mode runs, in order (translation_install.rs InstallMode::steps).
const MODE_STEPS = {
  install: ["build", "dry_run", "apply", "verify"],
  update: ["remove", "build", "dry_run", "apply", "verify"],
  uninstall: ["remove"],
};
const STEP_LABEL_KEYS = {
  remove: "install.step.removeOld",
  build: "install.step.build",
  dry_run: "install.step.check",
  apply: "install.step.apply",
  verify: "install.step.verify",
};
const UNINSTALL_STEP_LABEL_KEY = "install.step.removeTranslation";
// "passed" is a step that finished before this window attached, as done or skipped.
const STEP_STATUS_KEYS = {
  pending: "install.stepStatus.pending",
  running: "install.stepStatus.running",
  done: "install.stepStatus.done",
  skipped: "install.stepStatus.skipped",
  failed: "install.stepStatus.failed",
  passed: "install.stepStatus.passed",
};

// What each result code means, in plain words (the backend's InstallCode).
const INSTALL_RESULT_KEYS = {
  INSTALL_DONE: "install.result.installDone",
  REMOVE_DONE: "install.result.removeDone",
  NOT_TRANSLATED_YET: "install.result.notTranslatedYet",
  TRANSLATION_RUNNING: "install.result.translationRunning",
  ANOTHER_INSTALL_RUNNING: "install.result.anotherInstallRunning",
  GAME_FOLDER_MISSING: "install.result.gameFolderMissing",
  GAME_MARKER_UNREADABLE: "install.result.markerUnreadable",
  OLDER_TRANSLATION_INSTALLED: "install.result.olderInstalled",
  NOT_INSTALLED: "install.result.notInstalled",
  GAME_FILES_CHANGED: "install.result.gameFilesChanged",
  BUILD_FAILED: "install.result.buildFailed",
  CHECK_FAILED: "install.result.checkFailed",
  APPLY_FAILED_RESTORED: "install.result.applyFailedRestored",
  APPLY_FAILED_INCOMPLETE: "install.result.applyFailedIncomplete",
  VERIFY_FAILED: "install.result.verifyFailed",
  REMOVE_FAILED: "install.result.removeFailed",
  ORIGINALS_LOST: "install.result.originalsLost",
};
export const INSTALL_RESULT_CODES = Object.freeze(Object.keys(INSTALL_RESULT_KEYS));
// An update that removed the old translation and then stopped leaves the original game; these
// codes then say that instead of "nothing was changed".
const OLD_TRANSLATION_REMOVED_KEYS = {
  GAME_FILES_CHANGED: "install.result.gameFilesChangedAfterRemove",
  BUILD_FAILED: "install.result.buildFailedAfterRemove",
  CHECK_FAILED: "install.result.checkFailedAfterRemove",
  APPLY_FAILED_RESTORED: "install.result.applyFailedAfterRemove",
};
// A failed removal says what it left: nothing changed, or the original files back unrecorded.
const REMOVE_FAILED_KEYS = {
  unchanged: "install.result.removeFailedUnchanged",
  original: "install.result.removeFailedOriginal",
};
// Results that the same press can fix, and results whose files only a removal puts back.
const RETRY_CODES = ["ANOTHER_INSTALL_RUNNING", "CHECK_FAILED", "APPLY_FAILED_RESTORED", "APPLY_FAILED_INCOMPLETE", "REMOVE_FAILED", "ORIGINALS_LOST"];
const REMOVE_CODES = ["VERIFY_FAILED"];
// An install or update that stopped partway leaves its own translation recorded in the game, so
// only an install finishes it; an update would first try to remove it, which needs every file.
const RETRY_AS_INSTALL_CODES = ["APPLY_FAILED_INCOMPLETE"];

/** Checks get_game_setup_facts. */
export function normalizeGameSetupFacts(value) {
  if (!isRecord(value)) throw new Error("Backend game setup facts payload is not an object");
  return {
    profile_id: requireString(value.profile_id, "game_setup.profile_id"),
    characters_analyzed_at: optionalString(value.characters_analyzed_at),
    character_review: value.character_review == null
      ? null
      : requireChoice(value.character_review, CHARACTER_REVIEWS, "game_setup.character_review"),
  };
}

/** Checks an InstallResult from run_k4_translation_install or its finished event. */
export function normalizeInstallResult(value) {
  if (!isRecord(value)) throw new Error("Backend install result payload is not an object");
  return {
    profile_id: requireString(value.profile_id, "install_result.profile_id"),
    mode: requireChoice(value.mode, INSTALL_MODES, "install_result.mode"),
    code: requireChoice(value.code, INSTALL_RESULT_CODES, "install_result.code"),
    succeeded: requireBoolean(value.succeeded, "install_result.succeeded"),
    game_folder: requireChoice(value.game_folder, GAME_FOLDER_STATES, "install_result.game_folder"),
    failed_step: value.failed_step == null ? null : requireChoice(value.failed_step, INSTALL_STEPS, "install_result.failed_step"),
    job_id: optionalString(value.job_id),
    detail: optionalString(value.detail),
  };
}

/** Checks one k4-translation-install-progress event. */
export function normalizeInstallProgressEvent(value) {
  if (!isRecord(value)) throw new Error("Backend install progress payload is not an object");
  return {
    profile_id: requireString(value.profile_id, "install_progress.profile_id"),
    mode: requireChoice(value.mode, INSTALL_MODES, "install_progress.mode"),
    step: requireChoice(value.step, INSTALL_STEPS, "install_progress.step"),
    status: requireChoice(value.status, STEP_STATUSES, "install_progress.status"),
    code: value.code == null ? null : requireChoice(value.code, INSTALL_RESULT_CODES, "install_progress.code"),
  };
}

/** Checks get_k4_translation_install_status. */
export function normalizeInstallStatus(value) {
  if (!isRecord(value)) throw new Error("Backend install status payload is not an object");
  const active = value.active == null ? null : {
    profile_id: requireString(value.active.profile_id, "install_status.active.profile_id"),
    game_name: requireString(value.active.game_name, "install_status.active.game_name"),
    mode: requireChoice(value.active.mode, INSTALL_MODES, "install_status.active.mode"),
    step: value.active.step == null ? null : requireChoice(value.active.step, INSTALL_STEPS, "install_status.active.step"),
  };
  return {
    active,
    last_result: value.last_result == null ? null : normalizeInstallResult(value.last_result),
  };
}

/**
 * The step statuses of a run this window attaches to while it runs `step`: the steps before it
 * have finished (done or skipped, which the backend does not report again).
 */
export function attachedInstallStatuses(mode, step) {
  const steps = MODE_STEPS[mode];
  const current = steps.indexOf(step);
  if (current < 0) return {};
  return Object.fromEntries(steps.slice(0, current + 1).map((name, index) => [name, index < current ? "passed" : "running"]));
}

/** One row per step of `mode`, in order, with its label and status (pending when not reported). */
export function installStepRows(mode, statuses = {}) {
  return MODE_STEPS[mode].map((step) => {
    const status = statuses[step] || "pending";
    return {
      step,
      labelKey: mode === "uninstall" ? UNINSTALL_STEP_LABEL_KEY : STEP_LABEL_KEYS[step],
      status,
      statusKey: STEP_STATUS_KEYS[status],
    };
  });
}

/**
 * How an install, update or removal result is explained. `messageKey` is the plain explanation,
 * `kotoneKey` Kotone's opening line for the dialogue box, `choices` the recovery choices that
 * apply, last of all "close", and `retryMode` the mode the "retry" choice runs. "details" (the
 * technical detail) is offered in developer mode only.
 */
export function installResultView(result, { developerMode = false } = {}) {
  const code = result.code;
  const refused = !result.succeeded && result.failed_step === null;
  const removedOld = result.mode === "update"
    && result.game_folder === "original"
    && result.failed_step !== "remove"
    && Object.hasOwn(OLD_TRANSLATION_REMOVED_KEYS, code);
  const messageKey = code === "REMOVE_FAILED"
    ? REMOVE_FAILED_KEYS[result.game_folder] || INSTALL_RESULT_KEYS.REMOVE_FAILED
    : removedOld ? OLD_TRANSLATION_REMOVED_KEYS[code] : INSTALL_RESULT_KEYS[code];
  const choices = [];
  if (RETRY_CODES.includes(code) || (code === "BUILD_FAILED" && result.failed_step === "build")) choices.push("retry");
  if (REMOVE_CODES.includes(code)) choices.push("remove");
  if (developerMode && result.detail) choices.push("details");
  choices.push("close");
  return {
    succeeded: result.succeeded,
    refused,
    messageKey,
    kotoneKey: refused ? "kotone.installRefused" : "kotone.installFailed",
    choices,
    retryMode: RETRY_AS_INSTALL_CODES.includes(code) ? "install" : result.mode,
  };
}

// Kotone's line in the progress view for each install mode.
const INSTALL_KOTONE_KEYS = {
  install: "kotone.progressInstalling",
  update: "kotone.progressUpdating",
  uninstall: "kotone.progressRemoving",
};
// Plain phase text for this window's own translation run (k4RunState.phase).
const RUN_PHASE_KEYS = {
  characters: "progress.phase.characters",
  preparing_ai: "progress.phase.preparingAi",
  checking: "progress.phase.checking",
  pausing: "progress.phase.pausing",
  finishing: "progress.phase.finishing",
};
const STATE_TONES = {
  translating: "accent",
  installing: "accent",
  paused: "warning",
  installed: "success",
  translated: "success",
  update_available: "accent",
  changed: "warning",
  remove_first: "warning",
  error: "danger",
  missing: "danger",
  unknown: "warning",
};
const PROBLEM_STATES = ["error", "missing", "unknown"];
// What the note says when the game's next step needs an explanation.
const STATE_NOTE_KEYS = {
  changed: "progress.note.changed",
  remove_first: "progress.note.removeFirst",
};
// States in which an install result still describes what the user sees.
const INSTALL_RESULT_STATES = ["translated", "installed", "update_available", "error"];
// A status whose game folder needs its next step to be whole again (gameCardState `attention`).
const ATTENTION_TONE = "warning";
// States of a finished translation some of whose lines stay in the game's own language.
const UNTRANSLATED_NOTE_KEYS = {
  translated: "progress.note.untranslated",
  update_available: "progress.note.untranslated",
  installed: "progress.note.untranslatedInstalled",
};
const INCOMPLETE_INSTALL_KEY = "setup.install.partial";

/**
 * The Game page's translation progress view.
 *
 * - status: the game's status (gameCardState).
 * - run: this window's view of the game's translation run as { phase, notice, completed, total,
 *   failed }, where `phase` is one of RUN_PHASE_KEYS or "", `notice` what a cloud AI is waiting
 *   for as { key, params } or null, the counts are the backend's and `failed` counts the lines
 *   that did not pass yet.
 * - install: the install this window watches for the game as { mode, statuses }, or null.
 * - lastInstall: the game's latest finished install, update or removal, or null.
 * - failed: whether the last run step of the game ended in an error, whose text is shown beside
 *   the main button.
 *
 * The bar shows only a percent the backend's counts give; without one it is indeterminate.
 */
export function translationProgressView({ status, run = {}, install = null, lastInstall = null, failed: runFailed = false }) {
  const view = {
    headlineKey: status.labelKey,
    headlineParams: status.labelParams,
    tone: status.attention ? ATTENTION_TONE : STATE_TONES[status.state] || "muted",
    pose: null,
    kotoneKey: null,
    bar: null,
    // True while a translation or an install is working, which the bar shows with a light shimmer.
    running: false,
    phaseKey: null,
    phaseParams: {},
    steps: null,
    noteKey: null,
    noteParams: {},
    // The backend finishes a translation or an install also after the window closed.
    trayNote: false,
  };
  const completed = Number(run.completed) || 0;
  const total = Number(run.total) || 0;
  const failed = Number(run.failed) || 0;
  if (status.state === "installing" && install) {
    view.steps = installStepRows(install.mode, install.statuses);
    view.phaseKey = view.steps.find((row) => row.status === "running")?.labelKey ?? null;
    view.bar = { percent: null };
    view.running = true;
    view.pose = "translating";
    view.kotoneKey = INSTALL_KOTONE_KEYS[install.mode];
    view.trayNote = true;
  } else if (status.state === "translating") {
    view.bar = { percent: status.percent };
    view.running = true;
    // Lines that did not pass are counted here; the run goes on and Resume tries them again.
    if (Object.hasOwn(RUN_PHASE_KEYS, run.phase)) view.phaseKey = RUN_PHASE_KEYS[run.phase];
    else if (run.notice) Object.assign(view, { phaseKey: run.notice.key, phaseParams: run.notice.params });
    else if (total > 0 && failed > 0) Object.assign(view, { phaseKey: "progress.phase.translatingFailed", phaseParams: { completed, total, count: failed } });
    else if (total > 0) Object.assign(view, { phaseKey: "progress.phase.translating", phaseParams: { completed, total } });
    else view.phaseKey = RUN_PHASE_KEYS.preparing_ai;
    view.pose = "translating";
    // Kotone line stays the same while the percent moves, so her bubble is not re-announced.
    view.kotoneKey = status.percent === null ? "kotone.progressStarting" : "kotone.progressTranslating";
    view.trayNote = true;
  } else if (status.state === "paused") {
    view.bar = { percent: status.percent };
    // Only when every line was tried is the next press about the lines that did not pass.
    if (failed > 0 && completed + failed >= total) Object.assign(view, { phaseKey: "progress.phase.pausedFailed", phaseParams: { count: failed } });
    else Object.assign(view, { phaseKey: "progress.phase.paused", phaseParams: { completed, total } });
  } else if (status.state === "installed") {
    view.pose = "success";
    view.kotoneKey = "kotone.progressInstalled";
  } else if (PROBLEM_STATES.includes(status.state)) {
    view.pose = "error";
    view.kotoneKey = "kotone.progressProblem";
  }
  if (runFailed && !view.running) {
    view.pose = "error";
    view.kotoneKey = "kotone.progressProblem";
  }
  if (isRecord(lastInstall) && !lastInstall.succeeded && INSTALL_RESULT_STATES.includes(status.state)) {
    view.noteKey = installResultView(lastInstall).messageKey;
  } else if (status.attention) {
    view.noteKey = INCOMPLETE_INSTALL_KEY;
  } else if (Object.hasOwn(STATE_NOTE_KEYS, status.state)) {
    view.noteKey = STATE_NOTE_KEYS[status.state];
  } else if (UNTRANSLATED_NOTE_KEYS[status.state] && status.untranslated > 0) {
    view.noteKey = UNTRANSLATED_NOTE_KEYS[status.state];
    view.noteParams = { count: status.untranslated };
  }
  return view;
}

/**
 * Why Analyze again and Locate game wait for the open game, as a text key, or null when they
 * can run: the backend refuses to move a game while it translates or while Kotone changes its
 * files. `filesChanging` is this window's own install or patch step for the game.
 */
export function relinkBlockedReasonKey(status, { filesChanging = false } = {}) {
  if (status.state === "translating") return "game.relinkBlocked.translating";
  if (status.state === "installing" || filesChanging) return "game.relinkBlocked.installing";
  return null;
}

// Item states: done, needs action, a problem, still checking, working now, or waiting for an
// earlier step. Each has a visible word, so the state never depends on colour alone.
export const SETUP_ITEM_STATE_KEYS = Object.freeze({
  done: "setup.state.done",
  action: "setup.state.action",
  problem: "setup.state.problem",
  checking: "setup.state.checking",
  working: "setup.state.working",
  waiting: "setup.state.waiting",
});
const JOB_PROBLEM_KEYS = {
  blocked_needs_font_plan: "jobs.state.needsFont",
  blocked_manual_review: "jobs.state.needsReview",
};

const SETUP_ITEM_LABEL_KEYS = {
  files: "setup.item.files",
  characters: "setup.item.characters",
  ai: "setup.item.ai",
  translation: "setup.item.translation",
  install: "setup.item.install",
};

function item(id, state, valueKey, valueParams = {}, action = null) {
  return { id, labelKey: SETUP_ITEM_LABEL_KEYS[id], state, stateKey: SETUP_ITEM_STATE_KEYS[state], valueKey, valueParams, action };
}

function filesItem(profile) {
  if (profile.installation_status !== "available") return item("files", "problem", "setup.files.missing", {}, "locate");
  return item("files", "done", "setup.files.found");
}

function charactersItem(facts) {
  const setup = facts.setup;
  if (setup?.character_review === "reviewed") return item("characters", "done", "setup.characters.reviewed");
  if (setup?.character_review === "skipped") return item("characters", "done", "setup.characters.skipped");
  if (facts.job) return item("characters", "done", "setup.characters.inUse");
  const state = characterReviewState(facts);
  if (state === CHARACTERS_NEEDED) {
    return setup?.characters_analyzed_at
      ? item("characters", "action", "setup.characters.toReview", { count: facts.characters.total }, "review_characters")
      : item("characters", "action", "setup.characters.notAnalyzed", {}, "review_characters");
  }
  if (state !== CHARACTERS_DONE) return item("characters", "checking", "setup.checking");
  return facts.characters.total === 0
    ? item("characters", "done", "setup.characters.noSpeakers")
    : item("characters", "done", "setup.characters.confirmed");
}

function aiItem(ai, aiModel, engine) {
  if (engine?.engine === ENGINE.COLAB) return item("ai", "done", "setup.ai.colab");
  if (engine?.engine === ENGINE.GEMINI) {
    if (ai === AI_MISSING) return item("ai", "action", "setup.ai.geminiMissing", {}, "setup_ai");
    return ai === AI_READY
      ? item("ai", "done", "setup.ai.gemini", { model: engine.geminiModel })
      : item("ai", "problem", "engine.gemini.keyUnreadable");
  }
  if (ai === AI_MISSING) return item("ai", "action", "setup.ai.missing", {}, "setup_ai");
  if (ai === AI_FAILED) return item("ai", "problem", "wizard.ai.unknown");
  if (ai !== AI_READY) return item("ai", "checking", "setup.checking");
  return item("ai", "done", aiModel.running ? "setup.ai.running" : "setup.ai.startsWhenNeeded", { model: aiModel.name });
}

function translationItem(status, facts) {
  if (status.state === "translating") return item("translation", "working", "setup.translation.running");
  const job = facts.job;
  if (!job) return item("translation", "action", "setup.translation.notStarted");
  if (Object.hasOwn(JOB_PROBLEM_KEYS, job.job_state)) return item("translation", "problem", JOB_PROBLEM_KEYS[job.job_state]);
  if (job.job_state === "stale_source_changed") return item("translation", "action", "setup.files.changed");
  if (!isRecord(facts.progress)) return item("translation", "checking", "setup.checking");
  const { attempted, completed, total } = facts.progress;
  if (total > 0 && completed >= total) return item("translation", "done", "setup.translation.complete", { total });
  if (completed > 0 && attempted >= total) return item("translation", "done", "setup.translation.completePartly", { completed, total });
  return item("translation", "action", "setup.translation.partial", { completed, total });
}

function installItem(status, facts, marker, lastInstall) {
  if (status.state === "installing") return item("install", "working", "setup.install.running");
  if (installResultNeedsAttention(lastInstall)) {
    return item("install", "problem", installResultView(lastInstall).messageKey);
  }
  if (marker === undefined) return item("install", "checking", "setup.checking");
  if (!isRecord(marker) || marker.state === "error") return item("install", "problem", "setup.install.unreadable");
  if (marker.state === "invalid") return item("install", "problem", "install.result.markerUnreadable");
  if (installedPatchIncomplete(marker)) return item("install", "problem", INCOMPLETE_INSTALL_KEY);
  if (status.state === "installed") return item("install", "done", "setup.install.installed");
  if (status.state === "update_available") return item("install", "action", "setup.install.updateAvailable");
  if (installedPatchJobId(marker)) return item("install", "done", "setup.install.earlier");
  if (status.state === "translated") return item("install", "action", "setup.install.notInstalled");
  return item("install", "waiting", "setup.install.afterTranslation");
}

/**
 * The Game page's setup checklist, one item per step a game needs before it can be played:
 * game files, characters, the local AI, the translation and the install in the game. Each item
 * is { id, labelKey, state, stateKey, valueKey, valueParams, action } where `action` names the
 * button that fixes it (locate, review_characters or setup_ai), or null.
 *
 * - profile: the saved game; facts, marker and lastInstall as for gameCardState.
 * - status: the game's status (gameCardState).
 * - ai: AI_READY, AI_MISSING, AI_UNKNOWN or AI_FAILED; aiModel: { name, running } of the local model.
 */
export function setupChecklistItems({ profile, status, facts, marker, ai, aiModel, engine = null }) {
  if (!isRecord(facts) || facts.status !== "loaded") {
    return [
      filesItem(profile),
      item("characters", "checking", "setup.checking"),
      aiItem(ai, aiModel, engine),
      item("translation", "checking", "setup.checking"),
      item("install", "checking", "setup.checking"),
    ];
  }
  return [
    filesItem(profile),
    charactersItem(facts),
    aiItem(ai, aiModel, engine),
    translationItem(status, facts),
    installItem(status, facts, marker, facts.lastInstall),
  ];
}
