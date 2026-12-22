// Validation and loading of model catalog, runtime status and active AI source payloads.

import {
  isRecord,
  normalizeComputeBackend,
  requireString,
  stripInternalErrorCodes,
  userFacingErrorText,
} from "../control-center-profile-validation.js";
import { invoke } from "./tauri.js";
import { labelFor } from "./dom.js";
import { hasLoadedRuntimeModel } from "./ai-view.js";

function normalizeRuntimeReadiness(status) {
  const source = status && typeof status === "object" ? status : {};
  const text = (value, fallback) => typeof value === "string" && value ? value : fallback;
  return {
    runtimeState: text(source.runtime_state, "health_failed"),
    modelState: text(source.model_state, "health_failed"),
    apiHealth: text(source.api_health, "unreachable"),
    filesInstalled: Boolean(source.files_installed),
    setupRequired: Boolean(source.setup_required),
    serverRunning: Boolean(source.server_running),
    healthOk: Boolean(source.health_ok),
    canStartRuntime: Boolean(source.can_start_runtime),
    canOpenSetup: source.can_open_setup !== false,
    modelId: text(source.model_id, "\u2014"),
    statusDetail: text(source.status_detail, "Runtime status is unavailable."),
  };
}

export function requireCatalogString(value, fieldName, payloadName = "model catalog") {
  if (typeof value !== "string" || !value.trim()) {
    throw new Error(`Backend ${payloadName} payload missing ${fieldName}`);
  }
  return value;
}

export function optionalCatalogString(value) {
  return typeof value === "string" && value.trim() ? value : null;
}

export function requireCatalogNumber(value, fieldName, payloadName = "model catalog") {
  const number = Number(value);
  if (!Number.isFinite(number) || number < 0) {
    throw new Error(`Backend ${payloadName} payload has invalid ${fieldName}`);
  }
  return number;
}

export function optionalCatalogNumber(value, fieldName, payloadName = "model catalog") {
  if (value === null || typeof value === "undefined") return null;
  return requireCatalogNumber(value, fieldName, payloadName);
}

export function requireCatalogBoolean(value, fieldName, payloadName = "model catalog") {
  if (typeof value !== "boolean") {
    throw new Error(`Backend ${payloadName} payload has invalid ${fieldName}`);
  }
  return value;
}

function normalizeCatalogStringList(value, fieldName) {
  if (!Array.isArray(value)) {
    throw new Error(`Backend model catalog payload has invalid ${fieldName}`);
  }
  return value.map((item) => requireCatalogString(item, fieldName));
}

function normalizeModelCapabilities(value) {
  if (!isRecord(value)) throw new Error("Backend model capabilities payload is invalid");
  return {
    text_generation: Boolean(value.text_generation),
    translation: Boolean(value.translation),
    local_only: Boolean(value.local_only),
  };
}

function normalizeModelArtifactManifest(value) {
  if (!isRecord(value)) throw new Error("Backend model artifact manifest payload is invalid");
  return {
    artifact_url: optionalCatalogString(value.artifact_url),
    sha256: optionalCatalogString(value.sha256),
    license: optionalCatalogString(value.license),
    exact_artifact_verified: Boolean(value.exact_artifact_verified),
    launch_parameters_verified: Boolean(value.launch_parameters_verified),
    local_compatibility_verified: Boolean(value.local_compatibility_verified),
  };
}

function normalizeModelLimitation(value) {
  if (!isRecord(value)) throw new Error("Backend model limitation payload is invalid");
  const kind = requireCatalogString(value.kind, "known_limitations.kind");
  if (kind === "target_language_not_supported") {
    return { kind, language: requireCatalogString(value.language, "known_limitations.language") };
  }
  if (kind === "context_window_too_small") {
    return {
      kind,
      actual: requireCatalogNumber(value.actual, "known_limitations.actual"),
      recommended: requireCatalogNumber(value.recommended, "known_limitations.recommended"),
    };
  }
  if (kind === "high_resource_requirement") {
    return {
      kind,
      ram_estimate_mb: requireCatalogNumber(value.ram_estimate_mb, "known_limitations.ram_estimate_mb"),
    };
  }
  return { kind };
}

