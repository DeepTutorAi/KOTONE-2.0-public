// Checks the game status (Library card and Game page) against every row of the plan's card table
// (section 6), the neutral states for missing or failed facts, the AI, character and install
// facts, and the cover rules.
import assert from "node:assert/strict";
import { SUPPORTED_UI_LANGUAGES, setUiLanguage, t, translationKeys } from "./i18n.js";
import {
  AI_FAILED,
  AI_MISSING,
  AI_READY,
  AI_UNKNOWN,
  aiReadinessFromGate,
  CHARACTERS_DONE,
  CHARACTERS_NEEDED,
  CHARACTERS_UNKNOWN,
  characterReviewState,
  coverNeedsEnsure,
  GAME_CARD_ACTION_LABEL_KEYS,
  GAME_CARD_STATES,
  gameCardState,
  gameInitial,
  gameProgressPercent,
  GENERATION_FAILED,
  GENERATION_KNOWN,
  GENERATION_UNCHECKED,
  installedPatchIncomplete,
  installedPatchJobId,
  installResultNeedsAttention,
  normalizeGameCover,
} from "./control-center/game-card-state.js";

const PROFILE_ID = "gp_alpha";
const job = (jobState = "ready_for_translation") => ({
  job_id: "job_1",
  profile_id: PROFILE_ID,
  job_state: jobState,
  patch_build_state: "not_started",
});
const noRun = { status: GENERATION_KNOWN, generation: null };
const otherRun = {
  status: GENERATION_KNOWN,
  generation: { profile_id: "gp_other", job_id: "job_9", game_name: "Other Game", completed: 5, total: 40, status: "running" },
};
const artifact = (artifactReady = false, blockers = []) => ({ artifact_ready: artifactReady, blockers });
const progress = (completed, total, attempted = completed) => ({ job_id: "job_1", total, attempted, completed, accepted: completed, failed: attempted - completed, review: 0 });
const markerMissing = { profile_id: PROFILE_ID, marker_path: "m.json", state: "missing", blockers: [], marker: null };
const markerInstalled = (overrides = {}) => ({
  profile_id: PROFILE_ID,
  marker_path: "m.json",
  state: "current",
  blockers: [],
  marker: { operation_status: "verified", target_language: "th", job_id: "job_1", ...overrides },
});
const setupFacts = (review = null, analyzedAt = "2026-11-15 10:00:00") => ({ profile_id: PROFILE_ID, characters_analyzed_at: analyzedAt, character_review: review });
const noJobFacts = (total, verified, setup = setupFacts()) => ({ status: "loaded", job: null, setup, lastInstall: null, characters: { total, verified } });
const jobFacts = (done, total, staged = artifact()) => ({ status: "loaded", job: job(), setup: setupFacts(), lastInstall: null, progress: progress(done, total), artifact: staged });
const installResult = (overrides = {}) => ({ profile_id: PROFILE_ID, mode: "install", code: "INSTALL_DONE", succeeded: true, game_folder: "translated", failed_step: null, job_id: "job_1", detail: null, ...overrides });

function cardFor(overrides = {}) {
  return gameCardState({
    profileId: PROFILE_ID,
    installationStatus: "available",
    generation: noRun,
    facts: noJobFacts(0, 0),
    marker: markerMissing,
    targetLanguage: "th",
    ai: AI_READY,
    activeInstall: null,
    ...overrides,
  });
}
const summary = (view) => [view.state, view.action, view.labelKey, view.disabledReasonKey];

