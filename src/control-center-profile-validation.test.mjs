import assert from "node:assert/strict";
import { messageText, setUiLanguage, SUPPORTED_UI_LANGUAGES, t, translationKeys } from "./i18n.js";
import {
  activeAiSourceLabel,
  appSettingsUpdate,
  backendErrorCode,
  characterSkipTarget,
  clearCacheResultText,
  diagnosticsReportText,
  errorMessageText,
  freshK4GameRunState,
  interruptedTranslationError,
  isAiSourceLockedError,
  k4ModelStartBlocker,
  knownErrorText,
  manualCorrectionResultText,
  normalizeActiveK4Generation,
  normalizeAppSettings,
  savedCloudKeyKeptText,
  stripInternalErrorCodes,
  userFacingErrorMessage,
  userFacingErrorText,
  normalizeCloudChatTestResult,
  normalizeCloudProviderKeyTestResult,
  normalizeConfiguredCloudProviderList,
  buildK4StaticPatchOperationControls,
  computeBackendLabel,
  isK4RuntimeStoppedError,
  k4ArtifactStatusOutcome,
  k4CanPlayFromMarkerStatus,
  k4GenerationProgressOutcome,
  k4LiveJobIdAfterEvent,
  k4PartialBuildText,
  k4UntranslatedReasonsText,
  mergePatchMarkerStatuses,
  normalizeCharacterMetadataList,
  normalizeComputeBackend,
  normalizeGameProfile,
  normalizeGameProfilePatchMarkerStatus,
  normalizeK4JobProgressSummary,
  normalizeK4StaticPipelineStatus,
  normalizeK4StaticPatchArtifactStatus,
  normalizeK4StaticPatchOperationResult,
  normalizeProfileList,
  normalizeProfileMutation,
  normalizeTranslationJobList,
  sqliteStorageStatusText,
  summarizeK4UnitResults,
  supportedK4TargetLanguage,
  userFacingPath,
  withComputeBackendLabel,
} from "./control-center-profile-validation.js";

const profile = {
  profile_id: "gp_test",
  display_name: "Fixture VN",
  canonical_installation_path: "C:\\Games\\Fixture",
  canonical_executable_path: "C:\\Games\\Fixture\\Game.exe",
  executable_filename: "Game.exe",
  engine: "renpy",
  safety_classification: "safe_offline",
  capability_static_patch: "candidate",
  capability_game_bridge: "manual_review",
  capability_overlay: "recommended_fallback",
  preferred_delivery_mode: "overlay",
  installation_status: "available",
  source_language_override: "ja",
  last_seen_at: "2026-06-14T00:00:00Z",
  revision: 1,
  warnings: ["kept"],
};

assert.equal(normalizeGameProfile(profile).profile_id, "gp_test");
assert.equal(normalizeProfileList([profile]).length, 1);
// A rename sends the notes back unchanged, so the normalized profile keeps them.
assert.equal(normalizeGameProfile({ ...profile, user_notes: "Route A first" }).user_notes, "Route A first");
assert.equal(normalizeGameProfile(profile).user_notes, null);
assert.equal(normalizeGameProfile(profile).source_language_override, "ja");

assert.deepEqual(
  normalizeTranslationJobList([{ job_id: "job_1", profile_id: "gp_test", job_state: "ready_for_translation", patch_build_state: "not_started", extra: 1 }]),
  [{ job_id: "job_1", profile_id: "gp_test", job_state: "ready_for_translation", patch_build_state: "not_started", extra: 1 }],
);
assert.throws(() => normalizeTranslationJobList({}), /job list/);
assert.throws(() => normalizeTranslationJobList([{ job_id: "job_1" }]), /job.profile_id/);
assert.deepEqual(
  normalizeK4JobProgressSummary({ job_id: "job_1", total_unit_count: 40, completed_unit_count: 18, accepted_unit_count: 17, failed_unit_count: 1, review_unit_count: -2 }),
  { job_id: "job_1", total: 40, attempted: 18, completed: 18, accepted: 17, failed: 1, review: 0 },
);
assert.equal(normalizeK4JobProgressSummary({ job_id: "job_1", total_unit_count: 40, attempted_unit_count: 40, completed_unit_count: 37 }).attempted, 40);
assert.throws(() => normalizeK4JobProgressSummary(null), /job progress/);
assert.equal(
  normalizeProfileMutation({ profile, settings: { font_size: 24 }, match_result: null }).settings.font_size,
  24,
);

assert.throws(
  () => normalizeGameProfile({ ...profile, revision: -1 }),
  /invalid revision/,
);
assert.throws(
  () => normalizeGameProfile({ ...profile, profile_id: "" }),
  /profile_id/,
);
assert.throws(
  () => normalizeProfileList({ profile }),
  /profile list/,
);
assert.throws(
  () => normalizeProfileMutation({ settings: {} }),
  /profile payload/,
);

const characterRows = normalizeCharacterMetadataList([{
  profile_id: "gp_test",
  speaker_name: "Eri",
  display_name_th: "เอริ",
  gender: "female",
  honorific_usage: "chan",
  first_seen_source: "game/script.rpy",
  first_seen_line: 12,
  extract_source: "proposal",
  user_verified: false,
  created_at: "2026-07-02T00:00:00Z",
  updated_at: "2026-07-02T00:00:00Z",
}]);
assert.equal(characterRows[0].speaker_name, "Eri");
assert.equal(characterRows[0].first_seen_line, 12);
assert.throws(
  () => normalizeCharacterMetadataList([{ profile_id: "gp_test", user_verified: "no" }]),
  /speaker_name/,
);

const activeModel = {
  model_id: "gemma-4-E2B-it-Q4_K_M",
  display_name: "Gemma 4 E2B Q4_K_M",
  provider_id: "local-llama-cpp",
  provider_kind: "local_llama_cpp",
  source: "default",
  fallback_reason: null,
};

const runtimeStatus = {
  active_model: activeModel,
  provider_id: "local-llama-cpp",
  provider_kind: "local_llama_cpp",
  installed_state: "installed",
  active_state: "active",
  loaded_state: "not_loaded",
  running_state: "not_running",
  health_state: "unknown",
  provider_state: "provider_not_ready",
  status_detail: "Runtime files are installed, but no owned runtime process is loaded or running.",
  diagnostics: {
    installation_state: "installed",
    active_model_verified_for_provider: true,
    owned_server_running: false,
    owned_server_identity_present: false,
    owned_server_model_matches_active: false,
    health_probe_attempted: false,
  },
};

const generationAdmission = {
  decision: "denied_runtime_not_loaded",
  admitted: false,
  active_model: activeModel,
  provider_id: "local-llama-cpp",
  provider_kind: "local_llama_cpp",
  loaded_state: "not_loaded",
  running_state: "not_running",
  health_state: "unknown",
  provider_state: "provider_not_ready",
  generation_in_flight: false,
  status_detail: "Active model is selected, but no local runtime is loaded.",
};

const k4Status = {
  overall_status: "implemented_unverified",
  backend_status: "backend_tested",
  real_ai_model_runtime: "not_proven",
  real_game_e2e: "not_proven",
  real_game_write: "not_performed",
  model_runtime_gate: {
    status: "blocked",
    target_language: "th",
    active_model: activeModel,
    runtime_status: runtimeStatus,
    generation_admission: generationAdmission,
    supported_target_languages: ["th", "ja"],
    context_window_tokens: 2048,
    min_recommended_context_for_vn: 4096,
    limitations: [{ kind: "context_window_too_small", actual: 2048, recommended: 4096 }],
    reasons: [{
      code: "k3_generation_admission_denied",
      severity: "blocking",
      message: "K3 generation admission denied model use for K4.",
    }],
  },
  stages: [{
    id: "source_readiness_gate",
    label: "Source and readiness gate",
    status: "backend_tested",
    evidence: "covered",
  }],
  operations: [{
    operation: "build",
    label: "Build",
    backend_status: "backend_tested_temp_fixture_only",
    available_for_real_game: false,
    ui_action: "guarded_command",
    blocker_code: "real_game_e2e_not_proven",
    command_name: "build_static_patch_artifact",
    command_available: true,
    requires_confirmation: false,
    disabled_reason: null,
  }, {
    operation: "dry_run",
    label: "Dry-run",
    backend_status: "backend_tested_temp_fixture_only",
    available_for_real_game: false,
    ui_action: "guarded_command",
    blocker_code: "real_game_e2e_not_proven",
    command_name: "run_static_patch_operation",
    command_available: true,
    requires_confirmation: false,
    disabled_reason: null,
  }, {
    operation: "apply",
    label: "Apply",
    backend_status: "backend_tested_temp_fixture_only",
    available_for_real_game: false,
    ui_action: "guarded_command",
    blocker_code: "real_game_write_disabled_slice_11",
    command_name: "run_static_patch_operation",
    command_available: true,
    requires_confirmation: true,
    disabled_reason: null,
  }, {
    operation: "verify",
    label: "Verify",
    backend_status: "backend_tested_temp_fixture_only",
    available_for_real_game: false,
    ui_action: "guarded_command",
    blocker_code: "real_game_e2e_not_proven",
    command_name: "run_static_patch_operation",
    command_available: true,
    requires_confirmation: false,
    disabled_reason: null,
  }, {
    operation: "remove",
    label: "Remove",
    backend_status: "backend_tested_temp_fixture_only",
    available_for_real_game: false,
    ui_action: "guarded_command",
    blocker_code: "real_game_write_disabled_slice_11",
    command_name: "run_static_patch_operation",
    command_available: true,
    requires_confirmation: true,
    disabled_reason: null,
  }],
  blockers: [{
    code: "real_model_runtime_not_proven",
    message: "No real AI/model runtime was used or proven for K4 translation.",
  }],
};