function normalizeModelDescriptor(value) {
  if (!isRecord(value)) throw new Error("Backend model descriptor payload is invalid");
  return {
    model_id: requireCatalogString(value.model_id, "model_id"),
    display_name: requireCatalogString(value.display_name, "display_name"),
    provider_id: requireCatalogString(value.provider_id, "provider_id"),
    provider_kind: requireCatalogString(value.provider_kind, "provider_kind"),
    model_family: requireCatalogString(value.model_family, "model_family"),
    artifact_format: requireCatalogString(value.artifact_format, "artifact_format"),
    quantization: requireCatalogString(value.quantization, "quantization"),
    recommended_use: requireCatalogString(value.recommended_use, "recommended_use"),
    capabilities: normalizeModelCapabilities(value.capabilities),
    download_size_bytes: value.download_size_bytes == null ? null : requireCatalogNumber(value.download_size_bytes, "download_size_bytes"),
    installed_size_estimate_bytes: value.installed_size_estimate_bytes == null ? null : requireCatalogNumber(value.installed_size_estimate_bytes, "installed_size_estimate_bytes"),
    minimum_memory_mb: value.minimum_memory_mb == null ? null : requireCatalogNumber(value.minimum_memory_mb, "minimum_memory_mb"),
    supported_target_languages: normalizeCatalogStringList(value.supported_target_languages, "supported_target_languages"),
    context_window_tokens: requireCatalogNumber(value.context_window_tokens, "context_window_tokens"),
    min_recommended_context_for_vn: requireCatalogNumber(value.min_recommended_context_for_vn, "min_recommended_context_for_vn"),
    known_limitations: Array.isArray(value.known_limitations)
      ? value.known_limitations.map(normalizeModelLimitation)
      : [],
    manifest_verification_state: requireCatalogString(value.manifest_verification_state, "manifest_verification_state"),
    installability_state: requireCatalogString(value.installability_state, "installability_state"),
    installation_state: requireCatalogString(value.installation_state, "installation_state"),
    artifact_manifest: normalizeModelArtifactManifest(value.artifact_manifest),
    runtime_launch_parameters: normalizeCatalogStringList(value.runtime_launch_parameters, "runtime_launch_parameters"),
    notes: normalizeCatalogStringList(value.notes, "notes"),
  };
}

export function normalizeModelCatalog(value) {
  if (!Array.isArray(value)) throw new Error("Backend model catalog payload is not an array");
  return value.map(normalizeModelDescriptor);
}

export async function loadDashboardModelRuntimeStatus() {
  try {
    return normalizeModelRuntimeStatus(await invoke("get_model_runtime_status"));
  } catch (err) {
    console.warn("Dashboard model runtime status failed:", err);
    return null;
  }
}

function normalizeCuratedCloudModel(value) {
  if (!isRecord(value)) throw new Error("Backend cloud model payload is invalid");
  return {
    provider_kind: requireString(value.provider_kind, "cloud_model.provider_kind"),
    model_id: requireString(value.model_id, "cloud_model.model_id"),
    display_name: requireString(value.display_name, "cloud_model.display_name"),
  };
}

function normalizeCuratedCloudProvider(value) {
  if (!isRecord(value)) throw new Error("Backend cloud provider catalog payload is invalid");
  const providerKind = requireString(value.provider_kind, "cloud_provider.provider_kind");
  return {
    provider_kind: providerKind,
    provider_label: requireString(value.provider_label, "cloud_provider.provider_label"),
    models: Array.isArray(value.models)
      ? value.models.map(normalizeCuratedCloudModel)
      : [],
  };
}

export function normalizeCuratedCloudCatalog(value) {
  if (!Array.isArray(value)) throw new Error("Backend cloud model catalog payload is not an array");
  return value.map(normalizeCuratedCloudProvider);
}

function normalizeActiveModelFallbackReason(value) {
  if (value == null) return null;
  if (!isRecord(value)) throw new Error("Backend active model fallback reason is invalid");
  const kind = requireCatalogString(value.kind, "active_model.fallback_reason.kind");
  if (
    kind === "persisted_model_unknown"
    || kind === "persisted_manifest_not_verified"
    || kind === "persisted_provider_unsupported"
  ) {
    return {
      kind,
      persisted_model_id: requireCatalogString(
        value.persisted_model_id,
        "active_model.fallback_reason.persisted_model_id",
      ),
    };
  }
  return { kind };
}

