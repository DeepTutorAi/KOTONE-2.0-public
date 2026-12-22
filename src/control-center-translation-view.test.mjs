// Checks what the Game page shows about a translation: the install payloads, the install steps,
// the plain explanation and recovery choices of every install result, the progress view (only
// backend numbers, never a made-up percent) and the setup checklist.
import assert from "node:assert/strict";
import { SUPPORTED_UI_LANGUAGES, translationKeys } from "./i18n.js";
import { AI_FAILED, AI_MISSING, AI_READY, AI_UNKNOWN, gameCardState, GENERATION_KNOWN } from "./control-center/game-card-state.js";
import {
  attachedInstallStatuses,
  INSTALL_RESULT_CODES,
  installResultView,
  installStepRows,
  normalizeGameSetupFacts,
  normalizeInstallProgressEvent,
  normalizeInstallResult,
  normalizeInstallStatus,
  relinkBlockedReasonKey,
  setupChecklistItems,
  SETUP_ITEM_STATE_KEYS,
  translationProgressView,
} from "./control-center/translation-view.js";

const PROFILE_ID = "gp_alpha";
const keysUsed = new Set();
const useKeys = (...keys) => keys.filter(Boolean).forEach((key) => keysUsed.add(key));

// Payloads.
assert.deepEqual(
  normalizeGameSetupFacts({ profile_id: PROFILE_ID, characters_analyzed_at: "2026-11-15 10:00:00", character_review: "skipped" }),
  { profile_id: PROFILE_ID, characters_analyzed_at: "2026-11-15 10:00:00", character_review: "skipped" },
);
assert.deepEqual(
  normalizeGameSetupFacts({ profile_id: PROFILE_ID, characters_analyzed_at: null, character_review: null }),
  { profile_id: PROFILE_ID, characters_analyzed_at: null, character_review: null },
);
assert.throws(() => normalizeGameSetupFacts({ profile_id: PROFILE_ID, character_review: "maybe" }), /character_review/);
assert.throws(() => normalizeGameSetupFacts(null), /not an object/);

const result = (overrides = {}) => ({
  profile_id: PROFILE_ID,
  mode: "install",
  code: "INSTALL_DONE",
  succeeded: true,
  game_folder: "translated",
  failed_step: null,
  job_id: "job_1",
  detail: null,
  ...overrides,
});
assert.deepEqual(normalizeInstallResult(result()), result());
assert.deepEqual(normalizeInstallResult(result({ detail: "dry_run: blocked", failed_step: "dry_run", succeeded: false, code: "CHECK_FAILED", game_folder: "unchanged" })).failed_step, "dry_run");
assert.throws(() => normalizeInstallResult(result({ code: "MAYBE_DONE" })), /install_result\.code/);
assert.throws(() => normalizeInstallResult(result({ mode: "reinstall" })), /install_result\.mode/);
assert.throws(() => normalizeInstallResult(result({ game_folder: "half" })), /install_result\.game_folder/);
assert.throws(() => normalizeInstallResult(result({ failed_step: "launch" })), /install_result\.failed_step/);
assert.throws(() => normalizeInstallResult(result({ succeeded: "yes" })), /install_result\.succeeded/);
// Exactly the codes of translation_install.rs InstallCode; APPLY_FAILED_NEEDS_REMOVE is no longer
// produced, because Apply records its marker before it changes the first game file.
assert.deepEqual(
  [...INSTALL_RESULT_CODES].sort(),
  [
    "ANOTHER_INSTALL_RUNNING", "APPLY_FAILED_INCOMPLETE", "APPLY_FAILED_RESTORED", "BUILD_FAILED", "CHECK_FAILED",
    "GAME_FILES_CHANGED", "GAME_FOLDER_MISSING", "GAME_MARKER_UNREADABLE", "INSTALL_DONE", "NOT_INSTALLED",
    "NOT_TRANSLATED_YET", "OLDER_TRANSLATION_INSTALLED", "ORIGINALS_LOST", "REMOVE_DONE", "REMOVE_FAILED", "TRANSLATION_RUNNING",
    "VERIFY_FAILED",
  ],
  "every backend result code is known, and no other",
);
assert.throws(() => normalizeInstallResult(result({ code: "APPLY_FAILED_NEEDS_REMOVE", succeeded: false })), /install_result\.code/);