assert.equal(
  normalizeK4StaticPipelineStatus(k4Status).model_runtime_gate.generation_admission.decision,
  "denied_runtime_not_loaded",
);
assert.throws(
  () => normalizeK4StaticPipelineStatus({
    ...k4Status,
    model_runtime_gate: { ...k4Status.model_runtime_gate, generation_admission: null },
  }),
  /generation_admission/,
);

const operationResult = {
  job: {
    job_id: "job_test",
    profile_id: "gp_test",
    job_state: "ready_for_translation",
    patch_build_state: "not_started",
  },
  operation: "dry_run",
  status: "blocked",
  blockers: [{
    code: "source_fingerprint_changed",
    reason: "Source files changed since this translation job was created.",
  }],
  planned_paths: [{
    relative_path: "game/tl/th/kotone_static_patch_job_test.rpy",
    artifact_path: "C:\\Temp\\artifact.rpy",
    destination_path: "C:\\Game\\game\\tl\\th\\kotone_static_patch_job_test.rpy",
    action: "write",
  }],
  hashes_checked: [{
    relative_path: "game/tl/th/kotone_static_patch_job_test.rpy",
    target: "staged_artifact",
    expected_sha256: "a".repeat(64),
    actual_sha256: null,
    matched: false,
  }],
  manifest: null,
};

const normalizedOperationResult = normalizeK4StaticPatchOperationResult(operationResult);
assert.equal(normalizedOperationResult.job.job_id, "job_test");
assert.equal(normalizedOperationResult.operation, "dry_run");
assert.equal(normalizedOperationResult.blockers[0].code, "source_fingerprint_changed");
assert.equal(normalizedOperationResult.planned_paths[0].action, "write");
assert.throws(
  () => normalizeK4StaticPatchOperationResult({ ...operationResult, operation: "" }),
  /operation/,
);

const k4Operations = normalizeK4StaticPipelineStatus(k4Status).operations;
const noProfileControls = buildK4StaticPatchOperationControls(k4Operations, {});
assert.equal(noProfileControls.find((control) => control.operation === "build").disabled, true);
assert.match(noProfileControls.find((control) => control.operation === "build").blocker, /profile/i);

const noJobControls = buildK4StaticPatchOperationControls(k4Operations, {
  active_profile_id: "gp_test",
});
assert.equal(noJobControls.find((control) => control.operation === "build").disabled, false);
assert.equal(noJobControls.find((control) => control.operation === "dry_run").disabled, true);
assert.match(noJobControls.find((control) => control.operation === "dry_run").blocker, /job/i);

const jobOnlyControls = buildK4StaticPatchOperationControls(k4Operations, {
  active_profile_id: "gp_test",
  job_id: "job_test",
});
assert.equal(jobOnlyControls.find((control) => control.operation === "build").disabled, false);
assert.equal(jobOnlyControls.find((control) => control.operation === "dry_run")?.disabled ?? true, true);

const artifactControls = buildK4StaticPatchOperationControls(k4Operations, {
  active_profile_id: "gp_test",
  job_id: "job_test",
  artifact_ready: true,
});
assert.equal(artifactControls.find((control) => control.operation === "dry_run")?.disabled ?? true, false);
assert.equal(artifactControls.find((control) => control.operation === "apply").disabled, true);

const dryRunReadyControls = buildK4StaticPatchOperationControls(k4Operations, {
  active_profile_id: "gp_test",
  job_id: "job_test",
  artifact_ready: true,
  last_operation: { operation: "dry_run", status: "ready" },
});
assert.equal(dryRunReadyControls.find((control) => control.operation === "apply").disabled, false);
assert.equal(dryRunReadyControls.find((control) => control.operation === "apply").requires_confirmation, true);

const blockedControls = buildK4StaticPatchOperationControls([
  { ...k4Operations[0], command_available: false, disabled_reason: "Backend blocker" },
], {
  active_profile_id: "gp_test",
  job_id: "job_test",
});
assert.equal(blockedControls[0].disabled, true);
assert.equal(blockedControls[0].blocker, "Backend blocker");

const controlFor = (controls, operation) => controls.find((control) => control.operation === operation);
assert.equal(controlFor(artifactControls, "verify").job_id, "job_test");
assert.match(controlFor(artifactControls, "remove").blocker, /Apply or verify/);

const appliedMarkerStatus = {
  profile_id: "gp_test",
  marker_path: "C:\\Games\\Fixture\\.kotone\\translation_manifest.json",
  state: "current",
  blockers: [],
  marker: {
    ownership_marker: "kotone_static_patch_game_marker",
    profile_id: "gp_test",
    job_id: "job_applied",
    target_language: "th",
    operation_status: "applied",
  },
};
const markerStatusWith = ({ state = "current", ...marker } = {}) => ({
  ...appliedMarkerStatus,
  state,
  marker: { ...appliedMarkerStatus.marker, ...marker },
});

// After a restart there is no in-memory last operation and no built artifact for the active job.
const restartedMarkerControls = buildK4StaticPatchOperationControls(k4Operations, {
  active_profile_id: "gp_test",
  job_id: "job_newest",
  marker_status: appliedMarkerStatus,
});
for (const operation of ["verify", "remove"]) {
  assert.equal(controlFor(restartedMarkerControls, operation).disabled, false);
  assert.equal(controlFor(restartedMarkerControls, operation).blocker, null);
  assert.equal(controlFor(restartedMarkerControls, operation).job_id, "job_applied");
}
assert.equal(controlFor(restartedMarkerControls, "dry_run").disabled, true);
assert.equal(controlFor(restartedMarkerControls, "apply").disabled, true);
assert.equal(controlFor(restartedMarkerControls, "dry_run").job_id, "job_newest");

const markerWithoutActiveJobControls = buildK4StaticPatchOperationControls(k4Operations, {
  active_profile_id: "gp_test",
  marker_status: appliedMarkerStatus,
});
assert.equal(controlFor(markerWithoutActiveJobControls, "remove").disabled, false);
assert.equal(controlFor(markerWithoutActiveJobControls, "remove").job_id, "job_applied");
assert.match(controlFor(markerWithoutActiveJobControls, "dry_run").blocker, /job/i);

for (const markerStatus of [
  markerStatusWith({ operation_status: "verified" }),
  markerStatusWith({ state: "stale", operation_status: "applied" }),
  markerStatusWith({ state: "stale", operation_status: "blocked" }),
]) {
  const controls = buildK4StaticPatchOperationControls(k4Operations, {
    active_profile_id: "gp_test",
    job_id: "job_newest",
    marker_status: markerStatus,
  });
  assert.equal(controlFor(controls, "verify").disabled, false);
  assert.equal(controlFor(controls, "remove").disabled, false);
}