// Plan section 6, row by row.
assert.deepEqual(summary(cardFor({ facts: noJobFacts(4, 0) })), ["needs_characters", "continue_setup", "gameCard.state.needsCharacters", null], "added, characters not checked");
assert.deepEqual(summary(cardFor({ facts: noJobFacts(4, 1) })), ["ready", "start", "gameCard.state.ready", null], "ready to translate");
assert.deepEqual(summary(cardFor({ facts: noJobFacts(0, 0) })), ["ready", "start", "gameCard.state.ready", null], "no named speakers counts as checked");
const translating = cardFor({
  generation: { status: GENERATION_KNOWN, generation: { profile_id: PROFILE_ID, job_id: "job_1", game_name: "Alpha", completed: 18, total: 40, status: "running" } },
  facts: undefined,
});
assert.deepEqual(summary(translating), ["translating", "pause", "gameCard.state.translating", null], "translating");
assert.deepEqual(translating.labelParams, { percent: 45 });
const paused = cardFor({ facts: jobFacts(18, 40) });
assert.deepEqual(summary(paused), ["paused", "resume", "gameCard.state.paused", null], "paused");
assert.deepEqual(paused.labelParams, { percent: 45 });
assert.equal(paused.percent, 45);
assert.deepEqual(summary(cardFor({ facts: jobFacts(40, 40) })), ["translated", "install", "gameCard.state.translated", null], "translated, no patch");
assert.deepEqual(summary(cardFor({ facts: jobFacts(40, 40, artifact(true)) })), ["translated", "install", "gameCard.state.translated", null], "translated and staged");
assert.deepEqual(summary(cardFor({ facts: jobFacts(40, 40, artifact(true)), marker: markerInstalled() })), ["installed", "play", "gameCard.state.installed", null], "patch installed");
assert.deepEqual(summary(cardFor({ facts: jobFacts(40, 40, artifact(true)), marker: markerInstalled({ operation_status: "applied" }) })), ["installed", "play", "gameCard.state.installed", null], "applied counts as installed");
assert.deepEqual(
  summary(cardFor({ facts: jobFacts(40, 40, artifact(false, [{ code: "artifact_outdated", reason: "x" }])), marker: markerInstalled() })),
  ["update_available", "update", "gameCard.state.updateAvailable", null],
  "installed, newer corrections",
);
assert.deepEqual(summary(cardFor({ installationStatus: "missing" })), ["missing", "locate", "gameCard.state.missing", null], "folder missing");
assert.deepEqual(summary(cardFor({ installationStatus: "relink_required" })), ["missing", "locate", "gameCard.state.missing", null], "executable missing");
assert.deepEqual(
  summary(cardFor({ facts: { status: "loaded", job: job("stale_source_changed"), progress: progress(10, 40), artifact: artifact() } })),
  ["changed", "resume", "gameCard.state.changed", null],
  "an updated game goes on with its new lines",
);
// A game whose translated files are still in the folder has to give them back before it is read.
assert.deepEqual(
  summary(cardFor({ facts: { status: "loaded", job: job("stale_source_changed"), progress: progress(40, 40), artifact: artifact(true) }, marker: markerInstalled() })),
  ["remove_first", "uninstall", "gameCard.state.changed", null],
  "an updated game that is still partly translated",
);
assert.deepEqual(summary(cardFor({ marker: markerInstalled() })), ["remove_first", "uninstall", "gameCard.state.removeFirst", null], "a translated folder of a game added again");
assert.deepEqual(summary(cardFor({ facts: jobFacts(10, 40), marker: markerInstalled({ job_id: "job_old" }) })), ["remove_first", "uninstall", "gameCard.state.removeFirst", null]);
assert.deepEqual(
  summary(cardFor({ facts: jobFacts(40, 40), marker: { ...markerInstalled({ operation_status: "applied" }), state: "removed" } })),
  ["translated", "install", "gameCard.state.translated", null],
  "a game reinstalled over its translation is installed again, not removed",
);
assert.deepEqual(summary(cardFor({ ai: AI_MISSING, facts: { status: "loaded", job: job("stale_source_changed"), progress: progress(10, 40), artifact: artifact() } })), ["setup_ai", "continue_setup", "gameCard.state.setupAi", null], "translating what changed needs the AI");

// Every line was tried: the ones that did not pass stay in the game's own language and hold
// nothing back.
const partly = cardFor({ facts: { ...jobFacts(37, 40), progress: progress(37, 40, 40) } });
assert.deepEqual([...summary(partly), partly.untranslated], ["translated", "install", "gameCard.state.translatedPartly", null, 3], "a few lines did not pass");
assert.deepEqual(partly.labelParams, { count: 3 });
assert.equal(cardFor({ facts: { ...jobFacts(37, 40), progress: progress(37, 40, 39) } }).state, "paused", "a line not tried yet is still to translate");
assert.equal(cardFor({ facts: { ...jobFacts(0, 40), progress: progress(0, 40, 40) } }).state, "paused", "nothing passed, so there is nothing to install");
const partlyInstalled = cardFor({ facts: { ...jobFacts(37, 40), progress: progress(37, 40, 40) }, marker: markerInstalled() });
assert.deepEqual([partlyInstalled.state, partlyInstalled.untranslated], ["installed", 3]);
for (const blockedState of ["blocked_needs_font_plan", "blocked_manual_review"]) {
  assert.deepEqual(
    summary(cardFor({ facts: { status: "loaded", job: job(blockedState), progress: progress(0, 40), artifact: artifact() } })),
    ["error", "fix", "gameCard.state.error", null],
    blockedState,
  );
}