assert.deepEqual(
  normalizeInstallProgressEvent({ profile_id: PROFILE_ID, mode: "update", step: "remove", status: "running", code: null }),
  { profile_id: PROFILE_ID, mode: "update", step: "remove", status: "running", code: null },
);
assert.equal(normalizeInstallProgressEvent({ profile_id: PROFILE_ID, mode: "install", step: "apply", status: "failed", code: "APPLY_FAILED_RESTORED" }).code, "APPLY_FAILED_RESTORED");
assert.throws(() => normalizeInstallProgressEvent({ profile_id: PROFILE_ID, mode: "install", step: "apply", status: "paused" }), /install_progress\.status/);

assert.deepEqual(normalizeInstallStatus({ active: null, last_result: null }), { active: null, last_result: null });
assert.deepEqual(
  normalizeInstallStatus({ active: { profile_id: PROFILE_ID, game_name: "Alpha", mode: "install", step: null }, last_result: result() }),
  { active: { profile_id: PROFILE_ID, game_name: "Alpha", mode: "install", step: null }, last_result: result() },
);
assert.throws(() => normalizeInstallStatus({ active: { profile_id: PROFILE_ID, mode: "install" } }), /game_name/);

// Steps: every step of the mode in order; a step not reported yet is pending.
assert.deepEqual(installStepRows("install").map((row) => [row.step, row.status]), [["build", "pending"], ["dry_run", "pending"], ["apply", "pending"], ["verify", "pending"]]);
assert.deepEqual(installStepRows("update", { remove: "skipped", build: "running" }).map((row) => row.status), ["skipped", "running", "pending", "pending", "pending"]);
assert.deepEqual(installStepRows("uninstall", { remove: "done" }).map((row) => [row.step, row.labelKey, row.statusKey]), [["remove", "install.step.removeTranslation", "install.stepStatus.done"]]);
assert.equal(installStepRows("update")[0].labelKey, "install.step.removeOld");
assert.deepEqual(attachedInstallStatuses("update", "dry_run"), { remove: "passed", build: "passed", dry_run: "running" }, "steps before the one running have finished");
assert.deepEqual(attachedInstallStatuses("install", "build"), { build: "running" });
assert.deepEqual(attachedInstallStatuses("uninstall", "verify"), {}, "a step the mode does not run is ignored");
for (const mode of ["install", "update", "uninstall"]) {
  for (const status of ["pending", "running", "done", "skipped", "failed", "passed"]) {
    const statuses = Object.fromEntries(installStepRows(mode).map((row) => [row.step, status]));
    for (const row of installStepRows(mode, statuses)) useKeys(row.labelKey, row.statusKey);
  }
}