for (const markerStatus of [
  markerStatusWith({ state: "removed", operation_status: "removed" }),
  markerStatusWith({ state: "current", operation_status: "removed" }),
  markerStatusWith({ state: "stale", operation_status: "ready" }),
  markerStatusWith({ state: "missing" }),
  markerStatusWith({ state: "invalid" }),
  markerStatusWith({ state: "error" }),
  { ...appliedMarkerStatus, state: "invalid", marker: null },
  markerStatusWith({ ownership_marker: "foreign_tool_marker" }),
  markerStatusWith({ job_id: "" }),
  markerStatusWith({ profile_id: "gp_other" }),
  { ...appliedMarkerStatus, profile_id: "gp_other" },
]) {
  const controls = buildK4StaticPatchOperationControls(k4Operations, {
    active_profile_id: "gp_test",
    job_id: "job_newest",
    marker_status: markerStatus,
  });
  assert.equal(controlFor(controls, "verify").disabled, true);
  assert.equal(controlFor(controls, "remove").disabled, true);
  assert.equal(controlFor(controls, "remove").job_id, "job_newest");
}

const otherProfileActiveControls = buildK4StaticPatchOperationControls(k4Operations, {
  active_profile_id: "gp_other",
  job_id: "job_other",
  marker_status: appliedMarkerStatus,
});
assert.equal(controlFor(otherProfileActiveControls, "remove").disabled, true);
assert.equal(controlFor(otherProfileActiveControls, "remove").job_id, "job_other");

const sessionVerifiedWithRemovedMarkerControls = buildK4StaticPatchOperationControls(k4Operations, {
  active_profile_id: "gp_test",
  job_id: "job_test",
  artifact_ready: true,
  last_operation: { operation: "verify", status: "verified" },
  marker_status: markerStatusWith({ state: "removed", operation_status: "removed" }),
});
assert.equal(controlFor(sessionVerifiedWithRemovedMarkerControls, "remove").disabled, false);
assert.equal(controlFor(sessionVerifiedWithRemovedMarkerControls, "remove").job_id, "job_test");

const unitResult = (unit_id, state, extra = {}) => ({ unit_id, state, ...extra });
assert.equal(summarizeK4UnitResults(undefined, 3), null);
assert.equal(summarizeK4UnitResults(null, 3), null);
assert.equal(summarizeK4UnitResults([unitResult("", "accepted")], 1), null);
assert.equal(summarizeK4UnitResults([{ unit_id: "u1" }], 1), null);
assert.equal(summarizeK4UnitResults(["u1"], 1), null);

const fullyAcceptedSummary = summarizeK4UnitResults([
  unitResult("u1", "accepted"),
  unitResult("u2", "repaired_accepted"),
], 2);
assert.equal(fullyAcceptedSummary.untranslated_count, 0);
assert.equal(fullyAcceptedSummary.accepted_count, 2);
assert.deepEqual(fullyAcceptedSummary.reasons, []);
assert.equal(k4UntranslatedReasonsText(fullyAcceptedSummary), "");

const partialSummary = summarizeK4UnitResults([
  unitResult("u1", "accepted"),
  unitResult("u2", "provider_failed", { failure: { code: "output_identical_to_source", message: "copied" } }),
  unitResult("u2", "provider_failed", { failure: { code: "output_identical_to_source", message: "copied" } }),
  unitResult("u3", "provider_failed", { failure: { code: "output_not_target_script", message: "not Thai" } }),
  unitResult("u4", "provider_failed", { failure: { code: "output_not_target_script", message: "not Thai" } }),
  unitResult("u5", "needs_repair", {
    failure: null,
    validation: { errors: [{ code: "missing_token", message: "Frozen token is missing." }] },
  }),
  unitResult("u6", "provider_failed", { failure: { code: "provider_timeout", message: "timed out" } }),
  unitResult("u7", "repair_failed"),
  unitResult("u8", "provider_failed", { failure: { code: "output_too_long", message: "long" } }),
  unitResult("u8", "accepted"),
], 8);
assert.equal(partialSummary.unit_count, 8);
assert.equal(partialSummary.accepted_count, 2);
assert.equal(partialSummary.untranslated_count, 6);
assert.deepEqual(
  partialSummary.reasons.map((reason) => [reason.code, reason.count]),
  [
    ["output_not_target_script", 2],
    ["output_identical_to_source", 1],
    ["missing_token", 1],
    ["provider_timeout", 1],
    ["repair_failed", 1],
  ],
);
assert.equal(partialSummary.reasons[0].text, "the AI did not answer in Thai");
assert.equal(partialSummary.reasons[2].text, "another problem");
// Unmapped codes share one plain-language reason and never reach the user-facing text.
assert.equal(
  k4PartialBuildText(partialSummary),
  "6 lines could not be translated and will stay in the original language. The rest of the patch is ready. "
    + "Most common reasons: another problem (3); the AI did not answer in Thai (2); "
    + "the AI copied the original line (1).",
);
assert.doesNotMatch(k4PartialBuildText(partialSummary), /missing_token|provider_timeout|repair_failed/);

const runtimeFailureSummary = summarizeK4UnitResults([
  unitResult("u1", "accepted"),
  unitResult("u2", "provider_failed", {
    failure: { code: "local_model_unit_fallback_failed", message: "connection refused" },
  }),
  unitResult("u3", "provider_failed", {
    failure: { code: "local_model_unit_fallback_failed", message: "timed out" },
  }),
  unitResult("u4", "frozen_snapshot_invalid", {
    failure: { code: "frozen_unit_snapshot_changed", message: "snapshot changed" },
  }),
], 4);
assert.deepEqual(
  runtimeFailureSummary.reasons.map((reason) => [reason.code, reason.text, reason.count]),
  [
    ["local_model_unit_fallback_failed", "the local AI did not respond", 2],
    ["frozen_unit_snapshot_changed", "the game text changed since extraction", 1],
  ],
);
assert.equal(
  k4PartialBuildText(runtimeFailureSummary),
  "3 lines could not be translated and will stay in the original language. The rest of the patch is ready. "
    + "Most common reasons: the local AI did not respond (2); the game text changed since extraction (1).",
);

const missingResultSummary = summarizeK4UnitResults([unitResult("u1", "accepted")], 3);
assert.equal(missingResultSummary.untranslated_count, 2);
assert.deepEqual(missingResultSummary.reasons.map((reason) => reason.code), ["unit_result_missing"]);
assert.equal(
  k4PartialBuildText(missingResultSummary),
  "2 lines could not be translated and will stay in the original language. The rest of the patch is ready. "
    + "Most common reasons: no translation result was returned (2).",
);
assert.equal(summarizeK4UnitResults([unitResult("u1", "accepted")], undefined).untranslated_count, 0);

const singleLineSummary = summarizeK4UnitResults([
  unitResult("u1", "accepted"),
  unitResult("u2", "provider_failed", { failure: { code: "output_tokens_mismatch", message: "codes" } }),
], 2);
assert.match(k4PartialBuildText(singleLineSummary), /^1 line could not be translated/);
assert.match(k4PartialBuildText(singleLineSummary), /game codes in the line were changed or lost \(1\)\.$/);
assert.match(k4PartialBuildText(null), /could not read which lines were translated/);
assert.doesNotMatch(k4PartialBuildText(null), /\b0 lines\b/);

assert.equal(supportedK4TargetLanguage("th"), "th");
for (const value of ["en", "", undefined, null, "TH", "ja"]) {
  assert.equal(supportedK4TargetLanguage(value), "th");
}

assert.equal(k4CanPlayFromMarkerStatus(null), false);
assert.equal(k4CanPlayFromMarkerStatus({ state: "missing", marker: { operation_status: "verified" } }), false);
assert.equal(k4CanPlayFromMarkerStatus({ state: "stale", marker: { operation_status: "verified" } }), false);
assert.equal(k4CanPlayFromMarkerStatus({ state: "current", marker: { operation_status: "removed" } }), false);
assert.equal(k4CanPlayFromMarkerStatus({ state: "current", marker: { operation_status: "verified" } }), true);

