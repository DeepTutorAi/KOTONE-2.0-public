import { SUPPORTED_UI_LANGUAGES, messageText, t, uiLanguage } from "./i18n.js";

export function isRecord(value) {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

export function requireString(value, fieldName) {
  if (typeof value !== "string" || !value.trim()) {
    throw new Error(`Backend profile payload missing ${fieldName}`);
  }
  return value;
}

export function optionalString(value) {
  return typeof value === "string" && value.trim() ? value : null;
}

export function normalizeGameProfile(value) {
  if (!isRecord(value)) throw new Error("Backend profile payload is not an object");
  const revision = Number(value.revision);
  if (!Number.isInteger(revision) || revision < 0) {
    throw new Error("Backend profile payload has invalid revision");
  }
  return {
    profile_id: requireString(value.profile_id, "profile_id"),
    display_name: requireString(value.display_name, "display_name"),
    canonical_installation_path: requireString(value.canonical_installation_path, "canonical_installation_path"),
    canonical_executable_path: optionalString(value.canonical_executable_path),
    executable_filename: optionalString(value.executable_filename),
    engine: requireString(value.engine, "engine"),
    safety_classification: requireString(value.safety_classification, "safety_classification"),
    capability_static_patch: requireString(value.capability_static_patch, "capability_static_patch"),
    capability_game_bridge: requireString(value.capability_game_bridge, "capability_game_bridge"),
    capability_overlay: requireString(value.capability_overlay, "capability_overlay"),
    preferred_delivery_mode: requireString(value.preferred_delivery_mode, "preferred_delivery_mode"),
    installation_status: requireString(value.installation_status, "installation_status"),
    source_language_override: optionalString(value.source_language_override),
    // Kept so a rename can send it back; update_game_profile clears a field it is not sent.
    user_notes: optionalString(value.user_notes),
    last_seen_at: optionalString(value.last_seen_at),
    revision,
    warnings: Array.isArray(value.warnings) ? value.warnings.filter((item) => typeof item === "string") : [],
  };
}

export function normalizeProfileMutation(value) {
  if (!isRecord(value)) throw new Error("Backend mutation payload is not an object");
  return {
    profile: normalizeGameProfile(value.profile),
    settings: isRecord(value.settings) ? value.settings : {},
    match_result: isRecord(value.match_result) ? value.match_result : null,
  };
}

export function normalizeProfileList(value) {
  if (!Array.isArray(value)) throw new Error("Backend profile list is not an array");
  return value.map(normalizeGameProfile);
}

export function normalizeCharacterMetadata(value) {
  if (!isRecord(value)) throw new Error("Backend character metadata payload is not an object");
  return {
    profile_id: requireString(value.profile_id, "character.profile_id"),
    speaker_name: requireString(value.speaker_name, "character.speaker_name"),
    display_name_th: optionalString(value.display_name_th),
    gender: requireString(value.gender, "character.gender"),
    honorific_usage: optionalString(value.honorific_usage),
    first_seen_source: optionalString(value.first_seen_source),
    first_seen_line: optionalNumber(value.first_seen_line, "character.first_seen_line"),
    bio_th: optionalString(value.bio_th),
    personality_th: optionalString(value.personality_th),
    analysis_confidence: optionalString(value.analysis_confidence) || "unknown",
    analysis_source: optionalString(value.analysis_source) || "parser_auto",
    evidence_count: optionalNumber(value.evidence_count, "character.evidence_count") || 0,
    extract_source: requireString(value.extract_source, "character.extract_source"),
    user_verified: requireBoolean(value.user_verified, "character.user_verified"),
    created_at: requireString(value.created_at, "character.created_at"),
    updated_at: requireString(value.updated_at, "character.updated_at"),
  };
}

export function normalizeCharacterMetadataList(value) {
  if (!Array.isArray(value)) throw new Error("Backend character metadata list is not an array");
  return value.map(normalizeCharacterMetadata);
}

export function normalizeCloudProviderKeyTestResult(value) {
  if (!isRecord(value)) throw new Error("Backend cloud provider key-test payload is not an object");
  const latencyMs = requireNumber(value.latency_ms, "cloud_key_test.latency_ms");
  return {
    provider_kind: requireString(value.provider_kind, "cloud_key_test.provider_kind"),
    auth_status: requireString(value.auth_status, "cloud_key_test.auth_status"),
    reachable: requireBoolean(value.reachable, "cloud_key_test.reachable"),
    tested_endpoint_or_model: requireString(
      value.tested_endpoint_or_model,
      "cloud_key_test.tested_endpoint_or_model",
    ),
    latency_ms: latencyMs,
    usage_summary: optionalString(value.usage_summary),
    sanitized_error_code: optionalString(value.sanitized_error_code),
    sanitized_error_message: optionalString(value.sanitized_error_message),
    key_fingerprint: requireString(value.key_fingerprint, "cloud_key_test.key_fingerprint"),
    available_model_ids: normalizeStringList(
      value.available_model_ids,
      "cloud_key_test.available_model_ids",
    ),
  };
}

export function normalizeConfiguredCloudProviderStatus(value) {
  if (!isRecord(value)) throw new Error("Backend configured-provider payload is not an object");
  return {
    provider_kind: requireString(value.provider_kind, "configured_provider.provider_kind"),
    configured: requireBoolean(value.configured, "configured_provider.configured"),
    key_fingerprint: optionalString(value.key_fingerprint),
  };
}

export function normalizeConfiguredCloudProviderList(value) {
  if (!Array.isArray(value)) throw new Error("Backend configured-provider list is not an array");
  return value.map(normalizeConfiguredCloudProviderStatus);
}

export function normalizeCloudChatTestResult(value) {
  if (!isRecord(value)) throw new Error("Backend cloud chat-test payload is not an object");
  return {
    provider_kind: requireString(value.provider_kind, "cloud_chat_test.provider_kind"),
    model_id: requireString(value.model_id, "cloud_chat_test.model_id"),
    response_text: requireString(value.response_text, "cloud_chat_test.response_text"),
    latency_ms: requireNumber(value.latency_ms, "cloud_chat_test.latency_ms"),
    key_fingerprint: requireString(value.key_fingerprint, "cloud_chat_test.key_fingerprint"),
  };
}


function requireNumber(value, fieldName) {
  const number = Number(value);
  if (!Number.isFinite(number) || number < 0) {
    throw new Error(`Backend K4 status payload has invalid ${fieldName}`);
  }
  return number;
}

function optionalNumber(value, fieldName) {
  if (value == null) return null;
  return requireNumber(value, fieldName);
}

export function requireBoolean(value, fieldName) {
  if (typeof value !== "boolean") {
    throw new Error(`Backend K4 status payload has invalid ${fieldName}`);
  }
  return value;
}

function optionalBoolean(value, fieldName, fallback = false) {
  if (value == null) return fallback;
  return requireBoolean(value, fieldName);
}

function normalizeStringList(value, fieldName) {
  if (!Array.isArray(value)) {
    throw new Error(`Backend K4 status payload has invalid ${fieldName}`);
  }
  return value.map((item) => requireString(item, fieldName));
}

function normalizeModelLimitation(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid model limitation");
  const kind = requireString(value.kind, "model_runtime_gate.limitations.kind");
  if (kind === "target_language_not_supported") {
    return { kind, language: requireString(value.language, "model_runtime_gate.limitations.language") };
  }
  if (kind === "context_window_too_small") {
    return {
      kind,
      actual: requireNumber(value.actual, "model_runtime_gate.limitations.actual"),
      recommended: requireNumber(value.recommended, "model_runtime_gate.limitations.recommended"),
    };
  }
  if (kind === "high_resource_requirement") {
    return {
      kind,
      ram_estimate_mb: requireNumber(value.ram_estimate_mb, "model_runtime_gate.limitations.ram_estimate_mb"),
    };
  }
  return { kind };
}

function normalizeActiveModelFallbackReason(value) {
  if (value == null) return null;
  if (!isRecord(value)) {
    throw new Error("Backend K4 status payload has invalid active model fallback reason");
  }
  const kind = requireString(value.kind, "active_model.fallback_reason.kind");
  if (
    kind === "persisted_model_unknown"
    || kind === "persisted_manifest_not_verified"
    || kind === "persisted_provider_unsupported"
  ) {
    return {
      kind,
      persisted_model_id: requireString(
        value.persisted_model_id,
        "active_model.fallback_reason.persisted_model_id",
      ),
    };
  }
  return { kind };
}

function normalizeActiveModelSelection(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid active model");
  return {
    model_id: requireString(value.model_id, "active_model.model_id"),
    display_name: requireString(value.display_name, "active_model.display_name"),
    provider_id: requireString(value.provider_id, "active_model.provider_id"),
    provider_kind: requireString(value.provider_kind, "active_model.provider_kind"),
    source: requireString(value.source, "active_model.source"),
    fallback_reason: normalizeActiveModelFallbackReason(value.fallback_reason),
  };
}

function normalizeModelRuntimeDiagnostics(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid runtime diagnostics");
  return {
    installation_state: requireString(value.installation_state, "runtime_status.diagnostics.installation_state"),
    active_model_verified_for_provider: requireBoolean(
      value.active_model_verified_for_provider,
      "runtime_status.diagnostics.active_model_verified_for_provider",
    ),
    owned_server_running: requireBoolean(value.owned_server_running, "runtime_status.diagnostics.owned_server_running"),
    owned_server_identity_present: requireBoolean(
      value.owned_server_identity_present,
      "runtime_status.diagnostics.owned_server_identity_present",
    ),
    owned_server_model_matches_active: requireBoolean(
      value.owned_server_model_matches_active,
      "runtime_status.diagnostics.owned_server_model_matches_active",
    ),
    health_probe_attempted: requireBoolean(value.health_probe_attempted, "runtime_status.diagnostics.health_probe_attempted"),
  };
}

function normalizeModelRuntimeStatus(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid runtime_status");
  return {
    active_model: normalizeActiveModelSelection(value.active_model),
    provider_id: requireString(value.provider_id, "runtime_status.provider_id"),
    provider_kind: requireString(value.provider_kind, "runtime_status.provider_kind"),
    installed_state: requireString(value.installed_state, "runtime_status.installed_state"),
    active_state: requireString(value.active_state, "runtime_status.active_state"),
    loaded_state: requireString(value.loaded_state, "runtime_status.loaded_state"),
    running_state: requireString(value.running_state, "runtime_status.running_state"),
    health_state: requireString(value.health_state, "runtime_status.health_state"),
    provider_state: requireString(value.provider_state, "runtime_status.provider_state"),
    status_detail: requireString(value.status_detail, "runtime_status.status_detail"),
    diagnostics: normalizeModelRuntimeDiagnostics(value.diagnostics),
    compute_backend: normalizeComputeBackend(value.compute_backend),
  };
}

const COMPUTE_BACKEND_KINDS = ["gpu", "cpu"];

// An unrecognized kind stays "unknown" so it is never presented as GPU acceleration.
export function normalizeComputeBackend(value) {
  if (!isRecord(value)) return null;
  return {
    kind: COMPUTE_BACKEND_KINDS.includes(value.kind) ? value.kind : "unknown",
    device_name: optionalString(value.device_name),
    fallback_reason: optionalString(value.fallback_reason),
  };
}

export function computeBackendLabel(computeBackend) {
  if (!isRecord(computeBackend)) return "";
  if (computeBackend.kind === "gpu") {
    return computeBackend.device_name ? `GPU: ${computeBackend.device_name}` : "GPU";
  }
  if (computeBackend.kind === "cpu") {
    return computeBackend.fallback_reason
      ? `CPU (GPU unavailable: ${computeBackend.fallback_reason})`
      : "CPU";
  }
  return "Compute: unknown";
}

export function withComputeBackendLabel(text, computeBackend) {
  const backend = computeBackendLabel(computeBackend);
  return backend ? `${text} · ${backend}` : text;
}

function normalizeGenerationAdmissionStatus(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid generation_admission");
  return {
    decision: requireString(value.decision, "generation_admission.decision"),
    admitted: requireBoolean(value.admitted, "generation_admission.admitted"),
    active_model: normalizeActiveModelSelection(value.active_model),
    provider_id: requireString(value.provider_id, "generation_admission.provider_id"),
    provider_kind: requireString(value.provider_kind, "generation_admission.provider_kind"),
    loaded_state: requireString(value.loaded_state, "generation_admission.loaded_state"),
    running_state: requireString(value.running_state, "generation_admission.running_state"),
    health_state: requireString(value.health_state, "generation_admission.health_state"),
    provider_state: requireString(value.provider_state, "generation_admission.provider_state"),
    generation_in_flight: requireBoolean(value.generation_in_flight, "generation_admission.generation_in_flight"),
    status_detail: requireString(value.status_detail, "generation_admission.status_detail"),
  };
}

function normalizeK4ModelGateReason(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid model gate reason");
  return {
    code: requireString(value.code, "model_runtime_gate.reasons.code"),
    severity: requireString(value.severity, "model_runtime_gate.reasons.severity"),
    message: requireString(value.message, "model_runtime_gate.reasons.message"),
  };
}

function normalizeK4ModelRuntimeGate(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid model_runtime_gate");
  return {
    status: requireString(value.status, "model_runtime_gate.status"),
    target_language: requireString(value.target_language, "model_runtime_gate.target_language"),
    active_model: normalizeActiveModelSelection(value.active_model),
    runtime_status: normalizeModelRuntimeStatus(value.runtime_status),
    generation_admission: normalizeGenerationAdmissionStatus(value.generation_admission),
    supported_target_languages: normalizeStringList(
      value.supported_target_languages,
      "model_runtime_gate.supported_target_languages",
    ),
    context_window_tokens: requireNumber(value.context_window_tokens, "model_runtime_gate.context_window_tokens"),
    min_recommended_context_for_vn: requireNumber(
      value.min_recommended_context_for_vn,
      "model_runtime_gate.min_recommended_context_for_vn",
    ),
    limitations: Array.isArray(value.limitations) ? value.limitations.map(normalizeModelLimitation) : [],
    reasons: Array.isArray(value.reasons) ? value.reasons.map(normalizeK4ModelGateReason) : [],
  };
}

function normalizeK4Stage(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid stage");
  return {
    id: requireString(value.id, "stages.id"),
    label: requireString(value.label, "stages.label"),
    status: requireString(value.status, "stages.status"),
    evidence: requireString(value.evidence, "stages.evidence"),
  };
}

function normalizeK4Operation(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid operation");
  const operation = requireString(value.operation, "operations.operation");
  return {
    operation,
    label: requireString(value.label, "operations.label"),
    backend_status: requireString(value.backend_status, "operations.backend_status"),
    available_for_real_game: requireBoolean(value.available_for_real_game, "operations.available_for_real_game"),
    ui_action: requireString(value.ui_action, "operations.ui_action"),
    blocker_code: requireString(value.blocker_code, "operations.blocker_code"),
    command_name: optionalString(value.command_name) || (operation === "build" ? "build_static_patch_artifact" : "run_static_patch_operation"),
    command_available: optionalBoolean(value.command_available, "operations.command_available"),
    requires_confirmation: optionalBoolean(
      value.requires_confirmation,
      "operations.requires_confirmation",
      operation === "apply" || operation === "remove",
    ),
    disabled_reason: optionalString(value.disabled_reason),
  };
}

function normalizeK4Blocker(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload has invalid blocker");
  return {
    code: requireString(value.code, "blockers.code"),
    message: requireString(value.message, "blockers.message"),
  };
}

/** The AIs that can translate whole games (cache.rs TranslationEngine), in the order they are offered. */
export const TRANSLATION_ENGINES = Object.freeze(["local", "gemini", "colab"]);

/**
 * The chosen AI from get_k4_static_pipeline_status as { engine, geminiKey, geminiKeyError,
 * geminiModel }, or null when the backend did not send one. `geminiKey` is the saved key, masked.
 */
export function normalizeTranslationEngine(value) {
  if (!isRecord(value) || !TRANSLATION_ENGINES.includes(value.engine)) return null;
  return {
    engine: value.engine,
    geminiKey: optionalString(value.gemini_key),
    geminiKeyError: optionalString(value.gemini_key_error),
    geminiModel: optionalString(value.gemini_model) || "Gemini",
  };
}

export function normalizeK4StaticPipelineStatus(value) {
  if (!isRecord(value)) throw new Error("Backend K4 status payload is not an object");
  return {
    overall_status: requireString(value.overall_status, "overall_status"),
    backend_status: requireString(value.backend_status, "backend_status"),
    real_ai_model_runtime: requireString(value.real_ai_model_runtime, "real_ai_model_runtime"),
    real_game_e2e: requireString(value.real_game_e2e, "real_game_e2e"),
    real_game_write: requireString(value.real_game_write, "real_game_write"),
    model_runtime_gate: normalizeK4ModelRuntimeGate(value.model_runtime_gate),
    stages: Array.isArray(value.stages) ? value.stages.map(normalizeK4Stage) : [],
    operations: Array.isArray(value.operations) ? value.operations.map(normalizeK4Operation) : [],
    blockers: Array.isArray(value.blockers) ? value.blockers.map(normalizeK4Blocker) : [],
    translation_engine: normalizeTranslationEngine(value.translation_engine),
  };
}

function normalizeTranslationJobSummary(value) {
  if (!isRecord(value)) throw new Error("Backend static patch result payload has invalid job");
  return {
    ...value,
    job_id: requireString(value.job_id, "job.job_id"),
    profile_id: requireString(value.profile_id, "job.profile_id"),
    job_state: requireString(value.job_state, "job.job_state"),
    patch_build_state: requireString(value.patch_build_state, "job.patch_build_state"),
  };
}

function normalizeTranslationJob(value) {
  if (!isRecord(value)) throw new Error("Backend translation job payload is invalid");
  return {
    ...value,
    job_id: requireString(value.job_id, "job.job_id"),
    profile_id: requireString(value.profile_id, "job.profile_id"),
    job_state: requireString(value.job_state, "job.job_state"),
    patch_build_state: requireString(value.patch_build_state, "job.patch_build_state"),
  };
}

export function normalizeTranslationJobList(value) {
  if (!Array.isArray(value)) throw new Error("Backend translation job list payload is invalid");
  return value.map(normalizeTranslationJob);
}

export function normalizeK4JobProgressSummary(value) {
  if (!isRecord(value)) throw new Error("Backend K4 job progress payload is invalid");
  return {
    job_id: requireString(value.job_id, "job_progress.job_id"),
    total: Math.max(0, Number(value.total_unit_count || 0)),
    // Lines with any saved result, translated or not.
    attempted: Math.max(0, Number(value.attempted_unit_count ?? value.completed_unit_count ?? 0)),
    completed: Math.max(0, Number(value.completed_unit_count || 0)),
    accepted: Math.max(0, Number(value.accepted_unit_count || 0)),
    failed: Math.max(0, Number(value.failed_unit_count || 0)),
    review: Math.max(0, Number(value.review_unit_count || 0)),
  };
}

function normalizeTranslationJobBlocker(value) {
  if (!isRecord(value)) throw new Error("Backend static patch result payload has invalid blocker");
  return {
    code: requireString(value.code, "blockers.code"),
    reason: requireString(value.reason, "blockers.reason"),
  };
}

function normalizeStaticPatchPlannedPath(value) {
  if (!isRecord(value)) throw new Error("Backend static patch result payload has invalid planned path");
  return {
    relative_path: requireString(value.relative_path, "planned_paths.relative_path"),
    artifact_path: optionalString(value.artifact_path),
    destination_path: requireString(value.destination_path, "planned_paths.destination_path"),
    action: requireString(value.action, "planned_paths.action"),
  };
}

function normalizeStaticPatchHashCheck(value) {
  if (!isRecord(value)) throw new Error("Backend static patch result payload has invalid hash check");
  return {
    relative_path: requireString(value.relative_path, "hashes_checked.relative_path"),
    target: requireString(value.target, "hashes_checked.target"),
    expected_sha256: requireString(value.expected_sha256, "hashes_checked.expected_sha256"),
    actual_sha256: optionalString(value.actual_sha256),
    matched: requireBoolean(value.matched, "hashes_checked.matched"),
  };
}

export function normalizeK4StaticPatchArtifactBuildResult(value) {
  if (!isRecord(value)) throw new Error("Backend static patch build payload is not an object");
  return {
    job: normalizeTranslationJobSummary(value.job),
    can_build: requireBoolean(value.can_build, "can_build"),
    blockers: Array.isArray(value.blockers) ? value.blockers.map(normalizeTranslationJobBlocker) : [],
    artifact: isRecord(value.artifact) ? value.artifact : null,
  };
}

export function normalizeK4StaticPatchArtifactStatus(value) {
  if (!isRecord(value)) throw new Error("Backend static patch artifact status payload is not an object");
  return {
    job: normalizeTranslationJobSummary(value.job),
    artifact_ready: requireBoolean(value.artifact_ready, "artifact_ready"),
    artifact_root: requireString(value.artifact_root, "artifact_root"),
    manifest_path: requireString(value.manifest_path, "manifest_path"),
    manifest: isRecord(value.manifest) ? value.manifest : null,
    blockers: Array.isArray(value.blockers) ? value.blockers.map(normalizeTranslationJobBlocker) : [],
  };
}

export function normalizeK4StaticPatchOperationResult(value) {
  if (!isRecord(value)) throw new Error("Backend static patch operation payload is not an object");
  return {
    job: normalizeTranslationJobSummary(value.job),
    operation: requireString(value.operation, "operation"),
    status: requireString(value.status, "status"),
    blockers: Array.isArray(value.blockers) ? value.blockers.map(normalizeTranslationJobBlocker) : [],
    planned_paths: Array.isArray(value.planned_paths) ? value.planned_paths.map(normalizeStaticPatchPlannedPath) : [],
    hashes_checked: Array.isArray(value.hashes_checked) ? value.hashes_checked.map(normalizeStaticPatchHashCheck) : [],
    manifest: isRecord(value.manifest) ? value.manifest : null,
    game_marker: isRecord(value.game_marker) ? value.game_marker : null,
  };
}

export function normalizeGameProfilePatchMarkerStatus(value) {
  if (!isRecord(value)) throw new Error("Backend patch marker status payload is not an object");
  return {
    profile_id: requireString(value.profile_id, "profile_id"),
    marker_path: requireString(value.marker_path, "marker_path"),
    state: requireString(value.state, "state"),
    blockers: Array.isArray(value.blockers) ? value.blockers.map(normalizeTranslationJobBlocker) : [],
    marker: isRecord(value.marker) ? value.marker : null,
  };
}

export function k4CanPlayFromMarkerStatus(value, context = {}) {
  if (!isRecord(value) || value.state !== "current" || !isRecord(value.marker)) return false;
  const marker = value.marker;
  if (!["applied", "verified"].includes(String(marker.operation_status || ""))) return false;
  const expected = isRecord(context) ? context : {};
  const targetLanguage = optionalString(expected.targetLanguage);
  if (targetLanguage && marker.target_language !== targetLanguage) return false;
  const jobId = optionalString(expected.jobId);
  if (jobId && marker.job_id !== jobId) return false;
  return true;
}

export function mergePatchMarkerStatuses(
  previous,
  entries,
  latestRequestByProfileId,
  { prune = false, libraryProfileIds = [] } = {},
) {
  const next = new Map(previous);
  for (const { profileId, seq, status } of entries) {
    if (latestRequestByProfileId.get(profileId) === seq) next.set(profileId, status);
  }
  if (prune) {
    const keep = new Set(libraryProfileIds);
    for (const profileId of next.keys()) {
      if (!keep.has(profileId)) next.delete(profileId);
    }
  }
  return next;
}

export function k4ArtifactStatusOutcome(status, lastBuildResult) {
  const blockers = Array.isArray(status.blockers) ? status.blockers : [];
  if (status.artifact_ready && status.manifest) {
    return {
      artifactReady: true,
      lastBuildResult: {
        job: status.job,
        can_build: true,
        blockers,
        artifact: {
          artifact_id: status.manifest.artifact_id,
          output_root: status.artifact_root,
          manifest_path: status.manifest_path,
          manifest: status.manifest,
        },
      },
    };
  }
  if (blockers.length === 1 && blockers[0].code === "artifact_manifest_missing") {
    // Keep a same-job blocked build result so its real blocker reason stays visible. A kept
    // artifact claim would describe files that no longer exist, so that case shows "Not built".
    const keepLastBuild = isRecord(lastBuildResult)
      && lastBuildResult.job?.job_id === status.job.job_id
      && !lastBuildResult.artifact;
    return { artifactReady: false, lastBuildResult: keepLastBuild ? lastBuildResult : null };
  }
  return {
    artifactReady: false,
    lastBuildResult: { job: status.job, can_build: false, blockers, artifact: null },
  };
}

function lastOperationMatches(lastOperation, operation, statuses) {
  if (!isRecord(lastOperation)) return false;
  return lastOperation.operation === operation && statuses.includes(lastOperation.status);
}

const KOTONE_GAME_MARKER_OWNER = "kotone_static_patch_game_marker";
const K4_MARKER_STATES_FOR_VERIFY_REMOVE = ["current", "stale"];
const K4_MARKER_OPERATION_STATUSES_FOR_VERIFY_REMOVE = ["applied", "verified", "blocked"];

// The game-folder marker survives restarts and job switches, so it decides Verify/Remove on its own.
function markerJobIdForVerifyRemove(markerStatus, activeProfileId) {
  if (!activeProfileId || !isRecord(markerStatus) || !isRecord(markerStatus.marker)) return null;
  const marker = markerStatus.marker;
  if (
    markerStatus.profile_id !== activeProfileId
    || marker.profile_id !== activeProfileId
    || marker.ownership_marker !== KOTONE_GAME_MARKER_OWNER
    || !K4_MARKER_STATES_FOR_VERIFY_REMOVE.includes(markerStatus.state)
    || !K4_MARKER_OPERATION_STATUSES_FOR_VERIFY_REMOVE.includes(marker.operation_status)
  ) return null;
  return optionalString(marker.job_id);
}

export function buildK4StaticPatchOperationControls(operations, context = {}) {
  const activeProfileId = optionalString(context.active_profile_id);
  const jobId = optionalString(context.job_id);
  const artifactReady = Boolean(context.artifact_ready);
  const operationInFlight = Boolean(context.operation_in_flight);
  const lastOperation = isRecord(context.last_operation) ? context.last_operation : null;
  const markerJobId = markerJobIdForVerifyRemove(context.marker_status, activeProfileId);

  return (Array.isArray(operations) ? operations : []).map((operation) => {
    const normalized = isRecord(operation) && "command_available" in operation
      ? operation
      : normalizeK4Operation(operation);
    const usesMarker = Boolean(markerJobId)
      && (normalized.operation === "verify" || normalized.operation === "remove");
    let blocker = null;

    if (!normalized.command_available) {
      blocker = normalized.disabled_reason || "Backend command is not available for this operation.";
    } else if (operationInFlight) {
      blocker = "A K4 static patch operation is already running.";
    } else if (!activeProfileId) {
      blocker = "Load an active game profile first.";
    } else if (!jobId && !usesMarker && normalized.operation !== "build") {
      blocker = "Create or select a translation job for the active profile first.";
    } else if (normalized.operation === "dry_run" && !artifactReady) {
      blocker = "Build a static patch artifact first.";
    } else if (normalized.operation === "apply") {
      if (!artifactReady) blocker = "Build a static patch artifact first.";
      else if (!lastOperationMatches(lastOperation, "dry_run", ["ready"])) {
        blocker = "Run a successful dry-run before apply.";
      }
    } else if (normalized.operation === "verify" && !usesMarker) {
      if (!artifactReady) blocker = "Build a static patch artifact first.";
      else if (
        !lastOperationMatches(lastOperation, "apply", ["applied"])
        && !lastOperationMatches(lastOperation, "verify", ["verified"])
      ) {
        blocker = "Apply the static patch before verify.";
      }
    } else if (normalized.operation === "remove" && !usesMarker) {
      if (!artifactReady) blocker = "Build a static patch artifact first.";
      else if (
        !lastOperationMatches(lastOperation, "apply", ["applied"])
        && !lastOperationMatches(lastOperation, "verify", ["verified"])
      ) {
        blocker = "Apply or verify the static patch before remove.";
      }
    } else if (!["build", "dry_run", "verify", "remove"].includes(normalized.operation)) {
      blocker = "Unsupported K4 static patch operation.";
    }

    return {
      operation: normalized.operation,
      label: normalized.label,
      command_name: normalized.command_name,
      requires_confirmation: normalized.requires_confirmation,
      disabled: Boolean(blocker),
      blocker,
      backend_status: normalized.backend_status,
      ui_action: normalized.ui_action,
      blocker_code: normalized.blocker_code,
      job_id: usesMarker ? markerJobId : jobId,
    };
  });
}

const K4_SUPPORTED_TARGET_LANGUAGES = ["th"];
const K4_DEFAULT_TARGET_LANGUAGE = "th";

export function supportedK4TargetLanguage(value) {
  return K4_SUPPORTED_TARGET_LANGUAGES.includes(value) ? value : K4_DEFAULT_TARGET_LANGUAGE;
}

const K4_ACCEPTED_UNIT_STATES = ["accepted", "repaired_accepted"];
const K4_UNIT_RESULT_MISSING_CODE = "unit_result_missing";
const K4_UNTRANSLATED_REASON_LIMIT = 3;
const K4_REJECTION_REASON_TEXT = {
  output_empty: "the AI returned an empty line",
  output_identical_to_source: "the AI copied the original line",
  output_not_target_script: "the AI did not answer in Thai",
  output_contains_source_script: "original-language text was left in the line",
  output_mixed_script_word: "a word mixed Thai with other letters",
  output_too_long: "the AI answer was much longer than the original",
  output_tokens_mismatch: "game codes in the line were changed or lost",
  output_not_a_translation: "the AI wrote about the line instead of translating it",
  local_model_unit_fallback_failed: "the local AI did not respond",
  frozen_unit_snapshot_changed: "the game text changed since extraction",
  [K4_UNIT_RESULT_MISSING_CODE]: "no translation result was returned",
};
const K4_UNKNOWN_REJECTION_REASON_TEXT = "another problem";

function k4UnitRejectionCode(result, state) {
  const failureCode = isRecord(result.failure) ? optionalString(result.failure.code) : null;
  if (failureCode) return failureCode;
  const errors = isRecord(result.validation) && Array.isArray(result.validation.errors)
    ? result.validation.errors
    : [];
  const validationError = errors.find((error) => isRecord(error) && optionalString(error.code));
  return validationError ? validationError.code : state;
}

// Returns null when the unit results cannot be read, so callers never report an unknown count as zero.
export function summarizeK4UnitResults(unitResults, requestedUnitCount) {
  if (!Array.isArray(unitResults)) return null;
  const unitsById = new Map();
  for (const result of unitResults) {
    const unitId = isRecord(result) ? optionalString(result.unit_id) : null;
    const state = unitId ? optionalString(result.state) : null;
    if (!state) return null;
    const accepted = K4_ACCEPTED_UNIT_STATES.includes(state) || unitsById.get(unitId)?.accepted === true;
    unitsById.set(unitId, { accepted, code: accepted ? null : k4UnitRejectionCode(result, state) });
  }

  const reasonCounts = new Map();
  let acceptedCount = 0;
  for (const unit of unitsById.values()) {
    if (unit.accepted) acceptedCount += 1;
    else reasonCounts.set(unit.code, (reasonCounts.get(unit.code) || 0) + 1);
  }
  const missingCount = Number.isInteger(requestedUnitCount)
    ? Math.max(0, requestedUnitCount - unitsById.size)
    : 0;
  if (missingCount > 0) {
    reasonCounts.set(
      K4_UNIT_RESULT_MISSING_CODE,
      (reasonCounts.get(K4_UNIT_RESULT_MISSING_CODE) || 0) + missingCount,
    );
  }
  const unitCount = unitsById.size + missingCount;
  return {
    unit_count: unitCount,
    accepted_count: acceptedCount,
    untranslated_count: unitCount - acceptedCount,
    reasons: [...reasonCounts.entries()]
      .map(([code, count]) => ({
        code,
        count,
        text: K4_REJECTION_REASON_TEXT[code] || K4_UNKNOWN_REJECTION_REASON_TEXT,
      }))
      .sort((left, right) => right.count - left.count),
  };
}

// Reasons stay per code in the summary; codes that share a display text are counted together here.
export function k4UntranslatedReasonsText(summary) {
  const countsByText = new Map();
  for (const reason of isRecord(summary) && Array.isArray(summary.reasons) ? summary.reasons : []) {
    countsByText.set(reason.text, (countsByText.get(reason.text) || 0) + reason.count);
  }
  const reasons = [...countsByText.entries()]
    .sort((left, right) => right[1] - left[1])
    .slice(0, K4_UNTRANSLATED_REASON_LIMIT);
  if (!reasons.length) return "";
  return `Most common reasons: ${reasons.map(([text, count]) => `${text} (${count})`).join("; ")}.`;
}

function countText(count, singular, plural = `${singular}s`) {
  return `${count} ${count === 1 ? singular : plural}`;
}

export function k4PartialBuildText(summary) {
  if (!isRecord(summary)) {
    return "The patch is ready, but Kotone could not read which lines were translated; some lines may stay in the original language.";
  }
  const lines = countText(summary.untranslated_count, "line");
  return [
    `${lines} could not be translated and will stay in the original language. The rest of the patch is ready.`,
    k4UntranslatedReasonsText(summary),
  ].filter(Boolean).join(" ");
}

export function isK4RuntimeStoppedError(message) {
  return String(message || "").includes("[K4_RUNTIME_STOPPED]");
}

const K4_RUNTIME_NOTICE_CHECKPOINT_PREFIX = "runtime_";
const K4_GENERATION_HALTED_STATUSES = ["paused", "cancelled", "stopped"];

// Classifies one K4 generation progress event. A runtime lifecycle notice (a runtime_*
// checkpoint such as a restart or an automatic start) arrives in last_error but is
// informational; a halted run whose error is a runtime stop is blocked, not a user pause.
export function k4GenerationProgressOutcome(status, checkpoint, lastError) {
  if (status === "completed") return "completed";
  if (K4_GENERATION_HALTED_STATUSES.includes(status)) {
    return isK4RuntimeStoppedError(lastError) ? "runtime_stopped" : "paused";
  }
  return String(checkpoint || "").startsWith(K4_RUNTIME_NOTICE_CHECKPOINT_PREFIX) ? "runtime_notice" : "running";
}

const K4_RUN_ENDED_OUTCOMES = ["completed", "paused", "runtime_stopped"];

// The job Pause and Cancel can stop after one progress event. Only a registered run reports a
// job ID; the local AI start notice has none yet, so no ID is made up for it.
export function k4LiveJobIdAfterEvent(eventJobId, outcome) {
  const jobId = optionalString(eventJobId);
  if (!jobId || K4_RUN_ENDED_OUTCOMES.includes(outcome)) return "";
  return jobId;
}

function normalizedStoragePath(value) {
  const separator = String.fromCharCode(92);
  return String(value || "").replaceAll("/", separator).toLowerCase();
}

export function sqliteStorageStatusText(diagnostics) {
  const cache = diagnostics.cache;
  const integrityChecked = cache.integrity_check !== null;
  const integrityOk = integrityChecked && cache.integrity_check.trim().toLowerCase() === "ok";
  const durableCountsAvailable = [
    cache.durable_profile_count,
    cache.durable_translation_job_count,
    cache.durable_character_metadata_count,
  ].every((value) => Number.isFinite(value));
  const durableCountsMatch = durableCountsAvailable
    && cache.profile_count === cache.durable_profile_count
    && cache.translation_job_count === cache.durable_translation_job_count
    && cache.character_metadata_count === cache.durable_character_metadata_count;
  const separator = String.fromCharCode(92);
  const expectedDatabasePath = normalizedStoragePath(diagnostics.app_local_data_dir)
    + separator
    + "translation_cache.db";
  const fileBacked = normalizedStoragePath(cache.database_path) === expectedDatabasePath;
  const state = integrityOk
    && fileBacked
    && cache.connection_autocommit
    && durableCountsMatch
    ? "OK"
    : "CHECK";
  const integrity = !integrityChecked
    ? "integrity not checked"
    : integrityOk
      ? "integrity ok"
      : cache.integrity_check;
  const connection = cache.connection_autocommit
    ? "connection autocommit"
    : "connection transaction is open";
  const counts = !durableCountsAvailable
    ? "durable read unavailable"
    : !durableCountsMatch
      ? "live/durable mismatch: profiles " + cache.profile_count + "/" + cache.durable_profile_count
        + ", jobs " + cache.translation_job_count + "/" + cache.durable_translation_job_count
        + ", characters " + cache.character_metadata_count + "/" + cache.durable_character_metadata_count
      : String(cache.profile_count) + " profile(s)"
        + " · " + String(cache.translation_job_count) + " job(s)"
        + " · " + String(cache.character_metadata_count) + " character record(s)";
  return [
    state,
    ...(fileBacked ? [] : ["database path differs from app data folder"]),
    integrity,
    connection,
    counts,
    ...(cache.durable_read_error ? ["durable read error: " + cache.durable_read_error] : []),
  ].join(" · ");
}

export function activeAiSourceLabel(source) {
  if (source?.source_kind === "local") return `Local: ${source.display_name}`;
  if (source?.source_kind === "cloud") return `${source.provider_label}: ${source.display_name}`;
  return "None";
}

// Every field comes from current app state; a missing value is reported as None or unknown.
export function diagnosticsReportText(state) {
  const text = (value) => (typeof value === "string" && value.trim() ? value : "None");
  const version = typeof state.appVersion === "string" && state.appVersion.trim() ? state.appVersion : "unknown";
  const jobState = typeof state.k4JobState === "string" && state.k4JobState ? ` (${state.k4JobState})` : "";
  const job = typeof state.k4JobId === "string" && state.k4JobId ? `${state.k4JobId}${jobState}` : "None";
  return [
    `Kotone v${version}`,
    `Runtime State: ${state.runtime.runtimeState}`,
    `Model State: ${state.runtime.modelState}`,
    `API Health: ${state.runtime.apiHealth}`,
    `Health OK: ${state.runtime.healthOk}`,
    `Status Detail: ${state.runtime.statusDetail}`,
    `Active AI Source: ${text(state.activeAiSource)}`,
    `Selected Game: ${text(state.selectedGame)}`,
    `Target Language: ${text(state.targetLanguage)}`,
    `K4 Running: ${Boolean(state.k4Running)}`,
    `K4 Job: ${job}`,
    `K4 Checkpoint: ${text(state.k4Checkpoint)}`,
    `K4 Last Error: ${text(state.k4LastError)}`,
    `Last Error: ${text(state.lastError)}`,
  ].join("\n");
}

const AI_SOURCE_LOCKED_CODE = "[AI_SOURCE_LOCKED_DURING_TRANSLATION]";
// Bracketed internal codes: upper-case codes such as [K4_RUNTIME_STOPPED] or [TIMEOUT], and
// snake_case codes such as [output_empty]. Plain bracketed words such as [sic] are kept.
const INTERNAL_ERROR_CODE_PATTERN = /\s*\[(?:[A-Z][A-Z0-9_]{2,}|[A-Za-z][A-Za-z0-9]*_[A-Za-z0-9_]*)\]/g;
const BACKEND_ERROR_CODE_PATTERN = /\[([A-Z][A-Z0-9_]*)\]/g;

// UI text keys for the backend error codes ("message [CODE]") the Control Center explains in
// plain words. Any other code is removed and the backend's own message is shown.
const ERROR_TEXT_KEYS = {
  AI_SOURCE_LOCKED_DURING_TRANSLATION: "error.aiSourceLocked",
  K4_RUNTIME_STOPPED: "error.runtimeStopped",
  K4_MODEL_RUNTIME_NOT_READY: "error.aiCouldNotStart",
  K4_GENERATION_ALREADY_RUNNING: "error.translationAlreadyRunning",
  // A translation that stopped on a failure; its own cause code, when known, comes first.
  K4_GENERATION_INTERRUPTED: "error.translationInterrupted",
  K4_INSTALL_RUNNING: "error.installRunning",
  K4_INSTALL_WORKER: "error.installWorker",
  K4_TARGET_LANGUAGE_UNSUPPORTED: "error.targetLanguageUnsupported",
  // Refusals of Start translation (generate_k4_static_patch_artifact) that a user can reach.
  K4_PROJECT_NOT_READY: "error.translationNotReady",
  K4_GAME_NEEDS_THAI_FONT: "error.gameNeedsThaiFont",
  K4_GAME_TEXT_NOT_READABLE: "error.gameTextNotReadable",
  K4_GAME_HAS_OTHER_TRANSLATION: "error.gameHasOtherTranslation",
  K4_UNITS_EMPTY: "error.noTextToTranslate",
  K4_JOB_UNITS_EMPTY: "error.noTextToTranslate",
  K4_PATCH_STILL_APPLIED: "error.patchStillInstalled",
  K4_GAME_MARKER_UNREADABLE: "install.result.markerUnreadable",
  K4_CLIENT_NOT_READY: "error.aiCouldNotStartNoDetail",
  K4_GENERATION_WORKER: "error.translationCouldNotStart",
  K4_CHARACTER_PREFLIGHT: "error.translationCouldNotStart",
  K4_JOB_DUPLICATE_LOAD_FAILED: "error.translationCouldNotStart",
  CHARACTER_ANALYSIS_NOT_RECORDED: "error.characterAnalysisNotRecorded",
  GAME_SETUP_DB_ERROR: "error.database",
  // Refusals of Play (launch_game_profile).
  GAME_EXECUTABLE_MISSING: "error.gameProgramMissing",
  GAME_EXECUTABLE_UNAVAILABLE: "error.gameProgramMissing",
  GAME_EXECUTABLE_UNSUPPORTED: "error.gameProgramMissing",
  GAME_EXECUTABLE_OUTSIDE_ROOT: "error.gameProgramMissing",
  GAME_EXECUTABLE_NOT_FILE: "error.gameProgramMissing",
  GAME_EXECUTABLE_METADATA: "error.gameProgramMissing",
  GAME_ROOT_UNAVAILABLE: "install.result.gameFolderMissing",
  GAME_LAUNCH_FAILED: "error.gameCouldNotStart",
  CORRECTION_LINE_NOT_FOUND: "correction.lineNotFound",
  // The Gemini key and its limits.
  CLOUD_KEY_MISSING: "error.cloudKeyMissing",
  CLOUD_KEY_REJECTED: "error.cloudKeyRejected",
  CLOUD_NO_CREDIT: "error.cloudNoCredit",
  CLOUD_DAILY_LIMIT: "error.cloudDailyLimit",
  CLOUD_BUSY: "error.cloudBusy",
  CLOUD_OFFLINE: "error.cloudOffline",
  // The Google Colab notebook and its result file.
  COLAB_NOTHING_OPEN: "error.colabNothingOpen",
  COLAB_SAVE_FAILED: "error.colabSaveFailed",
  COLAB_RESULT_INVALID: "error.colabResultInvalid",
  COLAB_RESULT_UNREADABLE: "error.colabResultUnreadable",
  COLAB_RESULT_OTHER_GAME: "error.colabResultOtherGame",
  PROFILE_ID_EMPTY: "error.profileNotFound",
  PROFILE_NOT_FOUND: "error.profileNotFound",
  PROFILE_BUSY: "error.profileBusy",
  PROFILE_STALE: "error.profileStale",
  PROFILE_INPUT_INVALID: "error.profileInputInvalid",
  PROFILE_DB_BUSY: "error.databaseBusy",
  PROFILE_DB_ERROR: "error.database",
  PROFILE_TRANSLATION_RUNNING: "error.removeWhileTranslating",
  PROFILE_INSTALL_RUNNING: "error.removeWhileInstalling",
  PROFILE_DUPLICATE: "error.gameAlreadyAdded",
  INVALID_PATH: "error.gamePathUnreadable",
  UNSUPPORTED_PATH: "error.gamePathNotGame",
  ANALYSIS_TIMEOUT: "error.analysisTimeout",
  COVER_PROFILE_ID_INVALID: "error.profileNotFound",
  COVER_NOT_AN_IMAGE: "cover.errorNotImage",
  COVER_FILE_TOO_LARGE: "cover.errorTooLarge",
  COVER_FILE_UNREADABLE: "cover.errorUnreadable",
  COVER_GAME_FOLDER_UNREADABLE: "cover.errorFolderUnreadable",
  COVER_SAVE_FAILED: "cover.errorSaveFailed",
  COVER_DB_ERROR: "error.database",
};
// The local AI start failure also shows the backend's reason.
const AI_COULD_NOT_START_CODE = "K4_MODEL_RUNTIME_NOT_READY";
// The used-up day also shows when the next one begins.
const DAILY_LIMIT_CODE = "CLOUD_DAILY_LIMIT";
const DAY_MS = 24 * 60 * 60 * 1000;

/** When Google gives out the next day's requests: the next midnight in California. */
export function nextGeminiDay(now = new Date()) {
  const clock = new Intl.DateTimeFormat("en-US", {
    timeZone: "America/Los_Angeles", hourCycle: "h23", hour: "numeric", minute: "numeric", second: "numeric",
  }).formatToParts(now);
  const value = (type) => Number(clock.find((part) => part.type === type)?.value || 0);
  const sinceMidnight = ((value("hour") * 60 + value("minute")) * 60 + value("second")) * 1000;
  return new Date(now.getTime() - sinceMidnight + DAY_MS);
}
// Internal pipeline names that plain text never shows outside developer mode (plan section 1).
const INTERNAL_TERM_PATTERN = /\bK4\b/;

export function errorMessageText(err) {
  if (typeof err === "string") return err;
  if (isRecord(err) && typeof err.message === "string") return err.message;
  return String(err ?? "");
}

export function stripInternalErrorCodes(text) {
  return String(text ?? "").replace(INTERNAL_ERROR_CODE_PATTERN, "").trim();
}

export function isAiSourceLockedError(err) {
  return errorMessageText(err).includes(AI_SOURCE_LOCKED_CODE);
}

/** The bracketed code at the end of a backend error ("message [CODE]"), or null. */
export function backendErrorCode(err) {
  const match = errorMessageText(err).match(/\[([A-Z][A-Z0-9_]*)\]\s*$/);
  return match ? match[1] : null;
}

/**
 * The UI text of a backend error whose code the Control Center explains, as { key, params }, or
 * null. The first known code in the message decides.
 */
export function knownErrorText(err) {
  const message = errorMessageText(err);
  for (const [, code] of message.matchAll(BACKEND_ERROR_CODE_PATTERN)) {
    if (!Object.hasOwn(ERROR_TEXT_KEYS, code)) continue;
    if (code === DAILY_LIMIT_CODE) {
      const time = nextGeminiDay().toLocaleTimeString(uiLanguage(), { hour: "2-digit", minute: "2-digit" });
      return { key: ERROR_TEXT_KEYS[code], params: { time } };
    }
    if (code !== AI_COULD_NOT_START_CODE) return { key: ERROR_TEXT_KEYS[code], params: {} };
    const reason = stripInternalErrorCodes(message);
    return reason && !INTERNAL_TERM_PATTERN.test(reason)
      ? { key: ERROR_TEXT_KEYS[code], params: { reason } }
      : { key: "error.aiCouldNotStartNoDetail", params: {} };
  }
  return null;
}

/**
 * A backend error as a message (i18n.js messageText): the plain text of a known code, else the
 * backend's own text with its codes removed. A message that names an internal pipeline step is
 * replaced by a plain sentence.
 */
export function userFacingErrorMessage(err) {
  const known = knownErrorText(err);
  if (known) return known;
  const text = stripInternalErrorCodes(errorMessageText(err));
  if (INTERNAL_TERM_PATTERN.test(text)) return { key: "error.stepFailed", params: {} };
  return text ? { text } : { key: "error.noDetails", params: {} };
}

/**
 * Why a translation stopped on a failure, as a message, from the raw cause that its "stopped"
 * progress event reports: the cause's plain text when its code is known, else that the run
 * stopped with its translated lines kept. The raw cause is never shown outside developer mode.
 */
export function interruptedTranslationError(cause) {
  return knownErrorText(cause) ?? { key: "error.translationInterrupted", params: {} };
}

/** A backend error as plain text in the UI language (userFacingErrorMessage). */
export function userFacingErrorText(err) {
  return messageText(userFacingErrorMessage(err));
}

// Start Translation needs an installed local model; a stopped runtime is started by the backend.
// A missing gate means the model state is unknown, so it blocks instead of counting as installed.
export function k4ModelStartBlocker(gate) {
  if (!isRecord(gate) || !isRecord(gate.runtime_status)) return t("error.aiStatusUnknown");
  if (gate.runtime_status.installed_state !== "installed") return t("error.aiNotInstalled");
  return null;
}

// The Windows verbatim prefix (\\?\ and \\?\UNC\) that canonical paths carry.
const VERBATIM_PREFIX = "\\\\?\\";
const VERBATIM_UNC_PREFIX = "\\\\?\\UNC\\";

/** A filesystem path as users know it, without the Windows verbatim prefix. */
export function userFacingPath(path) {
  const text = String(path ?? "");
  if (text.startsWith(VERBATIM_UNC_PREFIX)) return `\\\\${text.slice(VERBATIM_UNC_PREFIX.length)}`;
  if (text.startsWith(VERBATIM_PREFIX)) return text.slice(VERBATIM_PREFIX.length);
  return text;
}

export const K4_IDLE_STEP = "Load a game profile, verify the model gate, then prepare translation.";

// Every K4 run field that belongs to one game, in its empty state.
export function freshK4GameRunState() {
  return {
    runState: {
      state: "idle",
      step: K4_IDLE_STEP,
      // What this window's translation run does now, shown in plain words (translation-view.js).
      phase: "",
      // What a cloud AI waits for now as { key, params }, or null.
      notice: null,
      checkpoint: "No checkpoint yet",
      lastError: "",
      lastCommand: null,
      log: ["Waiting for a saved game profile and local model gate."],
      countsPreview: null,
      progressJobId: "",
      liveJobId: "",
    },
    activeJob: null,
    artifactReady: false,
    lastBuildResult: null,
    lastGenerationResult: null,
    lastOperationResult: null,
    operationInFlight: false,
    gameLaunchInFlight: false,
  };
}

// A translation is listed from the moment it is requested; until its game is scanned, its status
// is "starting" and it has no job yet.
const STARTING_GENERATION_STATUS = "starting";

export function normalizeActiveK4Generation(value) {
  if (value == null) return null;
  if (!isRecord(value)) throw new Error("Backend active translation payload is not an object");
  const starting = value.status === STARTING_GENERATION_STATUS && value.job_id === "";
  return {
    profile_id: requireString(value.profile_id, "active_k4_generation.profile_id"),
    job_id: starting ? "" : requireString(value.job_id, "active_k4_generation.job_id"),
    game_name: requireString(value.game_name, "active_k4_generation.game_name"),
    completed: requireNumber(value.completed, "active_k4_generation.completed"),
    total: requireNumber(value.total, "active_k4_generation.total"),
    status: requireString(value.status, "active_k4_generation.status"),
  };
}

const APP_SETTING_UPDATE_KEYS = {
  close_to_tray: "closeToTray",
  keep_awake_during_translation: "keepAwakeDuringTranslation",
  developer_mode: "developerMode",
  ui_language: "uiLanguage",
  theme: "theme",
};

export const THEME_PREFERENCES = ["system", "dark", "light"];

const APP_SETTING_CHOICES = {
  ui_language: SUPPORTED_UI_LANGUAGES,
  theme: THEME_PREFERENCES,
};

export function requireChoice(value, choices, field) {
  if (!choices.includes(value)) throw new Error(`Backend ${field} is not one of ${choices.join(", ")}`);
  return value;
}

export function normalizeAppSettings(value) {
  if (!isRecord(value)) throw new Error("Backend app settings payload is not an object");
  return {
    close_to_tray: requireBoolean(value.close_to_tray, "app_settings.close_to_tray"),
    keep_awake_during_translation: requireBoolean(
      value.keep_awake_during_translation,
      "app_settings.keep_awake_during_translation",
    ),
    developer_mode: requireBoolean(value.developer_mode, "app_settings.developer_mode"),
    ui_language: requireChoice(value.ui_language, SUPPORTED_UI_LANGUAGES, "app_settings.ui_language"),
    theme: requireChoice(value.theme, THEME_PREFERENCES, "app_settings.theme"),
  };
}

export function appSettingsUpdate(settingKey, value) {
  const updateKey = APP_SETTING_UPDATE_KEYS[settingKey];
  if (!updateKey) throw new Error(`Unknown app setting: ${settingKey}`);
  const choices = APP_SETTING_CHOICES[settingKey];
  if (!choices) return { [updateKey]: Boolean(value) };
  if (!choices.includes(value)) throw new Error(`Unsupported value for ${settingKey}: ${value}`);
  return { [updateKey]: value };
}

// patchApplied: the loaded game has a Kotone translation installed, which a correction does not
// change; Update translation installs it again with the correction.
export function manualCorrectionResultText(value, { patchApplied = false } = {}) {
  if (!isRecord(value) || !Array.isArray(value.rejected)) {
    throw new Error("Backend manual correction payload is invalid");
  }
  const stored = requireBoolean(value.stored, "manual_correction.stored");
  const updatedUnits = requireNumber(value.updated_units, "manual_correction.updated_units");
  const rejected = value.rejected.map((item) => {
    if (!isRecord(item)) throw new Error("Backend manual correction payload has an invalid rejected line");
    requireString(item.unit_id, "manual_correction.rejected.unit_id");
    return requireString(item.reason, "manual_correction.rejected.reason");
  });
  if (!stored) return { saved: false, message: t("correction.notSaved"), rejectedMessage: "" };
  const savedText = t("correction.saved", { count: updatedUnits });
  return {
    saved: true,
    message: patchApplied && updatedUnits > 0 ? `${savedText} ${t("correction.updateToInclude")}` : savedText,
    rejectedMessage: rejected.length
      ? t("correction.rejected", { count: rejected.length, reasons: [...new Set(rejected)].join("; ") })
      : "",
  };
}

// The result of clearing old translated text as { key, params }, so a language switch shows it again.
export function clearCacheResultText(value) {
  if (!isRecord(value)) throw new Error("Backend clear cache payload is not an object");
  const removedRows = requireNumber(value.removed_rows, "clear_cache.removed_rows");
  return { key: "settings.clearCacheResult", params: { count: removedRows } };
}

const SAVED_CLOUD_KEY_KEPT_STATUSES = ["failed", "unverified"];

// A saved key that fails verification is never deleted automatically; the user decides. Returns
// the explanation as { key, params }, or null when the key passed or the check could not decide.
export function savedCloudKeyKeptText(result) {
  if (!isRecord(result) || !SAVED_CLOUD_KEY_KEPT_STATUSES.includes(result.auth_status)) return null;
  const reason = optionalString(result.sanitized_error_message) || result.auth_status;
  return { key: "developer.cloud.keyKept", params: { reason } };
}

export function characterSkipTarget(index, total, pageSize) {
  const next = index + 1;
  if (!Number.isInteger(next) || next >= total) return null;
  return { index: next, page: Math.floor(next / pageSize) + 1 };
}