// Results: a plain explanation and the recovery choices that apply. Details only in developer
// mode and only when the backend sent some.
const failure = (code, overrides = {}) => result({ code, succeeded: false, game_folder: "unchanged", failed_step: "build", ...overrides });
const refusal = (code, mode = "install") => result({ code, mode, succeeded: false, game_folder: "unchanged", failed_step: null, job_id: null, detail: "why" });
const choices = (value, options) => installResultView(value, options).choices;
assert.deepEqual(installResultView(result()), { succeeded: true, refused: false, messageKey: "install.result.installDone", kotoneKey: "kotone.installFailed", choices: ["close"], retryMode: "install" });
assert.equal(installResultView(result({ mode: "uninstall", code: "REMOVE_DONE", game_folder: "original" })).messageKey, "install.result.removeDone");
for (const code of ["NOT_TRANSLATED_YET", "TRANSLATION_RUNNING", "GAME_FOLDER_MISSING", "GAME_MARKER_UNREADABLE", "OLDER_TRANSLATION_INSTALLED", "GAME_FILES_CHANGED", "BUILD_FAILED"]) {
  const view = installResultView(refusal(code));
  assert.equal(view.refused, true, code);
  assert.equal(view.kotoneKey, "kotone.installRefused", code);
  assert.deepEqual(view.choices, ["close"], `${code} offers no retry before it is fixed`);
}
assert.deepEqual(choices(refusal("ANOTHER_INSTALL_RUNNING")), ["retry", "close"], "another install: try again later");
assert.deepEqual(choices(refusal("NOT_INSTALLED", "uninstall")), ["close"]);
assert.deepEqual(choices(failure("BUILD_FAILED")), ["retry", "close"], "a failed build step can be tried again");
assert.equal(installResultView(failure("BUILD_FAILED")).kotoneKey, "kotone.installFailed");
assert.deepEqual(choices(failure("CHECK_FAILED", { failed_step: "dry_run" })), ["retry", "close"]);
assert.deepEqual(choices(failure("APPLY_FAILED_RESTORED", { failed_step: "apply" })), ["retry", "close"]);
assert.deepEqual(choices(failure("APPLY_FAILED_INCOMPLETE", { failed_step: "apply", game_folder: "mixed" })), ["retry", "close"]);
// An Apply that wrote the files but could not record them now reports APPLY_FAILED_INCOMPLETE
// with the folder unknown; installing again finishes it.
assert.deepEqual(choices(failure("APPLY_FAILED_INCOMPLETE", { failed_step: "apply", game_folder: "unknown" })), ["retry", "close"]);
assert.equal(installResultView(failure("APPLY_FAILED_INCOMPLETE", { failed_step: "apply", game_folder: "unknown" })).messageKey, "install.result.applyFailedIncomplete");
assert.deepEqual(choices(failure("VERIFY_FAILED", { failed_step: "verify", game_folder: "translated" })), ["remove", "close"]);
assert.deepEqual(choices(failure("REMOVE_FAILED", { mode: "uninstall", failed_step: "remove", game_folder: "unknown" })), ["retry", "close"]);
const originalsLost = installResultView(failure("ORIGINALS_LOST", { mode: "uninstall", failed_step: "remove", game_folder: "mixed" }));
assert.deepEqual([originalsLost.messageKey, originalsLost.choices, originalsLost.retryMode], ["install.result.originalsLost", ["retry", "close"], "uninstall"], "lost originals say how to repair the game, then the removal runs again");
assert.deepEqual(choices(failure("VERIFY_FAILED", { failed_step: "verify", game_folder: "unknown", detail: "hash mismatch" }), { developerMode: true }), ["remove", "details", "close"]);
assert.deepEqual(choices(failure("VERIFY_FAILED", { failed_step: "verify", game_folder: "unknown", detail: "hash mismatch" })), ["remove", "close"], "no technical detail outside developer mode");
assert.deepEqual(choices(failure("VERIFY_FAILED", { failed_step: "verify", game_folder: "unknown" }), { developerMode: true }), ["remove", "close"], "no details to show");
// Try again runs the mode that can fix the result: an update that stopped partway is finished by
// an install, because its own translation is recorded in the game now.
const retryMode = (value) => installResultView(value).retryMode;
assert.equal(retryMode(failure("APPLY_FAILED_INCOMPLETE", { mode: "update", failed_step: "apply", game_folder: "mixed" })), "install", "an update that stopped partway is finished by an install");
assert.equal(retryMode(failure("APPLY_FAILED_INCOMPLETE", { mode: "install", failed_step: "apply", game_folder: "mixed" })), "install");
assert.equal(retryMode(failure("CHECK_FAILED", { mode: "update", failed_step: "dry_run", game_folder: "original" })), "update", "other results repeat their own mode");
assert.equal(retryMode(failure("REMOVE_FAILED", { mode: "uninstall", failed_step: "remove", game_folder: "unknown" })), "uninstall");
assert.equal(retryMode(refusal("ANOTHER_INSTALL_RUNNING", "update")), "update");

// A failed removal says what it left behind.
assert.equal(installResultView(failure("REMOVE_FAILED", { mode: "uninstall", failed_step: "remove", game_folder: "unchanged" })).messageKey, "install.result.removeFailedUnchanged");
assert.equal(installResultView(failure("REMOVE_FAILED", { mode: "uninstall", failed_step: "remove", game_folder: "original" })).messageKey, "install.result.removeFailedOriginal");
assert.equal(installResultView(failure("REMOVE_FAILED", { mode: "update", failed_step: "remove", game_folder: "unknown" })).messageKey, "install.result.removeFailed");
// An update that removed the old translation and then stopped says plainly that it is gone.
for (const [code, step, key, installKey] of [
  ["BUILD_FAILED", "build", "install.result.buildFailedAfterRemove", "install.result.buildFailed"],
  ["CHECK_FAILED", "dry_run", "install.result.checkFailedAfterRemove", "install.result.checkFailed"],
  ["APPLY_FAILED_RESTORED", "apply", "install.result.applyFailedAfterRemove", "install.result.applyFailedRestored"],
  ["GAME_FILES_CHANGED", "dry_run", "install.result.gameFilesChangedAfterRemove", "install.result.gameFilesChanged"],
]) {
  assert.equal(installResultView(failure(code, { mode: "update", failed_step: step, game_folder: "original" })).messageKey, key, code);
  assert.equal(installResultView(failure(code, { mode: "install", failed_step: step, game_folder: "unchanged" })).messageKey, installKey, `${code} in install mode`);
  assert.equal(installResultView(failure(code, { mode: "update", failed_step: step, game_folder: "unchanged" })).messageKey, installKey, `${code} in an update that removed nothing`);
  useKeys(key, installKey);
}
for (const code of INSTALL_RESULT_CODES) {
  for (const gameFolder of ["unchanged", "original", "translated", "mixed", "unknown"]) {
    for (const mode of ["install", "update", "uninstall"]) {
      const view = installResultView(failure(code, { mode, game_folder: gameFolder, succeeded: code.endsWith("_DONE") }));
      useKeys(view.messageKey, view.kotoneKey);
    }
  }
}