export function normalizeActiveModelSelection(value) {
  if (!isRecord(value)) throw new Error("Backend active model selection payload is invalid");
  return {
    model_id: requireCatalogString(value.model_id, "active_model.model_id"),
    display_name: requireCatalogString(value.display_name, "active_model.display_name"),
    provider_id: requireCatalogString(value.provider_id, "active_model.provider_id"),
    provider_kind: requireCatalogString(value.provider_kind, "active_model.provider_kind"),
    source: requireCatalogString(value.source, "active_model.source"),
    fallback_reason: normalizeActiveModelFallbackReason(value.fallback_reason),
  };
}

function normalizeModelRuntimeDiagnostics(value) {
  if (!isRecord(value)) throw new Error("Backend model runtime diagnostics payload is invalid");
  return {
    installation_state: requireCatalogString(value.installation_state, "model_runtime.diagnostics.installation_state"),
    owned_server_running: Boolean(value.owned_server_running),
    owned_server_identity_present: Boolean(value.owned_server_identity_present),
    owned_server_model_matches_active: Boolean(value.owned_server_model_matches_active),
    health_probe_attempted: Boolean(value.health_probe_attempted),
  };
}

export function normalizeModelRuntimeStatus(value) {
  if (!isRecord(value)) throw new Error("Backend model runtime status payload is invalid");
  return {
    active_model: normalizeActiveModelSelection(value.active_model),
    provider_id: requireCatalogString(value.provider_id, "model_runtime.provider_id"),
    provider_kind: requireCatalogString(value.provider_kind, "model_runtime.provider_kind"),
    installed_state: requireCatalogString(value.installed_state, "model_runtime.installed_state"),
    active_state: requireCatalogString(value.active_state, "model_runtime.active_state"),
    loaded_state: requireCatalogString(value.loaded_state, "model_runtime.loaded_state"),
    running_state: requireCatalogString(value.running_state, "model_runtime.running_state"),
    health_state: requireCatalogString(value.health_state, "model_runtime.health_state"),
    provider_state: requireCatalogString(value.provider_state, "model_runtime.provider_state"),
    status_detail: requireCatalogString(value.status_detail, "model_runtime.status_detail"),
    diagnostics: normalizeModelRuntimeDiagnostics(value.diagnostics),
    compute_backend: normalizeComputeBackend(value.compute_backend),
  };
}

export function loadedRuntimeModelName(status) {
  return hasLoadedRuntimeModel(status) ? status.active_model.display_name : "\u2014";
}

// The technical text of a failed runtime status read, with its error code, for developer details.
export function modelRuntimeStatusErrorText(err) {
  if (isRecord(err)) {
    const code = typeof err.code === "string" ? err.code : "model_runtime_status_failed";
    const message = typeof err.message === "string" ? err.message : "Model runtime status check failed.";
    return `${labelFor(code)}: ${stripInternalErrorCodes(message)}`;
  }
  return userFacingErrorText(err);
}

export async function loadRuntimeReadiness() {
  try {
    return normalizeRuntimeReadiness(await invoke("get_runtime_readiness"));
  } catch (err) {
    console.warn("Runtime readiness check failed:", err);
    return normalizeRuntimeReadiness({
      runtime_state: "health_failed",
      model_state: "health_failed",
      api_health: "unreachable",
      status_detail: `Runtime status check failed: ${err}`,
    });
  }
}

export function normalizeActiveAiSource(value) {
  if (!isRecord(value)) return { source_kind: "none" };
  const sourceKind = requireString(value.source_kind, "active_ai_source.source_kind");
  if (sourceKind === "local") {
    return {
      source_kind: sourceKind,
      model_id: requireString(value.model_id, "active_ai_source.model_id"),
      display_name: requireString(value.display_name, "active_ai_source.display_name"),
    };
  }
  if (sourceKind === "cloud") {
    return {
      source_kind: sourceKind,
      provider_kind: requireString(value.provider_kind, "active_ai_source.provider_kind"),
      provider_label: requireString(value.provider_label, "active_ai_source.provider_label"),
      model_id: requireString(value.model_id, "active_ai_source.model_id"),
      display_name: requireString(value.display_name, "active_ai_source.display_name"),
    };
  }
  return { source_kind: "none" };
}