const currentMarker = {
  operation_status: "verified",
  target_language: "th",
  job_id: "job_test",
};
const currentMarkerStatus = { state: "current", blockers: [], marker: currentMarker };
const playContext = { targetLanguage: "th", jobId: "job_test" };
assert.equal(k4CanPlayFromMarkerStatus(currentMarkerStatus), true);
assert.equal(k4CanPlayFromMarkerStatus(currentMarkerStatus, playContext), true);
assert.equal(
  k4CanPlayFromMarkerStatus(
    { ...currentMarkerStatus, marker: { ...currentMarker, operation_status: "applied" } },
    playContext,
  ),
  true,
);
assert.equal(k4CanPlayFromMarkerStatus(currentMarkerStatus, { ...playContext, targetLanguage: "ja" }), false);
assert.equal(k4CanPlayFromMarkerStatus(currentMarkerStatus, { ...playContext, jobId: "job_other" }), false);
assert.equal(k4CanPlayFromMarkerStatus(currentMarkerStatus, { targetLanguage: "th", jobId: null }), true);
assert.equal(k4CanPlayFromMarkerStatus(currentMarkerStatus, { targetLanguage: "", jobId: "" }), true);
assert.equal(
  k4CanPlayFromMarkerStatus(
    { ...currentMarkerStatus, marker: { operation_status: "verified" } },
    playContext,
  ),
  false,
);
assert.equal(
  k4CanPlayFromMarkerStatus(
    { ...currentMarkerStatus, marker: { ...currentMarker, operation_status: "blocked" } },
    playContext,
  ),
  false,
);
for (const state of ["missing", "removed", "stale", "invalid", "error"]) {
  assert.equal(k4CanPlayFromMarkerStatus({ ...currentMarkerStatus, state }, playContext), false);
}

const invalidMarkerStatus = normalizeGameProfilePatchMarkerStatus({
  profile_id: "gp_test",
  marker_path: "C:\\Games\\Fixture\\.kotone\\translation_manifest.json",
  state: "invalid",
  blockers: [{
    code: "game_marker_ownership_invalid",
    reason: "Marker file is not owned by Kotone.",
  }],
  marker: null,
});
assert.equal(invalidMarkerStatus.state, "invalid");
assert.equal(invalidMarkerStatus.marker, null);
assert.equal(invalidMarkerStatus.blockers[0].code, "game_marker_ownership_invalid");
assert.equal(k4CanPlayFromMarkerStatus(invalidMarkerStatus, playContext), false);

const artifactStatus = {
  job: operationResult.job,
  artifact_ready: true,
  artifact_root: "C:\\Kotone\\artifacts\\job_test\\th",
  manifest_path: "C:\\Kotone\\artifacts\\job_test\\th\\manifest.json",
  manifest: { artifact_id: "artifact_test" },
  blockers: [],
};
const normalizedArtifactStatus = normalizeK4StaticPatchArtifactStatus(artifactStatus);
assert.equal(normalizedArtifactStatus.job.job_id, "job_test");
assert.equal(normalizedArtifactStatus.artifact_ready, true);
assert.equal(normalizedArtifactStatus.manifest.artifact_id, "artifact_test");
assert.deepEqual(normalizedArtifactStatus.blockers, []);
const missingArtifactStatus = normalizeK4StaticPatchArtifactStatus({
  ...artifactStatus,
  artifact_ready: false,
  manifest: null,
  blockers: [{ code: "artifact_manifest_missing", reason: "No staged artifact manifest exists." }],
});
assert.equal(missingArtifactStatus.manifest, null);
assert.equal(missingArtifactStatus.blockers[0].code, "artifact_manifest_missing");
assert.throws(() => normalizeK4StaticPatchArtifactStatus(null), /not an object/);
assert.throws(() => normalizeK4StaticPatchArtifactStatus([artifactStatus]), /not an object/);

const readyOutcome = k4ArtifactStatusOutcome(normalizedArtifactStatus, null);
assert.equal(readyOutcome.artifactReady, true);
assert.equal(readyOutcome.lastBuildResult.can_build, true);
assert.equal(readyOutcome.lastBuildResult.artifact.artifact_id, "artifact_test");
assert.equal(readyOutcome.lastBuildResult.artifact.output_root, artifactStatus.artifact_root);
assert.equal(readyOutcome.lastBuildResult.artifact.manifest_path, artifactStatus.manifest_path);

const blockedSameJobBuild = {
  job: operationResult.job,
  can_build: false,
  blockers: [{ code: "character_metadata_missing", reason: "Character analysis has not run." }],
  artifact: null,
};
assert.deepEqual(
  k4ArtifactStatusOutcome(missingArtifactStatus, null),
  { artifactReady: false, lastBuildResult: null },
);
assert.equal(
  k4ArtifactStatusOutcome(missingArtifactStatus, blockedSameJobBuild).lastBuildResult,
  blockedSameJobBuild,
);
assert.equal(
  k4ArtifactStatusOutcome(missingArtifactStatus, {
    ...blockedSameJobBuild,
    job: { ...operationResult.job, job_id: "job_other" },
  }).lastBuildResult,
  null,
);
assert.equal(
  k4ArtifactStatusOutcome(missingArtifactStatus, readyOutcome.lastBuildResult).lastBuildResult,
  null,
);
const mismatchOutcome = k4ArtifactStatusOutcome({
  ...missingArtifactStatus,
  blockers: [{ code: "manifest_target_language_mismatch", reason: "Artifact was built for another language." }],
}, blockedSameJobBuild);
assert.equal(mismatchOutcome.artifactReady, false);
assert.deepEqual(mismatchOutcome.lastBuildResult, {
  job: operationResult.job,
  can_build: false,
  blockers: [{ code: "manifest_target_language_mismatch", reason: "Artifact was built for another language." }],
  artifact: null,
});
assert.equal(
  k4ArtifactStatusOutcome({ ...normalizedArtifactStatus, manifest: null }, null).artifactReady,
  false,
);

const markerA = { profile_id: "gp_a", state: "current" };
const markerAOlder = { profile_id: "gp_a", state: "stale" };
const markerB = { profile_id: "gp_b", state: "missing" };
const previousMarkers = new Map([["gp_a", markerA], ["gp_b", markerB]]);
const latestMarkerRequests = new Map([["gp_a", 5], ["gp_b", 3]]);
const olderResponseMerge = mergePatchMarkerStatuses(
  previousMarkers,
  [{ profileId: "gp_a", seq: 4, status: markerAOlder }],
  latestMarkerRequests,
);
assert.equal(olderResponseMerge.get("gp_a"), markerA);
assert.equal(olderResponseMerge.get("gp_b"), markerB);
assert.equal(
  mergePatchMarkerStatuses(
    previousMarkers,
    [{ profileId: "gp_a", seq: 5, status: markerAOlder }],
    latestMarkerRequests,
  ).get("gp_a"),
  markerAOlder,
);
assert.equal(previousMarkers.get("gp_a"), markerA);
const prunedMarkers = mergePatchMarkerStatuses(
  previousMarkers,
  [{ profileId: "gp_b", seq: 3, status: markerB }],
  latestMarkerRequests,
  { prune: true, libraryProfileIds: ["gp_b"] },
);
assert.deepEqual([...prunedMarkers.keys()], ["gp_b"]);
assert.deepEqual(
  [...mergePatchMarkerStatuses(previousMarkers, [], latestMarkerRequests, { libraryProfileIds: [] }).keys()],
  ["gp_a", "gp_b"],
);
assert.deepEqual(
  [...mergePatchMarkerStatuses(
    previousMarkers,
    [{ profileId: "gp_c", seq: 9, status: markerB }],
    new Map([["gp_c", 9]]),
    { prune: true, libraryProfileIds: ["gp_a"] },
  ).keys()],
  ["gp_a"],
);

const healthyStorageDiagnostics = {
  app_local_data_dir: "C:\\Users\\Fixture\\AppData\\Local\\com.kotone.vntranslator",
  cache: {
    database_path: "C:\\Users\\Fixture\\AppData\\Local\\com.kotone.vntranslator\\translation_cache.db",
    integrity_check: "ok",
    connection_autocommit: true,
    profile_count: 2,
    translation_job_count: 3,
    character_metadata_count: 4,
    durable_profile_count: 2,
    durable_translation_job_count: 3,
    durable_character_metadata_count: 4,
    durable_read_error: null,
  },
};
const storageStatus = (cache) => sqliteStorageStatusText({
  ...healthyStorageDiagnostics,
  cache: { ...healthyStorageDiagnostics.cache, ...cache },
});
const healthyStorageText = storageStatus({});
assert.match(healthyStorageText, /^OK · integrity ok · connection autocommit · 2 profile\(s\) · 3 job\(s\)/);
assert.doesNotMatch(healthyStorageText, /duplicate/i);
assert.match(
  storageStatus({ database_path: "c:/users/fixture/appdata/local/com.kotone.vntranslator/translation_cache.db" }),
  /^OK /,
);
assert.match(storageStatus({ integrity_check: null }), /^CHECK · integrity not checked/);
assert.match(
  storageStatus({ integrity_check: "*** in database main ***; row 7 missing from index" }),
  /^CHECK · \*\*\* in database main \*\*\*; row 7 missing from index/,
);
assert.match(
  storageStatus({ database_path: "D:\\Other\\translation_cache.db" }),
  /^CHECK · database path differs from app data folder · integrity ok/,
);
assert.match(
  storageStatus({ database_path: null }),
  /^CHECK · database path differs from app data folder/,
);
assert.match(storageStatus({ connection_autocommit: false }), /^CHECK · .*connection transaction is open/);
assert.match(
  storageStatus({ durable_profile_count: 1 }),
  /^CHECK · .*live\/durable mismatch: profiles 2\/1, jobs 3\/3, characters 4\/4/,
);
const durableErrorText = storageStatus({
  integrity_check: null,
  durable_profile_count: null,
  durable_translation_job_count: null,
  durable_character_metadata_count: null,
  durable_read_error: "unable to open database file",
});
assert.match(durableErrorText, /^CHECK · integrity not checked/);
assert.match(durableErrorText, /durable read unavailable/);
assert.match(durableErrorText, /durable read error: unable to open database file$/);