// Progress view.
const status = (overrides) => gameCardState({
  profileId: PROFILE_ID,
  installationStatus: "available",
  generation: { status: GENERATION_KNOWN, generation: null },
  facts: { status: "loaded", job: null, setup: { characters_analyzed_at: "x", character_review: "reviewed" }, characters: { total: 0, verified: 0 }, lastInstall: null },
  marker: undefined,
  targetLanguage: "th",
  ai: AI_READY,
  ...overrides,
});
const running = (completed, total, state = "running") => ({ status: GENERATION_KNOWN, generation: { profile_id: PROFILE_ID, job_id: total ? "job_1" : "", game_name: "Alpha", completed, total, status: state } });
const job = { job_id: "job_1", profile_id: PROFILE_ID, job_state: "ready_for_translation", patch_build_state: "not_started" };
const jobFacts = (completed, total, extra = {}) => ({
  status: "loaded",
  job,
  setup: { characters_analyzed_at: "x", character_review: null },
  lastInstall: null,
  progress: { job_id: "job_1", total, attempted: completed, completed, accepted: completed, failed: 0, review: 0 },
  artifact: { artifact_ready: false, blockers: [] },
  ...extra,
});
const markerMissing = { profile_id: PROFILE_ID, marker_path: "m", state: "missing", blockers: [], marker: null };
const markerAt = (jobId, operationStatus = "verified") => ({ profile_id: PROFILE_ID, marker_path: "m", state: "current", blockers: [], marker: { job_id: jobId, operation_status: operationStatus, target_language: "th" } });

