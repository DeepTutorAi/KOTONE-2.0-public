// The add-game wizard decided from backend facts: the step a saved game continues at, what the
// game check found, the step indicator, the local AI step and the main button of the translate
// and install steps. No DOM and no Tauri access, so node tests can load it.

import { isRecord, optionalString } from "../control-center-profile-validation.js";
import { AI_MISSING, AI_READY, gameCardState } from "./game-card-state.js";
import { ENGINE } from "./engine-view.js";

/** The wizard's steps by number. */
export const WIZARD_STEP = Object.freeze({
  CHOOSE: 1,
  CHECK: 2,
  LANGUAGE: 3,
  CHARACTERS: 4,
  AI: 5,
  TRANSLATE: 6,
  INSTALL: 7,
});
const STEP_LABEL_KEYS = {
  [WIZARD_STEP.CHOOSE]: "wizard.step.choose",
  [WIZARD_STEP.CHECK]: "wizard.step.check",
  [WIZARD_STEP.LANGUAGE]: "wizard.step.language",
  [WIZARD_STEP.CHARACTERS]: "wizard.step.characters",
  [WIZARD_STEP.AI]: "wizard.step.ai",
  [WIZARD_STEP.TRANSLATE]: "wizard.step.translate",
  [WIZARD_STEP.INSTALL]: "wizard.step.install",
};
/** Every step of adding a new game, and the steps of checking a saved game again. */
export const ADD_GAME_STEPS = Object.freeze(Object.values(WIZARD_STEP));
export const RELINK_STEPS = Object.freeze([WIZARD_STEP.CHOOSE, WIZARD_STEP.CHECK]);

/** The text key of a step's name, which is also its heading. */
export function wizardStepLabelKey(step) {
  if (!Object.hasOwn(STEP_LABEL_KEYS, step)) throw new Error(`Unknown wizard step: ${step}`);
  return STEP_LABEL_KEYS[step];
}

// A saved game continues at the first step whose work is not done, by its status (gameCardState).
const STEP_FOR_GAME_STATE = {
  needs_characters: WIZARD_STEP.CHARACTERS,
  setup_ai: WIZARD_STEP.AI,
  ready: WIZARD_STEP.TRANSLATE,
  remove_first: WIZARD_STEP.TRANSLATE,
  changed: WIZARD_STEP.TRANSLATE,
  paused: WIZARD_STEP.TRANSLATE,
  translating: WIZARD_STEP.TRANSLATE,
  translated: WIZARD_STEP.INSTALL,
  update_available: WIZARD_STEP.INSTALL,
  installing: WIZARD_STEP.INSTALL,
  installed: WIZARD_STEP.INSTALL,
};

/**
 * The step a saved game continues the wizard at, from the inputs of gameCardState: 4 characters,
 * 5 the local AI, 6 translate or 7 install and play. Steps 1-3 choose and save a game, which a
 * saved game has done. null while the game's status is still being checked or not known, and
 * when its Game page has to explain a problem first (files missing or changed, an error).
 */
export function wizardStepForGame(input) {
  const { state } = gameCardState(input);
  return Object.hasOwn(STEP_FOR_GAME_STATE, state) ? STEP_FOR_GAME_STATE[state] : null;
}

const STEP_STATUS_KEYS = {
  done: "wizard.stepStatus.done",
  current: "wizard.stepStatus.current",
  upcoming: "wizard.stepStatus.upcoming",
};

/**
 * The step indicator: one row per step of `steps`, done before `current`, then current, then
 * upcoming. Each row carries a status word, so the state never depends on colour alone.
 */
export function wizardStepRows(current, steps) {
  return steps.map((step, index) => {
    const status = step < current ? "done" : step === current ? "current" : "upcoming";
    return { step, position: index + 1, labelKey: wizardStepLabelKey(step), status, statusKey: STEP_STATUS_KEYS[status] };
  });
}

// What the analysis' translation_support (source_capability.rs TranslationSupport) means here: the
// answer Start translation would give. Any other value means an engine Kotone cannot translate.
const SUPPORT_READY = "ready";
const SUPPORT_VERDICTS = {
  unsafe_game: "unsafe",
  needs_thai_font: "needs_font",
  text_not_readable: "unreadable",
};
const UNCERTAIN_CLASSIFICATION = "unknown_mixed";
// Risk signal levels that the check names to the user; informational ones are common parts.
const NAMED_RISK_LEVELS = ["blocking", "warning"];
// The analysis' generic part names (game_analysis.rs warning_signal_name) in the UI language;
// product names such as anti-cheat systems are shown as they are.
const RISK_NAME_KEYS = {
  "Launcher/service component": "wizard.check.risk.launcher",
  "Online/server component": "wizard.check.risk.online",
};