// Missing or failed facts never read as ready.
assert.deepEqual(summary(cardFor({ facts: undefined })), ["checking", "open", "gameCard.state.checking", null]);
assert.deepEqual(summary(cardFor({ facts: { status: "loading" } })), ["checking", "open", "gameCard.state.checking", null]);
assert.deepEqual(summary(cardFor({ generation: { status: GENERATION_UNCHECKED, generation: null } })), ["checking", "open", "gameCard.state.checking", null]);
assert.deepEqual(summary(cardFor({ facts: jobFacts(40, 40), marker: undefined })), ["checking", "open", "gameCard.state.checking", null], "marker not checked yet");
assert.deepEqual(summary(cardFor({ facts: { status: "failed" } })), ["unknown", "refresh", "gameCard.state.unknown", null]);
assert.deepEqual(summary(cardFor({ generation: { status: GENERATION_FAILED, generation: null } })), ["unknown", "refresh", "gameCard.state.unknown", null]);
assert.deepEqual(summary(cardFor({ generation: undefined })), ["checking", "open", "gameCard.state.checking", null]);
assert.deepEqual(summary(cardFor({ facts: { status: "loaded", job: null } })), ["unknown", "refresh", "gameCard.state.unknown", null], "characters unread");
assert.deepEqual(summary(cardFor({ facts: { status: "loaded", job: job(), artifact: artifact() } })), ["unknown", "refresh", "gameCard.state.unknown", null], "progress unread");
assert.deepEqual(summary(cardFor({ facts: { status: "loaded", job: job(), progress: progress(1, 2) } })), ["unknown", "refresh", "gameCard.state.unknown", null], "artifact unread");
assert.deepEqual(summary(cardFor({ facts: jobFacts(40, 40), marker: { ...markerMissing, state: "error" } })), ["unknown", "refresh", "gameCard.state.unknown", null], "marker check failed");
assert.deepEqual(summary(cardFor({ facts: { status: "something-else" } })), ["unknown", "refresh", "gameCard.state.unknown", null]);

// A patch marker for another job or language is not this translation installed; another job's
// patch is replaced through an update.
assert.equal(cardFor({ facts: jobFacts(40, 40, artifact(true)), marker: markerInstalled({ job_id: "job_old" }) }).state, "update_available");
assert.equal(cardFor({ facts: jobFacts(40, 40, artifact(true)), marker: markerInstalled({ target_language: "ja" }) }).state, "translated");
assert.equal(cardFor({ facts: jobFacts(40, 40, artifact(true)), marker: { ...markerInstalled(), state: "stale" } }).state, "translated");
// Kotone's files that no longer match their record (an install that stopped partway, after a
// restart forgot its result) are named a problem; installing again completes them.
const incompleteSameJob = cardFor({ facts: jobFacts(40, 40), marker: { ...markerInstalled({ operation_status: "applied" }), state: "stale" } });
assert.deepEqual([...summary(incompleteSameJob), incompleteSameJob.attention], ["translated", "install", "gameCard.state.installProblem", null, true], "a half-changed folder of this job installs again");
const incompleteOlderJob = cardFor({ facts: jobFacts(40, 40), marker: { ...markerInstalled({ job_id: "job_old" }), state: "stale" } });
assert.deepEqual([...summary(incompleteOlderJob), incompleteOlderJob.attention], ["update_available", "update", "gameCard.state.installProblem", null, true], "a half-changed earlier translation is updated");
assert.equal(cardFor({ facts: jobFacts(40, 40), marker: markerInstalled({ job_id: "job_old" }) }).attention, false, "a current earlier translation is no problem");
assert.equal(cardFor({ facts: jobFacts(40, 40) }).attention, false);
assert.equal(installedPatchIncomplete({ ...markerInstalled(), state: "stale" }), true);
assert.equal(installedPatchIncomplete(markerInstalled()), false);
assert.equal(installedPatchIncomplete({ ...markerInstalled({ operation_status: "removed" }), state: "removed" }), false, "a removed patch is not in the game");
assert.equal(installedPatchIncomplete(markerMissing), false);
assert.equal(installedPatchIncomplete(undefined), false);
// A final check that failed leaves the marker "blocked": the files may be in the folder but are
// not known to be whole, even when they still match their record. After a restart the card
// names the problem and installs again, as for a folder that stopped partway.
const checkFailedMarker = markerInstalled({ operation_status: "blocked" });
assert.equal(installedPatchJobId(checkFailedMarker), "job_1", "a blocked marker records Kotone's files in the folder");
assert.equal(installedPatchIncomplete(checkFailedMarker), true);
assert.equal(installedPatchIncomplete({ ...checkFailedMarker, state: "stale" }), true);
const checkFailedCard = cardFor({ facts: jobFacts(40, 40, artifact(true)), marker: checkFailedMarker });
assert.deepEqual([...summary(checkFailedCard), checkFailedCard.attention], ["translated", "install", "gameCard.state.installProblem", null, true], "a failed check is never Ready to play");
const checkFailedOlder = cardFor({ facts: jobFacts(40, 40), marker: markerInstalled({ job_id: "job_old", operation_status: "blocked" }) });
assert.deepEqual([...summary(checkFailedOlder), checkFailedOlder.attention], ["update_available", "update", "gameCard.state.installProblem", null, true]);
// A partial translation whose patch is installed can be played.
assert.equal(cardFor({ facts: jobFacts(30, 40, artifact(true)), marker: markerInstalled() }).state, "installed");