const translatingView = translationProgressView({ status: status({ generation: running(18, 40) }), run: { phase: "", completed: 18, total: 40 } });
assert.deepEqual(translatingView.bar, { percent: 45 }, "the percent is the backend's lines");
assert.deepEqual([translatingView.phaseKey, translatingView.phaseParams], ["progress.phase.translating", { completed: 18, total: 40 }]);
assert.deepEqual([translatingView.headlineKey, translatingView.headlineParams], ["gameCard.state.translating", { percent: 45 }], "the headline is the card's label");
assert.deepEqual([translatingView.pose, translatingView.kotoneKey, translatingView.trayNote], ["translating", "kotone.progressTranslating", true]);
const startingView = translationProgressView({ status: status({ generation: running(0, 0, "starting") }), run: { phase: "" } });
assert.deepEqual([startingView.bar, startingView.phaseKey, startingView.kotoneKey], [{ percent: null }, "progress.phase.preparingAi", "kotone.progressStarting"], "no number while the AI starts: indeterminate");
for (const [phase, key] of [["characters", "progress.phase.characters"], ["preparing_ai", "progress.phase.preparingAi"], ["checking", "progress.phase.checking"], ["pausing", "progress.phase.pausing"], ["finishing", "progress.phase.finishing"]]) {
  assert.equal(translationProgressView({ status: status({ generation: running(18, 40) }), run: { phase, completed: 18, total: 40 } }).phaseKey, key, phase);
  useKeys(key);
}
const translatingFailed = translationProgressView({ status: status({ generation: running(18, 40) }), run: { phase: "", completed: 18, total: 40, failed: 3 } });
assert.deepEqual([translatingFailed.phaseKey, translatingFailed.phaseParams], ["progress.phase.translatingFailed", { completed: 18, total: 40, count: 3 }], "lines that did not pass are counted while the run goes on");
assert.equal(translatingFailed.bar.percent, 45);
const pausedView = translationProgressView({ status: status({ facts: jobFacts(18, 40), marker: markerMissing }), run: { completed: 18, total: 40, failed: 0 } });
assert.deepEqual([pausedView.headlineKey, pausedView.bar, pausedView.phaseKey, pausedView.pose], ["gameCard.state.paused", { percent: 45 }, "progress.phase.paused", null]);
const pausedFailed = translationProgressView({ status: status({ facts: jobFacts(38, 40), marker: markerMissing }), run: { completed: 38, total: 40, failed: 2 } });
assert.deepEqual([pausedFailed.phaseKey, pausedFailed.phaseParams], ["progress.phase.pausedFailed", { count: 2 }]);
const pausedEarly = translationProgressView({ status: status({ facts: jobFacts(18, 40), marker: markerMissing }), run: { completed: 18, total: 40, failed: 2 } });
assert.equal(pausedEarly.phaseKey, "progress.phase.paused", "lines not tried yet come before the ones that did not pass");
// A run that failed keeps its next step; only Kotone and the error beside the button say so.
const failedRun = translationProgressView({ status: status({ facts: jobFacts(18, 40), marker: markerMissing }), run: { completed: 18, total: 40 }, failed: true });
assert.deepEqual([failedRun.headlineKey, failedRun.pose, failedRun.kotoneKey], ["gameCard.state.paused", "error", "kotone.progressProblem"]);
assert.equal(translationProgressView({ status: status({ generation: running(18, 40) }), run: {}, failed: true }).pose, "translating", "a new run leaves the old failure behind");
// Lines that stay in the game's own language, and an updated game, are explained in the note.
const partlyFacts = (extra = {}) => ({ ...jobFacts(37, 40), progress: { job_id: "job_1", total: 40, attempted: 40, completed: 37, accepted: 37, failed: 3, review: 0 }, ...extra });
const partlyView = translationProgressView({ status: status({ facts: partlyFacts(), marker: markerMissing }) });
assert.deepEqual([partlyView.headlineKey, partlyView.noteKey, partlyView.noteParams], ["gameCard.state.translatedPartly", "progress.note.untranslated", { count: 3 }]);
const partlyInstalledView = translationProgressView({ status: status({ facts: partlyFacts(), marker: markerAt("job_1") }) });
assert.deepEqual([partlyInstalledView.headlineKey, partlyInstalledView.noteKey], ["gameCard.state.installed", "progress.note.untranslatedInstalled"]);
const staleJob = { ...job, job_state: "stale_source_changed" };
const changedView = translationProgressView({ status: status({ facts: jobFacts(40, 40, { job: staleJob }), marker: markerMissing }) });
assert.deepEqual([changedView.headlineKey, changedView.tone, changedView.noteKey], ["gameCard.state.changed", "warning", "progress.note.changed"]);
const removeFirstView = translationProgressView({ status: status({ facts: jobFacts(40, 40, { job: staleJob }), marker: markerAt("job_1") }) });
assert.deepEqual([removeFirstView.headlineKey, removeFirstView.noteKey], ["gameCard.state.changed", "progress.note.removeFirst"]);
useKeys(partlyView.headlineKey, partlyView.noteKey, partlyInstalledView.noteKey, changedView.headlineKey, changedView.noteKey, removeFirstView.noteKey, "gameCard.state.removeFirst");
const installedView = translationProgressView({ status: status({ facts: jobFacts(40, 40), marker: markerAt("job_1") }) });
assert.deepEqual([installedView.headlineKey, installedView.pose, installedView.kotoneKey, installedView.bar], ["gameCard.state.installed", "success", "kotone.progressInstalled", null]);
assert.equal(translationProgressView({ status: status({ facts: jobFacts(40, 40), marker: markerMissing }) }).bar, null, "nothing in progress, no bar");
const installingStatus = status({ facts: jobFacts(40, 40), marker: markerMissing, activeInstall: { profile_id: PROFILE_ID, game_name: "Alpha", mode: "update", step: "build" } });
const installingView = translationProgressView({ status: installingStatus, install: { mode: "update", statuses: { remove: "done", build: "running" } } });
assert.deepEqual(installingView.bar, { percent: null }, "steps have no percent");
assert.deepEqual(installingView.steps.map((row) => row.status), ["done", "running", "pending", "pending", "pending"]);
assert.deepEqual([installingView.headlineKey, installingView.phaseKey, installingView.kotoneKey, installingView.trayNote], ["gameCard.state.updating", "install.step.build", "kotone.progressUpdating", true]);
const removalStatus = status({ facts: jobFacts(40, 40), marker: markerAt("job_1"), activeInstall: { profile_id: PROFILE_ID, game_name: "Alpha", mode: "uninstall", step: "remove" } });
assert.equal(translationProgressView({ status: removalStatus, install: { mode: "uninstall", statuses: { remove: "running" } } }).kotoneKey, "kotone.progressRemoving");
const needsRemoval = result({ code: "VERIFY_FAILED", succeeded: false, game_folder: "translated", failed_step: "verify" });
const problemView = translationProgressView({ status: status({ facts: jobFacts(40, 40, { lastInstall: needsRemoval }), marker: markerAt("job_1", "applied") }), lastInstall: needsRemoval });
assert.deepEqual([problemView.headlineKey, problemView.pose, problemView.kotoneKey, problemView.noteKey], ["gameCard.state.installProblem", "error", "kotone.progressProblem", "install.result.verifyFailed"]);
const restored = result({ code: "APPLY_FAILED_RESTORED", succeeded: false, game_folder: "unchanged", failed_step: "apply" });
assert.equal(translationProgressView({ status: status({ facts: jobFacts(40, 40, { lastInstall: restored }), marker: markerMissing }), lastInstall: restored }).noteKey, "install.result.applyFailedRestored", "a failed install that changed nothing is explained under the headline");
assert.equal(translationProgressView({ status: status({ facts: jobFacts(10, 40, { lastInstall: restored }), marker: markerMissing }), lastInstall: restored }).noteKey, null, "an old install result is not shown while translating continues");
// Files of this job that no longer match their record, with no stored result (after a restart).
const incompleteMarker = { ...markerAt("job_1", "applied"), state: "stale" };
const incompleteView = translationProgressView({ status: status({ facts: jobFacts(40, 40), marker: incompleteMarker }) });
assert.deepEqual([incompleteView.headlineKey, incompleteView.tone, incompleteView.noteKey], ["gameCard.state.installProblem", "warning", "setup.install.partial"], "a half-changed folder is said plainly on the headline and the note");
assert.equal(translationProgressView({ status: status({ facts: jobFacts(40, 40), marker: markerMissing }) }).tone, "success", "a finished translation keeps its tone");
// After a restart, a final check that failed is known only from the marker: its operation status
// is "blocked", and its files match their record or not. Both are Kotone's files with a problem.
const blockedMarker = markerAt("job_1", "blocked");
for (const marker of [blockedMarker, { ...blockedMarker, state: "stale" }]) {
  const blockedView = translationProgressView({ status: status({ facts: jobFacts(40, 40), marker }) });
  assert.deepEqual([blockedView.headlineKey, blockedView.tone, blockedView.noteKey], ["gameCard.state.installProblem", "warning", "setup.install.partial"], `a failed check (${marker.state}) is a problem in the folder`);
}
useKeys(translatingView.headlineKey, startingView.headlineKey, pausedView.headlineKey, installingView.headlineKey, problemView.headlineKey, incompleteView.noteKey, "progress.phase.translating", "progress.phase.translatingFailed", "progress.phase.paused", "progress.phase.pausedFailed", "kotone.progressInstalling", "kotone.progressRemoving");