const keyTestResult = {
  provider_kind: "openai",
  auth_status: "passed",
  reachable: true,
  tested_endpoint_or_model: "GET /v1/models",
  latency_ms: 42,
  usage_summary: "model_list_count=3",
  sanitized_error_code: null,
  sanitized_error_message: null,
  key_fingerprint: "...abc",
  available_model_ids: ["gpt-5.4", "gpt-5.4-mini", "gpt-5.4-nano"],
};

assert.equal(normalizeCloudProviderKeyTestResult(keyTestResult).auth_status, "passed");
assert.equal(normalizeCloudProviderKeyTestResult(keyTestResult).latency_ms, 42);
assert.deepEqual(
  normalizeCloudProviderKeyTestResult(keyTestResult).available_model_ids,
  ["gpt-5.4", "gpt-5.4-mini", "gpt-5.4-nano"],
);
assert.throws(
  () => normalizeCloudProviderKeyTestResult({ ...keyTestResult, reachable: "yes" }),
  /reachable/,
);
assert.throws(
  () => normalizeCloudProviderKeyTestResult({ ...keyTestResult, key_fingerprint: "" }),
  /key_fingerprint/,
);
assert.throws(
  () => normalizeCloudProviderKeyTestResult({ ...keyTestResult, available_model_ids: undefined }),
  /available_model_ids/,
);

const configuredProviders = [
  { provider_kind: "openai", configured: true, key_fingerprint: "...abc" },
  { provider_kind: "gemini", configured: false, key_fingerprint: null },
];
assert.equal(normalizeConfiguredCloudProviderList(configuredProviders).length, 2);
assert.equal(normalizeConfiguredCloudProviderList(configuredProviders)[0].configured, true);
assert.equal(normalizeConfiguredCloudProviderList(configuredProviders)[1].key_fingerprint, null);
assert.throws(() => normalizeConfiguredCloudProviderList({}), /not an array/);

const cloudChatTestResult = {
  provider_kind: "openai",
  model_id: "gpt-5.4-nano",
  response_text: "Hello! I'm ready.",
  latency_ms: 128,
  key_fingerprint: "...abc",
};
assert.equal(normalizeCloudChatTestResult(cloudChatTestResult).response_text, "Hello! I'm ready.");
assert.throws(
  () => normalizeCloudChatTestResult({ ...cloudChatTestResult, response_text: "" }),
  /response_text/,
);

const backendLabel = (value) => computeBackendLabel(normalizeComputeBackend(value));
assert.equal(
  backendLabel({ kind: "gpu", device_name: "NVIDIA GeForce GTX 1650 with Max-Q Design", fallback_reason: null }),
  "GPU: NVIDIA GeForce GTX 1650 with Max-Q Design",
);
assert.equal(backendLabel({ kind: "gpu", device_name: null, fallback_reason: null }), "GPU");
assert.equal(backendLabel({ kind: "cpu", device_name: null, fallback_reason: null }), "CPU");
assert.equal(
  backendLabel({ kind: "cpu", device_name: null, fallback_reason: "GPU start failed: out of memory" }),
  "CPU (GPU unavailable: GPU start failed: out of memory)",
);
assert.equal(normalizeComputeBackend(null), null);
assert.equal(normalizeComputeBackend(undefined), null);
assert.equal(backendLabel(null), "");
assert.equal(backendLabel(undefined), "");
assert.deepEqual(
  normalizeComputeBackend({ kind: "metal", device_name: "Apple GPU", fallback_reason: 7 }),
  { kind: "unknown", device_name: "Apple GPU", fallback_reason: null },
);
assert.equal(backendLabel({ kind: "metal", device_name: "Apple GPU" }), "Compute: unknown");
assert.equal(backendLabel({ kind: "GPU", device_name: "NVIDIA" }), "Compute: unknown");
assert.equal(backendLabel({ device_name: "NVIDIA" }), "Compute: unknown");
assert.equal(backendLabel({ kind: "gpu", device_name: { name: "NVIDIA" } }), "GPU");
assert.equal(
  withComputeBackendLabel("Running", normalizeComputeBackend({ kind: "gpu", device_name: "Vulkan1" })),
  "Running · GPU: Vulkan1",
);
assert.equal(withComputeBackendLabel("Running", null), "Running");

assert.equal(
  isK4RuntimeStoppedError(
    "Local AI runtime stopped and the automatic restart failed [K4_RUNTIME_STOPPED]",
  ),
  true,
);
assert.equal(isK4RuntimeStoppedError("Translation stopped by user [K4_GENERATION_STOPPED]"), false);
assert.equal(isK4RuntimeStoppedError("K4 generation requires a loaded healthy local model [K4_MODEL_RUNTIME_NOT_READY]"), false);
assert.equal(isK4RuntimeStoppedError(null), false);
assert.equal(isK4RuntimeStoppedError(undefined), false);

assert.equal(
  k4GenerationProgressOutcome(
    "running",
    "runtime_restarting",
    "The local AI runtime stopped; restarting it and retrying the current lines.",
  ),
  "runtime_notice",
);
assert.equal(
  k4GenerationProgressOutcome(
    "running",
    "runtime_restarted",
    "The local AI runtime was restarted; translation continues.",
  ),
  "runtime_notice",
);
assert.equal(
  k4GenerationProgressOutcome("running", "translation_in_progress", "Provider request failed: timeout"),
  "running",
);
assert.equal(k4GenerationProgressOutcome("running", "translation_in_progress", ""), "running");
assert.equal(k4GenerationProgressOutcome("completed", "translation_completed", ""), "completed");
assert.equal(
  k4GenerationProgressOutcome(
    "stopped",
    "translation_checkpoint_saved",
    "The local AI runtime stopped (connection refused); automatic restart failed: missing files [K4_RUNTIME_STOPPED]",
  ),
  "runtime_stopped",
);
assert.equal(
  k4GenerationProgressOutcome("stopped", "translation_checkpoint_saved", "Disk is full"),
  "paused",
);
assert.equal(k4GenerationProgressOutcome("paused", "translation_checkpoint_saved", null), "paused");
assert.equal(k4GenerationProgressOutcome("cancelled", "translation_checkpoint_saved", ""), "paused");

// Pause targets only the job a registered run reported, and nothing once the run ended.
assert.equal(k4LiveJobIdAfterEvent("", "runtime_notice"), "");
assert.equal(k4LiveJobIdAfterEvent(undefined, "running"), "");
assert.equal(k4LiveJobIdAfterEvent("   ", "running"), "");
assert.equal(k4LiveJobIdAfterEvent("job_7", "running"), "job_7");
assert.equal(k4LiveJobIdAfterEvent("job_7", "runtime_notice"), "job_7");
for (const ended of ["completed", "paused", "runtime_stopped"]) {
  assert.equal(k4LiveJobIdAfterEvent("job_7", ended), "", ended);
}

const gpuBackend = {
  kind: "gpu",
  device_name: "NVIDIA GeForce GTX 1650 with Max-Q Design",
  fallback_reason: null,
};
assert.deepEqual(
  normalizeK4StaticPipelineStatus({
    ...k4Status,
    model_runtime_gate: {
      ...k4Status.model_runtime_gate,
      runtime_status: { ...runtimeStatus, compute_backend: gpuBackend },
    },
  }).model_runtime_gate.runtime_status.compute_backend,
  gpuBackend,
);
assert.equal(
  normalizeK4StaticPipelineStatus(k4Status).model_runtime_gate.runtime_status.compute_backend,
  null,
);