// One translation at a time: another game's run disables Start, Resume and an Install that
// still needs the AI, with a plain reason naming that game.
const blockedReason = ["gameCard.reason.oneAtATime", { name: "Other Game" }];
const readyWhileOtherRuns = cardFor({ generation: otherRun, facts: noJobFacts(0, 0) });
assert.deepEqual([readyWhileOtherRuns.state, readyWhileOtherRuns.action, readyWhileOtherRuns.disabledReasonKey, readyWhileOtherRuns.disabledReasonParams], ["ready", "start", ...blockedReason]);
const pausedWhileOtherRuns = cardFor({ generation: otherRun, facts: jobFacts(10, 40) });
assert.deepEqual([pausedWhileOtherRuns.state, pausedWhileOtherRuns.disabledReasonKey, pausedWhileOtherRuns.disabledReasonParams], ["paused", ...blockedReason]);
assert.equal(cardFor({ generation: otherRun, facts: jobFacts(40, 40) }).disabledReasonKey, null, "installing builds from saved lines without the AI");
assert.equal(cardFor({ generation: otherRun, facts: jobFacts(40, 40, artifact(true)) }).disabledReasonKey, null, "a staged translation installs without the AI");
assert.equal(cardFor({ generation: otherRun, facts: jobFacts(40, 40, artifact(true)), marker: markerInstalled() }).disabledReasonKey, null, "play is never blocked");
assert.equal(cardFor({ generation: otherRun, facts: noJobFacts(3, 0) }).disabledReasonKey, null, "checking characters is never blocked");
assert.deepEqual(cardFor({ facts: noJobFacts(0, 0) }).disabledReasonParams, {});