// Setup checklist.
const profile = { profile_id: PROFILE_ID, installation_status: "available" };
const aiModel = { name: "Gemma 4 E4B", running: false };
const checklist = (facts, overrides = {}) => {
  const input = { profile, facts, marker: markerMissing, ai: AI_READY, aiModel, ...overrides };
  input.status = overrides.status || status({ facts, marker: input.marker, ai: input.ai, installationStatus: input.profile.installation_status, generation: overrides.generation || { status: GENERATION_KNOWN, generation: null } });
  return Object.fromEntries(setupChecklistItems(input).map((entry) => [entry.id, entry]));
};
const summary = (entry) => [entry.state, entry.valueKey, entry.action];
const noJob = (review, analyzedAt, total, verified) => ({ status: "loaded", job: null, setup: { characters_analyzed_at: analyzedAt, character_review: review }, characters: { total, verified }, lastInstall: null });
const fresh = checklist(noJob(null, "x", 3, 0));
assert.deepEqual(Object.keys(fresh), ["files", "characters", "ai", "translation", "install"], "one item per setup step, in order");
assert.deepEqual(summary(fresh.files), ["done", "setup.files.found", null]);
assert.deepEqual(summary(fresh.characters), ["action", "setup.characters.toReview", "review_characters"]);
assert.deepEqual(fresh.characters.valueParams, { count: 3 });
assert.deepEqual(summary(fresh.ai), ["done", "setup.ai.startsWhenNeeded", null]);
assert.deepEqual(fresh.ai.valueParams, { model: "Gemma 4 E4B" });
assert.deepEqual(summary(fresh.translation), ["action", "setup.translation.notStarted", null]);
assert.deepEqual(summary(fresh.install), ["waiting", "setup.install.afterTranslation", null]);
assert.deepEqual(summary(checklist(noJob(null, null, 0, 0)).characters), ["action", "setup.characters.notAnalyzed", "review_characters"], "an analysis that never ran");
assert.deepEqual(summary(checklist(noJob("reviewed", "x", 3, 0)).characters), ["done", "setup.characters.reviewed", null]);
assert.deepEqual(summary(checklist(noJob("skipped", "x", 3, 0)).characters), ["done", "setup.characters.skipped", null]);
assert.deepEqual(summary(checklist(noJob(null, "x", 0, 0)).characters), ["done", "setup.characters.noSpeakers", null]);
assert.deepEqual(summary(checklist(noJob(null, "x", 3, 1)).characters), ["done", "setup.characters.confirmed", null]);
assert.deepEqual(summary(checklist(jobFacts(10, 40)).characters), ["done", "setup.characters.inUse", null]);
assert.deepEqual(summary(checklist(noJob(null, "x", 0, 0), { ai: AI_MISSING }).ai), ["action", "setup.ai.missing", "setup_ai"]);
assert.deepEqual(summary(checklist(noJob(null, "x", 0, 0), { ai: AI_UNKNOWN }).ai), ["checking", "setup.checking", null]);
assert.deepEqual(summary(checklist(noJob(null, "x", 0, 0), { ai: AI_FAILED }).ai), ["problem", "wizard.ai.unknown", null], "a failed AI check is a problem, not a check that never ends");
assert.deepEqual(summary(checklist(noJob(null, "x", 0, 0), { aiModel: { name: "Gemma", running: true } }).ai), ["done", "setup.ai.running", null]);
assert.deepEqual(summary(checklist(noJob(null, "x", 0, 0), { profile: { ...profile, installation_status: "missing" } }).files), ["problem", "setup.files.missing", "locate"]);
assert.deepEqual(summary(checklist(jobFacts(10, 40, { job: staleJob })).files), ["done", "setup.files.found", null], "an updated game is where it was");
assert.deepEqual(summary(checklist(jobFacts(10, 40, { job: staleJob })).translation), ["action", "setup.files.changed", null]);
assert.deepEqual(summary(checklist(partlyFacts()).translation), ["done", "setup.translation.completePartly", null]);
assert.deepEqual(summary(checklist(partlyFacts()).install), ["action", "setup.install.notInstalled", null], "lines that did not pass do not hold the install back");
useKeys("setup.translation.completePartly");
assert.deepEqual(summary(checklist({ ...jobFacts(0, 40), job: { ...job, job_state: "blocked_needs_font_plan" } }).translation), ["problem", "jobs.state.needsFont", null]);
assert.deepEqual(summary(checklist(jobFacts(10, 40)).translation), ["action", "setup.translation.partial", null]);
assert.deepEqual(checklist(jobFacts(10, 40)).translation.valueParams, { completed: 10, total: 40 });
assert.deepEqual(summary(checklist(jobFacts(10, 40), { generation: running(12, 40) }).translation), ["working", "setup.translation.running", null]);
assert.deepEqual(summary(checklist(jobFacts(40, 40)).translation), ["done", "setup.translation.complete", null]);
assert.deepEqual(summary(checklist(jobFacts(40, 40)).install), ["action", "setup.install.notInstalled", null]);
assert.deepEqual(summary(checklist(jobFacts(40, 40), { marker: markerAt("job_1") }).install), ["done", "setup.install.installed", null]);
assert.deepEqual(summary(checklist(jobFacts(40, 40, { artifact: { artifact_ready: false, blockers: [{ code: "artifact_outdated", reason: "x" }] } }), { marker: markerAt("job_1") }).install), ["action", "setup.install.updateAvailable", null]);
assert.deepEqual(summary(checklist(jobFacts(40, 40), { marker: markerAt("job_old") }).install), ["action", "setup.install.updateAvailable", null], "an earlier translation is updated");
assert.deepEqual(summary(checklist(jobFacts(10, 40), { marker: markerAt("job_old") }).install), ["done", "setup.install.earlier", null], "an earlier translation stays playable while the new one is translated");
assert.deepEqual(summary(checklist(jobFacts(40, 40), { marker: undefined }).install), ["checking", "setup.checking", null]);
assert.deepEqual(summary(checklist(jobFacts(40, 40), { marker: incompleteMarker }).install), ["problem", "setup.install.partial", null], "a half-changed folder of this job is never done");
assert.deepEqual(summary(checklist(jobFacts(10, 40), { marker: { ...markerAt("job_old", "applied"), state: "stale" } }).install), ["problem", "setup.install.partial", null], "a half-changed earlier translation is not an earlier install");
assert.deepEqual(summary(checklist(jobFacts(40, 40), { marker: { ...markerAt("job_1"), state: "error", marker: null } }).install), ["problem", "setup.install.unreadable", null]);
assert.deepEqual(summary(checklist(jobFacts(40, 40), { marker: { ...markerAt("job_1"), state: "invalid", marker: null } }).install), ["problem", "install.result.markerUnreadable", null]);
assert.deepEqual(summary(checklist(jobFacts(40, 40, { lastInstall: needsRemoval }), { marker: markerAt("job_1", "applied") }).install), ["problem", "install.result.verifyFailed", null], "files to fix are a problem, not installed");
assert.deepEqual(summary(checklist(jobFacts(40, 40), { marker: blockedMarker }).install), ["problem", "setup.install.partial", null], "a final check that failed is a problem, not installed or not installed");
assert.deepEqual(summary(checklist(jobFacts(10, 40), { marker: markerAt("job_old", "blocked") }).install), ["problem", "setup.install.partial", null], "an earlier translation whose check failed is not an earlier install");
const installingChecklist = checklist(jobFacts(40, 40), { status: installingStatus });
assert.deepEqual(summary(installingChecklist.install), ["working", "setup.install.running", null]);