assert.equal(activeAiSourceLabel({ source_kind: "local", display_name: "Gemma 4 E4B" }), "Local: Gemma 4 E4B");
assert.equal(
  activeAiSourceLabel({ source_kind: "cloud", provider_label: "Claude", display_name: "Claude Haiku" }),
  "Claude: Claude Haiku",
);
assert.equal(activeAiSourceLabel({ source_kind: "none" }), "None");
assert.equal(activeAiSourceLabel(null), "None");

const diagnosticsRuntime = {
  runtimeState: "running",
  modelState: "loaded",
  apiHealth: "healthy",
  healthOk: true,
  statusDetail: "Runtime healthy",
};
assert.equal(
  diagnosticsReportText({
    appVersion: "0.1.5",
    runtime: diagnosticsRuntime,
    activeAiSource: "Local: Gemma 4 E4B",
    selectedGame: "Fixture VN (renpy)",
    targetLanguage: "Thai",
    k4Running: true,
    k4JobId: "job_1",
    k4JobState: "translation_in_progress",
    k4Checkpoint: "120 of 400 units saved",
    k4LastError: "",
    lastError: "Runtime start failed",
  }),
  [
    "Kotone v0.1.5",
    "Runtime State: running",
    "Model State: loaded",
    "API Health: healthy",
    "Health OK: true",
    "Status Detail: Runtime healthy",
    "Active AI Source: Local: Gemma 4 E4B",
    "Selected Game: Fixture VN (renpy)",
    "Target Language: Thai",
    "K4 Running: true",
    "K4 Job: job_1 (translation_in_progress)",
    "K4 Checkpoint: 120 of 400 units saved",
    "K4 Last Error: None",
    "Last Error: Runtime start failed",
  ].join("\n"),
);
const emptyDiagnostics = diagnosticsReportText({ appVersion: null, runtime: diagnosticsRuntime });
assert.match(emptyDiagnostics, /^Kotone vunknown$/m);
assert.match(emptyDiagnostics, /^Selected Game: None$/m);
assert.match(emptyDiagnostics, /^K4 Running: false$/m);
assert.match(emptyDiagnostics, /^K4 Job: None$/m);
assert.match(
  diagnosticsReportText({ runtime: diagnosticsRuntime, k4JobId: "job_2", k4JobState: null }),
  /^K4 Job: job_2$/m,
);
assert.match(emptyDiagnostics, /^Last Error: None$/m);
assert.doesNotMatch(emptyDiagnostics, /Attached Game/);

assert.equal(
  k4GenerationProgressOutcome("running", "runtime_starting", "Starting the local AI..."),
  "runtime_notice",
);

// Error text: known codes become plain messages, other codes are removed.
assert.equal(errorMessageText("plain"), "plain");
assert.equal(errorMessageText(new Error("from error")), "from error");
assert.equal(errorMessageText({ code: "x", message: "from record" }), "from record");
assert.equal(
  stripInternalErrorCodes("K4 generation stopped after 3/9 units; checkpoint saved for resume [K4_GENERATION_STOPPED]"),
  "K4 generation stopped after 3/9 units; checkpoint saved for resume",
);
assert.equal(stripInternalErrorCodes("[TIMEOUT] The request took too long"), "The request took too long");
assert.equal(
  stripInternalErrorCodes("Batch output rejected [output_empty]: the reply was empty"),
  "Batch output rejected: the reply was empty",
);
assert.equal(stripInternalErrorCodes("Keep [sic] as written"), "Keep [sic] as written");
// Backend error codes the Control Center explains become plain text in the UI language; any
// other code is removed from the backend's own message.
assert.equal(
  userFacingErrorText("Cannot switch now [AI_SOURCE_LOCKED_DURING_TRANSLATION]"),
  t("error.aiSourceLocked"),
);
assert.equal(
  userFacingErrorText({ code: "unsupported_provider_state", message: "Locked [AI_SOURCE_LOCKED_DURING_TRANSLATION]" }),
  t("error.aiSourceLocked"),
);
assert.equal(
  userFacingErrorText(new Error("the model file is missing [K4_MODEL_RUNTIME_NOT_READY]")),
  t("error.aiCouldNotStart", { reason: "the model file is missing" }),
);
assert.equal(userFacingErrorText("[K4_MODEL_RUNTIME_NOT_READY]"), t("error.aiCouldNotStartNoDetail"));
assert.equal(
  userFacingErrorText("Local AI runtime stopped and could not be restarted after 2 attempts: engine missing [K4_RUNTIME_STOPPED]"),
  t("error.runtimeStopped"),
);
assert.equal(userFacingErrorText("Profile was changed elsewhere [PROFILE_STALE]"), t("error.profileStale"));
assert.equal(userFacingErrorText("[DISK_SPACE]"), t("error.noDetails"));
assert.equal(userFacingErrorText("Failed to launch saved game executable: access denied [GAME_LAUNCH_FAILED]"), t("error.gameCouldNotStart"));
assert.equal(userFacingErrorText("K4 project is not ready: needs a font plan [K4_GAME_NEEDS_THAI_FONT]"), t("error.gameNeedsThaiFont"));
assert.equal(userFacingErrorText("Cover worker failed [COVER_WORKER_FAILED]"), "Cover worker failed");
for (const [message, key] of [
  ["Game profile was not found [PROFILE_NOT_FOUND]", "error.profileNotFound"],
  ["A profile operation is already running for this profile [PROFILE_BUSY]", "error.profileBusy"],
  ["Game profile input is invalid [PROFILE_INPUT_INVALID]", "error.profileInputInvalid"],
  ["Profile database is busy [PROFILE_DB_BUSY]", "error.databaseBusy"],
  ["Profile database failed [PROFILE_DB_ERROR]", "error.database"],
  ["Pause this game's translation before removing it from the library [PROFILE_TRANSLATION_RUNNING]", "error.removeWhileTranslating"],
  ["Wait until Kotone finishes changing this game's files before removing it [PROFILE_INSTALL_RUNNING]", "error.removeWhileInstalling"],
  ["Kotone is changing this game's files. Try again when it finishes. [K4_INSTALL_RUNNING]", "error.installRunning"],
  ["Translation install worker failed [K4_INSTALL_WORKER]", "error.installWorker"],
  ["The character analysis finished but could not be saved: disk [CHARACTER_ANALYSIS_NOT_RECORDED]", "error.characterAnalysisNotRecorded"],
  ["Game setup facts could not be read: locked [GAME_SETUP_DB_ERROR]", "error.database"],
  ["The image is larger than 15 MB [COVER_FILE_TOO_LARGE]", "cover.errorTooLarge"],
  ["The cover image could not be saved [COVER_SAVE_FAILED]", "cover.errorSaveFailed"],
  ["A game profile for this installation already exists [PROFILE_DUPLICATE]", "error.gameAlreadyAdded"],
  ["Selected path cannot be read: not found [INVALID_PATH]", "error.gamePathUnreadable"],
  ["Selected file is not a supported Windows executable [UNSUPPORTED_PATH]", "error.gamePathNotGame"],
  ["Game analysis timed out [ANALYSIS_TIMEOUT]", "error.analysisTimeout"],
  // Start translation refusals the user can reach (generate_k4_static_patch_artifact).
  ["K4 project is not ready for static patch generation: no_supported_scripts [K4_PROJECT_NOT_READY]", "error.translationNotReady"],
  ["K4 project has no translation units [K4_UNITS_EMPTY]", "error.noTextToTranslate"],
  ["K4 translation job has no frozen units [K4_JOB_UNITS_EMPTY]", "error.noTextToTranslate"],
  ["A Kotone translation patch (job job_1) is still applied to this game. Remove it before translating again [K4_PATCH_STILL_APPLIED]", "error.patchStillInstalled"],
  ["The Kotone marker in this game folder could not be read, so it is unknown whether a patch is applied: bad json [K4_GAME_MARKER_UNREADABLE]", "install.result.markerUnreadable"],
  ["Translation client is not initialized; start the local AI runtime first [K4_CLIENT_NOT_READY]", "error.aiCouldNotStartNoDetail"],
  ["K4 generation worker failed [K4_GENERATION_WORKER]", "error.translationCouldNotStart"],
  ["K4 character analysis preflight failed: locked [K4_CHARACTER_PREFLIGHT]", "error.translationCouldNotStart"],
  ["Translation job already exists but could not be loaded [K4_JOB_DUPLICATE_LOAD_FAILED]", "error.translationCouldNotStart"],
]) {
  assert.deepEqual(knownErrorText(message), { key, params: {} }, message);
  assert.equal(userFacingErrorText(message), t(key), message);
}
// The admission refusal after the AI started names an internal step, so only the plain sentence shows.
assert.deepEqual(
  knownErrorText("K4 generation requires a loaded healthy local model: Local runtime health is not proven healthy for generation. [K4_MODEL_RUNTIME_NOT_READY]"),
  { key: "error.aiCouldNotStartNoDetail", params: {} },
);
// A translation batch that failed mid-run: its own known cause code comes first and decides; an
// unknown cause gives the plain "stopped because of a problem, lines kept, press Resume" text.
const interrupted = (cause) => `K4 generation stopped after 3/40 units; translated lines are saved for resume: ${cause} [K4_GENERATION_INTERRUPTED]`;
assert.deepEqual(knownErrorText(interrupted("socket closed")), { key: "error.translationInterrupted", params: {} });
assert.equal(userFacingErrorText(interrupted("socket closed")), t("error.translationInterrupted"));
assert.equal(userFacingErrorText(interrupted("disk full [DISK_FULL]")), t("error.translationInterrupted"), "an unknown cause code does not hide the interruption");
assert.equal(
  userFacingErrorText(interrupted("The local AI runtime stopped (connection refused); automatic restart failed: missing files [K4_RUNTIME_STOPPED]")),
  t("error.runtimeStopped"),
  "a known cause keeps its own plain text",
);
assert.equal(backendErrorCode(interrupted("socket closed")), "K4_GENERATION_INTERRUPTED");
assert.equal(isK4RuntimeStoppedError(interrupted("stopped [K4_RUNTIME_STOPPED]")), true);
// A message without a known code that names an internal step is replaced by a plain sentence.
assert.equal(userFacingErrorText("K4 generation stopped after 3/40 units; translated lines are saved for resume: socket closed"), t("error.stepFailed"));
assert.equal(userFacingErrorText("Backend K4 generation payload is invalid"), t("error.stepFailed"));
assert.equal(userFacingErrorText("The Kotone4 helper failed"), "The Kotone4 helper failed", "only the internal name as a word is replaced");
assert.equal(knownErrorText("plain failure"), null);
assert.equal(knownErrorText("Cover worker failed [COVER_WORKER_FAILED]"), null);
assert.deepEqual(knownErrorText("Some [OTHER_CODE] then [PROFILE_BUSY]"), { key: "error.profileBusy", params: {} }, "the first known code decides");
assert.equal(backendErrorCode("The image is larger than 15 MB [COVER_FILE_TOO_LARGE]"), "COVER_FILE_TOO_LARGE");
assert.equal(backendErrorCode(new Error("Game profile changed before this operation completed [PROFILE_STALE]")), "PROFILE_STALE");
assert.equal(backendErrorCode("plain failure"), null);
setUiLanguage("en");
assert.equal(userFacingErrorText("x [PROFILE_STALE]"), "This game was just changed. Try again.");
assert.equal(userFacingErrorText("no model [K4_MODEL_RUNTIME_NOT_READY]"), "The local AI could not start: no model");
assert.equal(userFacingErrorText("[DISK_SPACE]"), "Something went wrong, but no details were reported.");
setUiLanguage("th");