// The local AI: a game whose next step needs it says Set up AI while the model is missing, is
// still being checked while its state is not known yet, and is unknown with Check again when the
// read failed; it is never ready on a guess. Installing and playing never need it.
assert.deepEqual(summary(cardFor({ ai: AI_MISSING })), ["setup_ai", "continue_setup", "gameCard.state.setupAi", null], "ready but no AI");
assert.deepEqual(summary(cardFor({ ai: AI_MISSING, facts: jobFacts(10, 40) })), ["setup_ai", "continue_setup", "gameCard.state.setupAi", null], "paused but no AI");
assert.deepEqual(summary(cardFor({ ai: AI_UNKNOWN })), ["checking", "open", "gameCard.state.checking", null], "AI not checked yet");
assert.deepEqual(summary(cardFor({ ai: AI_UNKNOWN, facts: jobFacts(10, 40) })), ["checking", "open", "gameCard.state.checking", null], "paused, AI not checked yet");
assert.deepEqual(summary(cardFor({ ai: AI_UNKNOWN, generation: otherRun })), ["checking", "open", "gameCard.state.checking", null]);
assert.deepEqual(summary(cardFor({ ai: AI_FAILED })), ["unknown", "refresh", "gameCard.state.unknown", null], "the AI check failed");
assert.deepEqual(summary(cardFor({ ai: AI_FAILED, facts: jobFacts(10, 40) })), ["unknown", "refresh", "gameCard.state.unknown", null]);
assert.equal(cardFor({ ai: AI_UNKNOWN, facts: noJobFacts(4, 0) }).state, "needs_characters", "characters do not wait for the AI check");
assert.equal(cardFor({ ai: AI_FAILED, facts: jobFacts(40, 40) }).state, "translated", "installing does not need the AI check");
assert.equal(cardFor({ ai: AI_UNKNOWN, facts: jobFacts(40, 40), marker: markerInstalled() }).state, "installed", "playing does not need the AI check");
assert.deepEqual(summary(cardFor({ ai: AI_MISSING, facts: jobFacts(40, 40) })), ["translated", "install", "gameCard.state.translated", null], "install without AI");
assert.equal(cardFor({ ai: AI_MISSING, facts: jobFacts(40, 40), marker: markerInstalled() }).state, "installed", "play without AI");
assert.equal(cardFor({ ai: AI_MISSING, facts: noJobFacts(4, 0) }).state, "needs_characters", "characters come before the AI");
assert.equal(aiReadinessFromGate({ runtime_status: { installed_state: "installed" } }), AI_READY);
assert.equal(aiReadinessFromGate({ runtime_status: { installed_state: "model_missing" } }), AI_MISSING);
assert.equal(aiReadinessFromGate({ runtime_status: { installed_state: "not_installed" } }), AI_MISSING);
assert.equal(aiReadinessFromGate({ status: "model_ready" }), AI_UNKNOWN);
assert.equal(aiReadinessFromGate(null), AI_UNKNOWN);

// Characters, from the setup facts: an analysis that never ran still needs the user; a finished
// or skipped review, a confirmed character or no named speakers is done.
assert.equal(characterReviewState(noJobFacts(0, 0, setupFacts(null, null))), CHARACTERS_NEEDED, "never analyzed");
assert.equal(characterReviewState(noJobFacts(3, 0)), CHARACTERS_NEEDED, "analyzed, not reviewed");
assert.equal(characterReviewState(noJobFacts(3, 0, setupFacts("skipped"))), CHARACTERS_DONE, "skipped");
assert.equal(characterReviewState(noJobFacts(3, 0, setupFacts("reviewed", null))), CHARACTERS_DONE, "reviewed");
assert.equal(characterReviewState(noJobFacts(3, 1)), CHARACTERS_DONE, "a confirmed character");
assert.equal(characterReviewState(noJobFacts(0, 0)), CHARACTERS_DONE, "no named speakers");
assert.equal(characterReviewState({ status: "loaded", job: null, characters: { total: 0, verified: 0 } }), CHARACTERS_UNKNOWN, "setup facts unread");
assert.equal(characterReviewState({ status: "loaded", job: null, setup: setupFacts() }), CHARACTERS_UNKNOWN, "characters unread");
assert.equal(cardFor({ facts: noJobFacts(0, 0, setupFacts(null, null)) }).state, "needs_characters", "a game whose analysis never ran is not ready");
assert.equal(cardFor({ facts: noJobFacts(5, 0, setupFacts("skipped")) }).state, "ready", "a skipped review is durable");
assert.equal(cardFor({ facts: { status: "loaded", job: null, characters: { total: 0, verified: 0 } } }).state, "unknown", "setup facts unread");

// A run that is still starting its local AI has no lines counted yet, so it shows no percent.
const starting = cardFor({ generation: { status: GENERATION_KNOWN, generation: { profile_id: PROFILE_ID, job_id: "", game_name: "Alpha", completed: 0, total: 0, status: "starting" } } });
assert.deepEqual([starting.state, starting.action, starting.labelKey, starting.percent], ["translating", "pause", "gameCard.state.starting", null]);