// Analyze again and Locate game wait while the game translates or Kotone changes its files.
assert.equal(relinkBlockedReasonKey(status({ generation: running(18, 40) })), "game.relinkBlocked.translating");
assert.equal(relinkBlockedReasonKey(status({ generation: running(0, 0, "starting") })), "game.relinkBlocked.translating", "the local AI start counts as translating");
assert.equal(relinkBlockedReasonKey(installingStatus), "game.relinkBlocked.installing");
assert.equal(relinkBlockedReasonKey(removalStatus), "game.relinkBlocked.installing", "a removal changes the files too");
assert.equal(relinkBlockedReasonKey(status({ facts: jobFacts(40, 40), marker: markerMissing }), { filesChanging: true }), "game.relinkBlocked.installing", "this window's own patch step");
for (const idle of [status({ facts: jobFacts(18, 40), marker: markerMissing }), status({ facts: jobFacts(40, 40), marker: markerAt("job_1") }), status({ installationStatus: "missing" })]) {
  assert.equal(relinkBlockedReasonKey(idle), null, `${idle.state} can be analyzed again or located`);
}
useKeys("game.relinkBlocked.translating", "game.relinkBlocked.installing");
const loading = Object.fromEntries(setupChecklistItems({ profile, status: status({ facts: { status: "loading" } }), facts: { status: "loading" }, marker: undefined, ai: AI_READY, aiModel }).map((entry) => [entry.id, entry.state]));
assert.deepEqual(loading, { files: "done", characters: "checking", ai: "done", translation: "checking", install: "checking" }, "facts not read yet are never a guess");
for (const facts of [noJob(null, "x", 3, 0), noJob(null, null, 0, 0), noJob("reviewed", "x", 0, 0), noJob("skipped", "x", 0, 0), noJob(null, "x", 0, 0), noJob(null, "x", 3, 1), jobFacts(10, 40), jobFacts(40, 40)]) {
  for (const ai of [AI_READY, AI_MISSING, AI_UNKNOWN, AI_FAILED]) {
    for (const marker of [markerMissing, undefined, markerAt("job_1"), markerAt("job_old")]) {
      for (const entry of Object.values(checklist(facts, { ai, marker }))) useKeys(entry.labelKey, entry.stateKey, entry.valueKey);
    }
  }
}
useKeys(...Object.values(SETUP_ITEM_STATE_KEYS), "setup.ai.running", "setup.translation.running", "setup.install.running");

for (const language of SUPPORTED_UI_LANGUAGES) {
  const known = new Set(translationKeys(language));
  for (const key of keysUsed) assert.ok(known.has(key), `${key} exists in ${language}`);
}

console.log("translation view tests passed");