// The same errors as messages, kept as data so a language switch can show them again: a known
// code is its text key, plain backend text stays as it is.
assert.deepEqual(userFacingErrorMessage("x [PROFILE_STALE]"), { key: "error.profileStale", params: {} });
assert.deepEqual(userFacingErrorMessage("Cover worker failed [COVER_WORKER_FAILED]"), { text: "Cover worker failed" });
assert.deepEqual(userFacingErrorMessage("Backend K4 generation payload is invalid"), { key: "error.stepFailed", params: {} });
assert.deepEqual(userFacingErrorMessage("[DISK_SPACE]"), { key: "error.noDetails", params: {} });
assert.deepEqual(userFacingErrorMessage("no model [K4_MODEL_RUNTIME_NOT_READY]"), { key: "error.aiCouldNotStart", params: { reason: "no model" } });
for (const err of ["x [PROFILE_STALE]", "Game launch failed [GAME_LAUNCH_FAILED]", "[DISK_SPACE]", interrupted("socket closed")]) {
  assert.equal(messageText(userFacingErrorMessage(err)), userFacingErrorText(err), err);
}
// A message given as a placeholder value is put in the text in the current language.
const nested = { reason: userFacingErrorMessage("x [PROFILE_STALE]") };
assert.equal(t("game.removeError", nested), t("game.removeError", { reason: t("error.profileStale") }));
assert.equal(t("game.removeError", { reason: { text: "disk is full" } }), t("game.removeError", { reason: "disk is full" }));
setUiLanguage("en");
assert.equal(t("game.removeError", JSON.parse(JSON.stringify(nested))), t("game.removeError", { reason: "This game was just changed. Try again." }), "a stored message is translated again after a language switch");
setUiLanguage("th");

// A translation that stopped on a failure, seen only through its "stopped" progress event (a
// window that reattached gets no rejection): a known cause keeps its text, anything else is the
// plain interruption text, never the backend's raw cause.
assert.deepEqual(interruptedTranslationError("error sending request for url (http://127.0.0.1:8080/v1/chat/completions): connection closed"), { key: "error.translationInterrupted", params: {} });
assert.deepEqual(interruptedTranslationError("Failed to lock translation client [K4_CLIENT_LOCK]"), { key: "error.translationInterrupted", params: {} });
assert.deepEqual(interruptedTranslationError("refused [K4_CLIENT_NOT_READY]"), { key: "error.aiCouldNotStartNoDetail", params: {} });
assert.deepEqual(interruptedTranslationError(""), { key: "error.translationInterrupted", params: {} }, "a failure without a cause is still a failure");
assert.equal(isAiSourceLockedError("refused [AI_SOURCE_LOCKED_DURING_TRANSLATION]"), true);
assert.equal(isAiSourceLockedError({ message: "Model selection failed" }), false);

// Start Translation needs an installed model; a stopped runtime is started by the backend.
assert.equal(k4ModelStartBlocker(normalizeK4StaticPipelineStatus(k4Status).model_runtime_gate), null);
assert.equal(
  k4ModelStartBlocker({
    ...k4Status.model_runtime_gate,
    runtime_status: { ...runtimeStatus, installed_state: "not_installed" },
  }),
  t("error.aiNotInstalled"),
);
assert.equal(k4ModelStartBlocker(null), t("error.aiStatusUnknown"));
assert.equal(k4ModelStartBlocker({ status: "model_ready" }), t("error.aiStatusUnknown"));

// Paths shown to users drop the Windows verbatim prefix.
assert.equal(userFacingPath(String.raw`\\?\C:\Games\Alpha`), String.raw`C:\Games\Alpha`);
assert.equal(userFacingPath(String.raw`\\?\UNC\server\share\Alpha`), String.raw`\\server\share\Alpha`);
assert.equal(userFacingPath(String.raw`C:\Games\Alpha`), String.raw`C:\Games\Alpha`);
assert.equal(userFacingPath(String.raw`\\server\share`), String.raw`\\server\share`);
assert.equal(userFacingPath(null), "");

// Every per-game run field starts empty, and each reset gets its own objects.
const firstRunState = freshK4GameRunState();
const secondRunState = freshK4GameRunState();
assert.deepEqual(
  {
    lastError: firstRunState.runState.lastError,
    lastCommand: firstRunState.runState.lastCommand,
    countsPreview: firstRunState.runState.countsPreview,
    progressJobId: firstRunState.runState.progressJobId,
    liveJobId: firstRunState.runState.liveJobId,
    log: firstRunState.runState.log,
  },
  {
    lastError: "",
    lastCommand: null,
    countsPreview: null,
    progressJobId: "",
    liveJobId: "",
    log: ["Waiting for a saved game profile and local model gate."],
  },
);
assert.deepEqual(
  {
    activeJob: firstRunState.activeJob,
    artifactReady: firstRunState.artifactReady,
    lastBuildResult: firstRunState.lastBuildResult,
    lastGenerationResult: firstRunState.lastGenerationResult,
    lastOperationResult: firstRunState.lastOperationResult,
    operationInFlight: firstRunState.operationInFlight,
    gameLaunchInFlight: firstRunState.gameLaunchInFlight,
  },
  {
    activeJob: null,
    artifactReady: false,
    lastBuildResult: null,
    lastGenerationResult: null,
    lastOperationResult: null,
    operationInFlight: false,
    gameLaunchInFlight: false,
  },
);
firstRunState.runState.log.push("game A entry");
assert.equal(secondRunState.runState.log.length, 1);
assert.notEqual(firstRunState.runState, secondRunState.runState);