// Install, update and removal: the running one shows on its game; another game waits for it.
for (const [mode, labelKey] of [["install", "gameCard.state.installing"], ["update", "gameCard.state.updating"], ["uninstall", "gameCard.state.removing"]]) {
  const view = cardFor({ facts: jobFacts(40, 40), activeInstall: { profile_id: PROFILE_ID, game_name: "Alpha", mode, step: "apply" } });
  assert.deepEqual([view.state, view.action, view.labelKey], ["installing", "open", labelKey], mode);
}
const otherInstall = { profile_id: "gp_other", game_name: "Other Game", mode: "install", step: "build" };
const waitsForInstall = cardFor({ facts: jobFacts(40, 40), activeInstall: otherInstall });
assert.deepEqual([waitsForInstall.state, waitsForInstall.disabledReasonKey, waitsForInstall.disabledReasonParams], ["translated", "gameCard.reason.anotherInstall", { name: "Other Game" }]);
assert.equal(cardFor({ facts: jobFacts(40, 40, artifact(false, [{ code: "artifact_outdated", reason: "x" }])), marker: markerInstalled(), activeInstall: otherInstall }).disabledReasonKey, "gameCard.reason.anotherInstall", "update waits too");
assert.equal(cardFor({ facts: jobFacts(40, 40), marker: markerInstalled(), activeInstall: otherInstall }).disabledReasonKey, null, "play never waits");
assert.equal(cardFor({ activeInstall: otherInstall }).disabledReasonKey, null, "translating does not wait for an install");

// A game folder that holds an earlier translation is updated, not installed over.
assert.deepEqual(summary(cardFor({ facts: jobFacts(40, 40), marker: markerInstalled({ job_id: "job_old" }) })), ["update_available", "update", "gameCard.state.updateAvailable", null], "earlier translation installed");
assert.equal(installedPatchJobId(markerInstalled({ job_id: "job_old" })), "job_old");
assert.equal(installedPatchJobId(markerInstalled({ operation_status: "applied" })), "job_1");
assert.equal(installedPatchJobId(markerInstalled({ operation_status: "dry_run_ready" })), null);
assert.equal(installedPatchJobId(markerMissing), null);

// A finished run that left the game folder to fix wins over the facts; one that changed nothing
// does not, and the original game after an update's removal is simply installed again.
assert.equal(installResultNeedsAttention(installResult()), false, "success");
assert.equal(installResultNeedsAttention(installResult({ code: "CHECK_FAILED", succeeded: false, game_folder: "unchanged", failed_step: "dry_run" })), false, "nothing changed");
assert.equal(installResultNeedsAttention(installResult({ code: "NOT_TRANSLATED_YET", succeeded: false, game_folder: "unchanged", job_id: null })), false, "refusal");
assert.equal(installResultNeedsAttention(installResult({ code: "VERIFY_FAILED", succeeded: false, game_folder: "translated", failed_step: "verify" })), true, "not checked");
assert.equal(installResultNeedsAttention(installResult({ code: "APPLY_FAILED_INCOMPLETE", succeeded: false, game_folder: "mixed", failed_step: "apply" })), true, "half-changed");
assert.equal(installResultNeedsAttention(installResult({ code: "VERIFY_FAILED", succeeded: false, game_folder: "unknown", failed_step: "verify" })), true, "unknown");
assert.equal(installResultNeedsAttention(installResult({ mode: "update", code: "BUILD_FAILED", succeeded: false, game_folder: "original", failed_step: "build" })), false, "update left the original game");
assert.equal(installResultNeedsAttention(installResult({ mode: "uninstall", code: "REMOVE_FAILED", succeeded: false, game_folder: "original", failed_step: "remove" })), true, "removal not recorded");
assert.equal(installResultNeedsAttention(null), false);
const needsRemoval = cardFor({
  facts: { ...jobFacts(40, 40), lastInstall: installResult({ code: "VERIFY_FAILED", succeeded: false, game_folder: "translated", failed_step: "verify" }) },
  marker: markerInstalled({ operation_status: "applied" }),
});
assert.deepEqual(summary(needsRemoval), ["error", "fix", "gameCard.state.installProblem", null], "files to fix are not Ready to play");
assert.equal(cardFor({ facts: { ...jobFacts(40, 40), lastInstall: installResult({ code: "CHECK_FAILED", succeeded: false, game_folder: "unchanged", failed_step: "dry_run" }) } }).state, "translated");