const CHECK_VERDICTS = {
  supported: { canContinue: true, tone: "success", messageKey: "wizard.check.supported", pose: "idle", kotoneKey: "kotone.wizardCheckOk" },
  caution: { canContinue: true, tone: "warning", messageKey: "wizard.check.caution", pose: "idle", kotoneKey: "kotone.wizardCheckCaution" },
  unsafe: { canContinue: false, tone: "danger", messageKey: "wizard.check.unsafe", pose: "error", kotoneKey: "kotone.wizardCheckStop" },
  unknown_engine: { canContinue: false, tone: "danger", messageKey: "wizard.check.unknownEngine", pose: "error", kotoneKey: "kotone.wizardCheckStop" },
  unsupported: { canContinue: false, tone: "danger", messageKey: "wizard.check.unsupported", pose: "error", kotoneKey: "kotone.wizardCheckStop" },
  needs_font: { canContinue: false, tone: "danger", messageKey: "wizard.check.needsFont", pose: "error", kotoneKey: "kotone.wizardCheckStop" },
  unreadable: { canContinue: false, tone: "danger", messageKey: "wizard.check.unreadable", pose: "error", kotoneKey: "kotone.wizardCheckStop" },
};

/**
 * What the check of a game (an analyze_game_path report) means for the user. Online or
 * anti-cheat parts stop the wizard, because Kotone never changes such a game's files; so does a
 * game whose text Kotone cannot translate. A translatable game whose online parts are uncertain
 * continues with a warning that names them.
 *
 * Returns { verdict, canContinue, tone, messageKey, pose, kotoneKey, engine, risks } where `tone`
 * colours the explanation (success, warning or danger), `engine` is the detected engine id and
 * `risks` the online or anti-cheat parts found as { key, text }: the text key of a generic part
 * (or null) and the analysis' own name.
 */
export function gameCheckView(report) {
  const engine = optionalString(report?.engine?.detected_engine) || "unknown";
  const classification = optionalString(report?.safety?.classification);
  const signals = Array.isArray(report?.safety?.risk_signals) ? report.safety.risk_signals : [];
  const names = [...new Set(signals
    .filter((signal) => isRecord(signal) && NAMED_RISK_LEVELS.includes(signal.level))
    .map((signal) => optionalString(signal.name))
    .filter(Boolean))];
  const support = optionalString(report?.translation_support);
  let verdict = Object.hasOwn(SUPPORT_VERDICTS, support) ? SUPPORT_VERDICTS[support] : "unsupported";
  if (support === SUPPORT_READY) verdict = classification === UNCERTAIN_CLASSIFICATION ? "caution" : "supported";
  else if (engine === "unknown" && verdict !== "unsafe") verdict = "unknown_engine";
  const risks = verdict === "unsafe" || verdict === "caution"
    ? names.map((name) => ({ key: Object.hasOwn(RISK_NAME_KEYS, name) ? RISK_NAME_KEYS[name] : null, text: name }))
    : [];
  return { verdict, ...CHECK_VERDICTS[verdict], engine, risks };
}

/**
 * The AI step.
 *
 * - engine: the chosen AI (engine-view.js ENGINE); the rest but `ai` is about the local one.
 * - ai: AI_READY, AI_MISSING, AI_UNKNOWN or AI_FAILED for the chosen AI.
 * - running: whether the local AI runs now.
 * - checking: whether this step is reading the AI state right now.
 * - setupOpened: whether the Local AI Setup window was opened from this step.
 *
 * Returns { valueKey, pose, kotoneKey, canContinue, reasonKey, setupButton, checkButton }: the
 * plain state text (with {model}; null for another AI than the local one), Kotone's pose and line,
 * whether Next may be pressed and, when it may not, the text key of the reason, and whether to
 * offer Set up AI or Check again. While the setup window is open Check again stays offered, because
 * that window reports only when it is finished with its own button.
 */
export function wizardAiView({ engine = ENGINE.LOCAL, ai, running = false, checking = false, setupOpened = false }) {
  if (engine !== ENGINE.LOCAL) {
    const ready = ai === AI_READY;
    return {
      valueKey: null,
      pose: "idle",
      kotoneKey: engine === ENGINE.COLAB ? "kotone.wizardAiColab" : ready ? "kotone.wizardAiGemini" : "kotone.wizardAiGeminiKey",
      canContinue: ready,
      reasonKey: ready ? null : "wizard.ai.needsKey",
      setupButton: false,
      checkButton: false,
    };
  }
  if (ai === AI_READY) {
    return {
      valueKey: running ? "setup.ai.running" : "setup.ai.startsWhenNeeded",
      pose: "idle",
      kotoneKey: "kotone.wizardAiReady",
      canContinue: true,
      reasonKey: null,
      setupButton: false,
      checkButton: false,
    };
  }
  if (ai === AI_MISSING) {
    return setupOpened
      ? { valueKey: "wizard.ai.waiting", pose: "model-installing", kotoneKey: "kotone.wizardAiInstalling", canContinue: false, reasonKey: "wizard.ai.needsSetup", setupButton: true, checkButton: true }
      : { valueKey: "wizard.ai.missing", pose: "idle", kotoneKey: "kotone.wizardAiMissing", canContinue: false, reasonKey: "wizard.ai.needsSetup", setupButton: true, checkButton: false };
  }
  return checking
    ? { valueKey: "setup.checking", pose: "scanning", kotoneKey: "kotone.wizardAiChecking", canContinue: false, reasonKey: null, setupButton: false, checkButton: false }
    : { valueKey: "wizard.ai.unknown", pose: "error", kotoneKey: "kotone.wizardAiUnknown", canContinue: false, reasonKey: "wizard.ai.needsCheck", setupButton: false, checkButton: true };
}