// Reattach payload.
assert.equal(normalizeActiveK4Generation(null), null);
assert.equal(normalizeActiveK4Generation(undefined), null);
assert.deepEqual(
  normalizeActiveK4Generation({
    profile_id: "gp_test",
    job_id: "job_1",
    game_name: "Fixture VN",
    completed: 40,
    total: 120,
    status: "running",
  }),
  { profile_id: "gp_test", job_id: "job_1", game_name: "Fixture VN", completed: 40, total: 120, status: "running" },
);
assert.throws(() => normalizeActiveK4Generation({ profile_id: "gp_test" }), /active_k4_generation\.job_id/);
assert.throws(() => normalizeActiveK4Generation("running"), /not an object/);
// A translation is listed while its local AI starts, before its game is scanned and a job exists.
assert.deepEqual(
  normalizeActiveK4Generation({ profile_id: "gp_test", job_id: "", game_name: "Fixture VN", completed: 0, total: 0, status: "starting" }),
  { profile_id: "gp_test", job_id: "", game_name: "Fixture VN", completed: 0, total: 0, status: "starting" },
);
assert.throws(
  () => normalizeActiveK4Generation({ profile_id: "gp_test", job_id: "", game_name: "Fixture VN", completed: 0, total: 0, status: "running" }),
  /active_k4_generation\.job_id/,
  "only a starting run may lack its job",
);
assert.equal(firstRunState.runState.phase, "", "no run phase before a run");

// App settings.
const savedAppSettings = {
  close_to_tray: true,
  keep_awake_during_translation: false,
  developer_mode: false,
  ui_language: "th",
  theme: "system",
};
assert.deepEqual(normalizeAppSettings(savedAppSettings), savedAppSettings);
assert.throws(() => normalizeAppSettings({ ...savedAppSettings, close_to_tray: "yes" }), /close_to_tray/);
assert.throws(() => normalizeAppSettings({ ...savedAppSettings, developer_mode: undefined }), /developer_mode/);
assert.throws(() => normalizeAppSettings({ ...savedAppSettings, ui_language: "jp" }), /ui_language/);
assert.throws(() => normalizeAppSettings({ ...savedAppSettings, theme: "sepia" }), /theme/);
assert.throws(() => normalizeAppSettings(null), /not an object/);
assert.deepEqual(appSettingsUpdate("close_to_tray", false), { closeToTray: false });
assert.deepEqual(appSettingsUpdate("keep_awake_during_translation", 1), { keepAwakeDuringTranslation: true });
assert.deepEqual(appSettingsUpdate("developer_mode", true), { developerMode: true });
assert.deepEqual(appSettingsUpdate("ui_language", "en"), { uiLanguage: "en" });
assert.deepEqual(appSettingsUpdate("theme", "light"), { theme: "light" });
assert.throws(() => appSettingsUpdate("theme", "sepia"), /Unsupported value for theme/);
assert.throws(() => appSettingsUpdate("ui_language", ""), /Unsupported value for ui_language/);
assert.throws(() => appSettingsUpdate("start_minimized", true), /Unknown app setting/);

// Manual correction result text, in English and then in the default Thai.
setUiLanguage("en");
assert.deepEqual(
  manualCorrectionResultText({ stored: true, updated_units: 3, rejected: [] }),
  { saved: true, message: "Saved. Updated 3 lines in the current translation.", rejectedMessage: "" },
);
assert.equal(
  manualCorrectionResultText({ stored: true, updated_units: 1, rejected: [] }).message,
  "Saved. Updated 1 line in the current translation.",
);
assert.equal(
  manualCorrectionResultText({ stored: true, updated_units: 2, rejected: [] }, { patchApplied: true }).message,
  "Saved. Updated 2 lines in the current translation. The game still has the previous translation installed. Press Update translation to include this correction.",
);
assert.equal(
  manualCorrectionResultText({ stored: true, updated_units: 0, rejected: [] }, { patchApplied: true }).message,
  "Saved. Updated 0 lines in the current translation.",
  "a correction that changed no line has nothing to rebuild",
);
assert.equal(
  manualCorrectionResultText({
    stored: true,
    updated_units: 0,
    rejected: [
      { unit_id: "u1", reason: "Game codes in the line were changed." },
      { unit_id: "u2", reason: "Game codes in the line were changed." },
      { unit_id: "u3", reason: "The correction is not Thai." },
    ],
  }).rejectedMessage,
  "Not applied to 3 lines: Game codes in the line were changed.; The correction is not Thai.",
);
assert.deepEqual(
  manualCorrectionResultText({ stored: false, updated_units: 0, rejected: [] }),
  { saved: false, message: "The correction was not saved.", rejectedMessage: "" },
);
assert.throws(() => manualCorrectionResultText({ stored: true, updated_units: 1 }), /manual correction payload/);
assert.throws(
  () => manualCorrectionResultText({ stored: true, updated_units: 1, rejected: [{ unit_id: "u1" }] }),
  /rejected\.reason/,
);
setUiLanguage("th");
assert.equal(
  manualCorrectionResultText({ stored: true, updated_units: 2, rejected: [] }, { patchApplied: true }).message,
  `${t("correction.saved", { count: 2 })} ${t("correction.updateToInclude")}`,
);
assert.match(t("correction.updateToInclude"), new RegExp(t("gameCard.action.update")), "the note names the Update translation button");

// Clear cache result as a text key with its count, in the default Thai and in English.
const cleared = (count) => clearCacheResultText({ removed_rows: count });
assert.deepEqual(cleared(42), { key: "settings.clearCacheResult", params: { count: 42 } });
assert.equal(t(cleared(42).key, cleared(42).params), "ลบข้อความเก่าแล้ว 42 รายการ");
setUiLanguage("en");
assert.equal(t(cleared(42).key, cleared(42).params), "Removed 42 old entries.");
assert.equal(t(cleared(1).key, cleared(1).params), "Removed 1 old entry.");
assert.equal(t(cleared(0).key, cleared(0).params), "Removed 0 old entries.");
setUiLanguage("th");
assert.throws(() => clearCacheResultText({ removed_rows: -1 }), /removed_rows/);

// UI text: both languages hold the same keys, placeholders and plural forms.
assert.deepEqual(translationKeys("en"), translationKeys("th"));
for (const language of SUPPORTED_UI_LANGUAGES) {
  setUiLanguage(language);
  for (const key of translationKeys(language)) {
    assert.notEqual(t(key, { count: 2, reason: "x", version: "1" }), key, `${language}: ${key} has text`);
  }
}
setUiLanguage("th");
assert.equal(t("sidebar.miniModeError", { reason: "ไม่มีถาด" }), "ซ่อนหน้าต่างไม่ได้: ไม่มีถาด");
assert.throws(() => setUiLanguage("jp"), /Unsupported UI language/);

// Saved cloud keys are kept when the check fails or cannot decide.
assert.equal(savedCloudKeyKeptText({ auth_status: "passed" }), null);
assert.equal(savedCloudKeyKeptText({ auth_status: "rate_limited" }), null);
assert.deepEqual(
  savedCloudKeyKeptText({ auth_status: "unverified", sanitized_error_message: "HTTP 404 from the provider" }),
  { key: "developer.cloud.keyKept", params: { reason: "HTTP 404 from the provider" } },
);
assert.deepEqual(
  savedCloudKeyKeptText({ auth_status: "failed", sanitized_error_message: null }),
  { key: "developer.cloud.keyKept", params: { reason: "failed" } },
);
setUiLanguage("en");
assert.equal(
  t("developer.cloud.keyKept", { reason: "HTTP 404 from the provider" }),
  "Saved key could not be verified (HTTP 404 from the provider). It was kept; replace it if it is wrong.",
);
setUiLanguage("th");

// Character Skip moves to the next character without changing data.
assert.deepEqual(characterSkipTarget(0, 12, 5), { index: 1, page: 1 });
assert.deepEqual(characterSkipTarget(4, 12, 5), { index: 5, page: 2 });
assert.deepEqual(characterSkipTarget(10, 12, 5), { index: 11, page: 3 });
assert.equal(characterSkipTarget(11, 12, 5), null);

console.log("control-center profile validation tests passed");