// Every state has a label and an action, and every key exists in both languages.
const states = new Set();
const keysUsed = new Set([
  "gameCard.reason.oneAtATime", "gameCard.reason.anotherInstall", "gameCard.state.translatedPartly",
  "gameCard.state.starting", "gameCard.state.updating", "gameCard.state.removing", "gameCard.state.installProblem",
  ...Object.values(GAME_CARD_ACTION_LABEL_KEYS),
]);
for (const view of [
  cardFor({ facts: noJobFacts(4, 0) }), cardFor(), translating, paused, cardFor({ facts: jobFacts(40, 40) }),
  cardFor({ ai: AI_MISSING }), cardFor({ activeInstall: { profile_id: PROFILE_ID, game_name: "Alpha", mode: "install", step: "apply" } }),
  cardFor({ facts: jobFacts(40, 40, artifact(true)), marker: markerInstalled() }),
  cardFor({ facts: jobFacts(40, 40, artifact(false, [{ code: "artifact_outdated", reason: "x" }])), marker: markerInstalled() }),
  cardFor({ installationStatus: "missing" }), needsRemoval, cardFor({ facts: undefined }), cardFor({ facts: { status: "failed" } }),
  cardFor({ facts: { ...jobFacts(10, 40), job: job("stale_source_changed") } }), cardFor({ marker: markerInstalled() }),
]) {
  states.add(view.state);
  keysUsed.add(view.labelKey);
  assert.ok(Object.hasOwn(GAME_CARD_ACTION_LABEL_KEYS, view.action), `${view.state} has a known action`);
}
assert.deepEqual([...states].sort(), [...GAME_CARD_STATES].sort(), "every card state is reachable");
for (const language of SUPPORTED_UI_LANGUAGES) {
  const known = new Set(translationKeys(language));
  for (const key of keysUsed) assert.ok(known.has(key), `${key} exists in ${language}`);
}
setUiLanguage("th");
assert.equal(t("gameCard.state.translating", { percent: 45 }), "กำลังแปล 45%");
assert.equal(t("gameCard.reason.oneAtATime", { name: "Other Game" }), "แปลได้ทีละเกม ตอนนี้กำลังแปล Other Game");
setUiLanguage("en");
assert.equal(t("gameCard.state.paused", { percent: 45 }), "45% translated");
setUiLanguage("th");

assert.equal(gameProgressPercent(18, 40), 45);
assert.equal(gameProgressPercent(39, 40), 97);
assert.equal(gameProgressPercent(50, 40), 100);
assert.equal(gameProgressPercent(5, 0), 0);
assert.equal(gameProgressPercent("x", 10), 0);

// Covers: ensure only for a game without a stored row or whose copied file went missing.
assert.equal(coverNeedsEnsure(undefined), true, "no stored row");
assert.equal(coverNeedsEnsure({ profile_id: PROFILE_ID, file_path: null, source: "auto", updated_at: null }), true, "copied file missing");
assert.equal(coverNeedsEnsure({ profile_id: PROFILE_ID, file_path: null, source: "user", updated_at: null }), true, "user file missing");
assert.equal(coverNeedsEnsure({ profile_id: PROFILE_ID, file_path: null, source: "none_found", updated_at: null }), false, "none_found is final");
assert.equal(coverNeedsEnsure({ profile_id: PROFILE_ID, file_path: "C:\\covers\\a.png", source: "auto", updated_at: null }), false);

assert.deepEqual(
  normalizeGameCover({ profile_id: PROFILE_ID, file_path: "C:\\covers\\gp_alpha-1a2b.png", source: "user", updated_at: "2026-11-15 10:00:00" }),
  { profile_id: PROFILE_ID, file_path: "C:\\covers\\gp_alpha-1a2b.png", source: "user", updated_at: "2026-11-15 10:00:00" },
);
assert.equal(normalizeGameCover({ profile_id: PROFILE_ID, file_path: null, source: "none_found", updated_at: "x" }).file_path, null);
assert.throws(() => normalizeGameCover({ profile_id: PROFILE_ID, file_path: null, source: "web" }), /unknown source/);
assert.throws(() => normalizeGameCover({ file_path: null, source: "auto" }), /cover.profile_id/);
assert.throws(() => normalizeGameCover(null), /not an object/);

assert.equal(gameInitial("alpha story"), "A");
assert.equal(gameInitial("  เกมทดสอบ"), "เก", "a leading Thai vowel keeps its consonant");
assert.equal(gameInitial("ไม้เรียว"), "ไม้", "the consonant keeps its tone mark");
assert.equal(gameInitial("แมว"), "แม");
assert.equal(gameInitial("เ"), "เ", "a lone vowel is still shown");
assert.equal(gameInitial("กาแฟ"), "ก", "a name that starts with a consonant shows one character");
assert.equal(gameInitial("👩‍💻 Coder"), "👩‍💻", "a whole character, not half of one");
assert.equal(gameInitial(""), "?");


console.log("game card state tests passed");