/** match_game_profile's kind when no saved game holds the checked installation. */
export const NO_MATCH = "no_match";
/** match_game_profile's kind when the saved folder is gone and the same game is in the checked one. */
export const MOVED_MATCH = "relink_required";

/** Checks a match_game_profile result: { kind, profile_id } where profile_id names the saved game it matched. */
export function normalizeProfileMatch(value) {
  if (!isRecord(value) || typeof value.kind !== "string" || !value.kind) {
    throw new Error("Backend game match payload is invalid");
  }
  const profileId = optionalString(value.profile_id);
  if (value.kind !== NO_MATCH && !profileId) throw new Error("Backend game match payload names no game");
  return { kind: value.kind, profile_id: profileId };
}

// Game states in which the translation is finished, so the translate step moves on.
const TRANSLATION_DONE_STATES = ["translated", "update_available", "installing", "installed"];
// The game's main actions (dashboard.js k4PrimaryControl) that each step carries out. The install
// step also explains a problem ("fix"), so a failed install always shows its recovery there.
const STEP_ACTIONS = {
  [WIZARD_STEP.TRANSLATE]: ["start", "resume", "pause", "uninstall"],
  [WIZARD_STEP.INSTALL]: ["install", "update", "play", "fix"],
};
export const WIZARD_NEXT = "next";
// Install-step states whose install is still ahead or running; any other state offers Done.
const INSTALL_PENDING_STATES = ["translated", "update_available", "installing"];
// Translate-step states in which the translation is ahead or running, so closing the window matters.
const TRANSLATE_TRAY_NOTE_STATES = ["ready", "changed", "paused", "translating"];

/**
 * The main button of the translate (6) or install (7) step for the open game: WIZARD_NEXT once
 * the translation is finished on step 6, the game's main action (control.action) when the step
 * carries it out, or null when there is nothing to press; the progress view then says why.
 */
export function wizardRunPrimary(step, status, control) {
  if (!Object.hasOwn(STEP_ACTIONS, step)) throw new Error(`Step ${step} shows no translation`);
  if (step === WIZARD_STEP.TRANSLATE && TRANSLATION_DONE_STATES.includes(status.state)) return WIZARD_NEXT;
  return control && STEP_ACTIONS[step].includes(control.action) ? control.action : null;
}

/**
 * Kotone in the translate (6) or install (7) step: the pose and line of the progress view
 * (translation-view.js translationProgressView) while it has one, otherwise the step's own line
 * for the game's status and its main action `control` (dashboard.js k4PrimaryControl). A main
 * action that cannot be pressed yet has its reason beside the button, so Kotone does not ask
 * the user to press it.
 */
export function wizardRunCompanion(step, status, view, control = null) {
  if (view.pose) return { pose: view.pose, messageKey: view.kotoneKey };
  if (step === WIZARD_STEP.TRANSLATE && TRANSLATION_DONE_STATES.includes(status.state)) {
    return { pose: "success", messageKey: "kotone.wizardTranslated" };
  }
  if (control?.disabled && STEP_ACTIONS[step].includes(control.action)) return { pose: "idle", messageKey: "kotone.wizardWaiting" };
  if (step === WIZARD_STEP.TRANSLATE) {
    if (status.state === "paused") return { pose: "idle", messageKey: "kotone.wizardTranslatePaused" };
    return { pose: "idle", messageKey: "kotone.wizardTranslate" };
  }
  if (status.state === "update_available") return { pose: "success", messageKey: "kotone.wizardUpdate" };
  return { pose: "success", messageKey: "kotone.wizardInstall" };
}

/** Whether the install step (7) offers Done: once the game is installed, or a problem leaves nothing to install now. */
export function wizardFinishShown(step, status) {
  return step === WIZARD_STEP.INSTALL && !INSTALL_PENDING_STATES.includes(status.state);
}

/**
 * The note that the window may close in the translate (6) or install (7) step, or null. The
 * translate step says it before and during a translation; the install step shows the progress
 * view's note (`progressTrayNote`).
 */
export function wizardTrayNoteKey(step, status, { progressTrayNote }) {
  if (step === WIZARD_STEP.TRANSLATE) {
    return TRANSLATE_TRAY_NOTE_STATES.includes(status.state) ? "wizard.translate.trayOn" : null;
  }
  return progressTrayNote ? "run.trayNote" : null;
}
