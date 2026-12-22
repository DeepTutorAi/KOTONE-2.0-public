use serde::Serialize;
use std::path::Path;

use super::{cache::TranslationCache, compute_backend::ComputeBackendStatus, runtime};

const LOCAL_LLAMA_PROVIDER_ID: &str = "local-llama-cpp";
const THAI: &str = "th";
const GEMMA4_LICENSE: &str = "Apache License 2.0";
const GEMMA4_CONTEXT_TOKENS: u32 = 131_072;
const GEMMA4_E4B_MINIMUM_MEMORY_MB: u32 = 6144;
const GEMMA4_E2B_MODEL_ID: &str = "gemma-4-E2B-it-Q4_K_M";
const GEMMA4_E2B_DISPLAY_NAME: &str = "Gemma 4 E2B Q4_K_M";
const GEMMA4_E2B_DOWNLOAD_URL: &str = "https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/ecc8b33b2c50598815e4b0f7cea6088e3ae7adb8/gemma-4-E2B-it-Q4_K_M.gguf?download=true";
const GEMMA4_E2B_SHA256: &str = "9378bc471710229ef165709b62e34bfb62231420ddaf6d729e727305b5b8672d";
const GEMMA4_E2B_SIZE_BYTES: u64 = 3_106_736_256;
const QWEN35_2B_MODEL_ID: &str = "qwen3-5-2b-q4-k-m";
const QWEN35_2B_DISPLAY_NAME: &str = "Qwen3.5 2B Q4_K_M";
const QWEN35_2B_DOWNLOAD_URL: &str = "https://huggingface.co/lmstudio-community/Qwen3.5-2B-GGUF/resolve/bb84e11355a036e28f080c7793fa6d22b7c4e344/Qwen3.5-2B-Q4_K_M.gguf?download=true";
const QWEN35_2B_SHA256: &str = "0bfe35afc9f05b7fac3fa04925e051ac7939a42a8a17ea11afc99701bea826cc";
const QWEN35_LICENSE: &str = "apache-2.0";
const QWEN35_2B_SIZE_BYTES: u64 = 1_270_808_032;
const QWEN35_CONTEXT_TOKENS: u32 = 262_144;
const QWEN35_4B_MODEL_ID: &str = "qwen3-5-4b-q4-k-m";
const QWEN35_4B_DISPLAY_NAME: &str = "Qwen3.5 4B Q4_K_M";
const QWEN35_4B_DOWNLOAD_URL: &str = "https://huggingface.co/lmstudio-community/Qwen3.5-4B-GGUF/resolve/f9f88ac3e234be915e23811a6d28ea287bdb927e/Qwen3.5-4B-Q4_K_M.gguf?download=true";
const QWEN35_4B_SHA256: &str = "25082a7dd3776cc3c741c6347d3bd04523f05796607b3fbc32fa3a25dfa1418c";
const QWEN35_4B_SIZE_BYTES: u64 = 2_707_513_696;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    LocalLlamaCpp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestVerificationState {
    VerifiedProductionManifest,
    CandidateManifestNotVerified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelInstallabilityState {
    ExistingSetupFlowAvailable,
    DisabledCandidateManifestNotVerified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelInstallationState {
    Installed,
    NotInstalled,
    RuntimeMissing,
    ModelMissing,
    ManifestNotVerified,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelLimitation {
    TargetLanguageNotSupported { language: String },
    ContextWindowTooSmall { actual: u32, recommended: u32 },
    UnverifiedArtifact,
    ProviderNotReady,
    HighResourceRequirement { ram_estimate_mb: u32 },
    NoMultilingualTraining,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelCapabilities {
    pub text_generation: bool,
    pub translation: bool,
    pub local_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelArtifactManifest {
    pub artifact_url: Option<String>,
    pub sha256: Option<String>,
    pub license: Option<String>,
    pub exact_artifact_verified: bool,
    pub launch_parameters_verified: bool,
    pub local_compatibility_verified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelDescriptor {
    pub model_id: String,
    pub display_name: String,
    pub provider_id: String,
    pub provider_kind: ProviderKind,
    pub model_family: String,
    pub artifact_format: String,
    pub quantization: String,
    pub recommended_use: String,
    pub capabilities: ModelCapabilities,
    pub download_size_bytes: Option<u64>,
    pub installed_size_estimate_bytes: Option<u64>,
    pub minimum_memory_mb: Option<u32>,
    pub supported_target_languages: Vec<String>,
    pub context_window_tokens: u32,
    pub min_recommended_context_for_vn: u32,
    pub known_limitations: Vec<ModelLimitation>,
    pub manifest_verification_state: ManifestVerificationState,
    pub installability_state: ModelInstallabilityState,
    pub installation_state: ModelInstallationState,
    pub artifact_manifest: ModelArtifactManifest,
    pub runtime_launch_parameters: Vec<String>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveModelSelectionSource {
    Default,
    DefaultFallback,
    Persisted,
    Session,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActiveModelFallbackReason {
    PersistedModelUnknown { persisted_model_id: String },
    PersistedManifestNotVerified { persisted_model_id: String },
    PersistedProviderUnsupported { persisted_model_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActiveModelSelection {
    pub model_id: String,
    pub display_name: String,
    pub provider_id: String,
    pub provider_kind: ProviderKind,
    pub source: ActiveModelSelectionSource,
    pub fallback_reason: Option<ActiveModelFallbackReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetActiveModelResult {
    pub selection: ActiveModelSelection,
    pub changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRuntimeInstalledState {
    Installed,
    NotInstalled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRuntimeActiveState {
    Active,
    NotActive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRuntimeLoadedState {
    Loaded,
    NotLoaded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRuntimeRunningState {
    Running,
    NotRunning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRuntimeHealthState {
    Unknown,
    Healthy,
    Unreachable,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRuntimeProviderState {
    ProviderReady,
    ProviderNotReady,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRuntimeDiagnostics {
    pub installation_state: ModelInstallationState,
    pub active_model_verified_for_provider: bool,
    pub owned_server_running: bool,
    pub owned_server_identity_present: bool,
    pub owned_server_model_matches_active: bool,
    pub health_probe_attempted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRuntimeStatus {
    pub active_model: ActiveModelSelection,
    pub provider_id: String,
    pub provider_kind: ProviderKind,
    pub installed_state: ModelRuntimeInstalledState,
    pub active_state: ModelRuntimeActiveState,
    pub loaded_state: ModelRuntimeLoadedState,
    pub running_state: ModelRuntimeRunningState,
    pub health_state: ModelRuntimeHealthState,
    pub provider_state: ModelRuntimeProviderState,
    pub status_detail: String,
    pub diagnostics: ModelRuntimeDiagnostics,
    /// Null unless this model's owned runtime process is running.
    pub compute_backend: Option<ComputeBackendStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GenerationAdmissionDecision {
    Admitted,
    DeniedActiveModelInvalid,
    DeniedRuntimeNotLoaded,
    DeniedRuntimeNotRunning,
    DeniedHealthNotReady,
    DeniedProviderNotReady,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GenerationAdmissionStatus {
    pub decision: GenerationAdmissionDecision,
    pub admitted: bool,
    pub active_model: ActiveModelSelection,
    pub provider_id: String,
    pub provider_kind: ProviderKind,
    pub loaded_state: ModelRuntimeLoadedState,
    pub running_state: ModelRuntimeRunningState,
    pub health_state: ModelRuntimeHealthState,
    pub provider_state: ModelRuntimeProviderState,
    pub generation_in_flight: bool,
    pub status_detail: String,
}

#[derive(Debug, Clone)]
pub struct LocalRuntimeObservation {
    pub owned_server_running: bool,
    pub owned_server_identity: Option<runtime::ServerIdentity>,
    pub health_probe_result: Option<Result<(), String>>,
    pub compute_backend: Option<ComputeBackendStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelSelectionErrorCode {
    EmptyModelId,
    UnknownModelId,
    UnverifiedManifest,
    UnsupportedProviderState,
    PersistenceUnavailable,
    AiSourceLockedDuringTranslation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelSelectionError {
    pub code: ModelSelectionErrorCode,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRuntimeStatusErrorCode {
    ActiveSelectionUnavailable,
    StatusUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRuntimeStatusError {
    pub code: ModelRuntimeStatusErrorCode,
    pub message: String,
}

impl ModelRuntimeStatusError {
    pub(crate) fn active_selection_unavailable(detail: impl std::fmt::Display) -> Self {
        Self {
            code: ModelRuntimeStatusErrorCode::ActiveSelectionUnavailable,
            message: format!(
                "Active model selection is unavailable: {}",
                sanitize_runtime_detail(&detail.to_string())
            ),
        }
    }

    pub(crate) fn status_unavailable(detail: impl std::fmt::Display) -> Self {
        Self {
            code: ModelRuntimeStatusErrorCode::StatusUnavailable,
            message: format!(
                "Model runtime status is unavailable: {}",
                sanitize_runtime_detail(&detail.to_string())
            ),
        }
    }
}

impl From<ModelSelectionError> for ModelRuntimeStatusError {
    fn from(value: ModelSelectionError) -> Self {
        ModelRuntimeStatusError::active_selection_unavailable(value.message)
    }
}

impl ModelSelectionError {
    fn empty_model_id() -> Self {
        Self {
            code: ModelSelectionErrorCode::EmptyModelId,
            message: "Model ID cannot be empty.".to_string(),
        }
    }

    fn unknown_model_id(model_id: &str) -> Self {
        Self {
            code: ModelSelectionErrorCode::UnknownModelId,
            message: format!("Model ID '{}' is not in the local catalog.", model_id),
        }
    }

    fn unverified_manifest(model_id: &str) -> Self {
        Self {
            code: ModelSelectionErrorCode::UnverifiedManifest,
            message: format!(
                "Model '{}' is Candidate - Manifest Not Verified and cannot be activated.",
                model_id
            ),
        }
    }

    fn unsupported_provider_state(model_id: &str) -> Self {
        Self {
            code: ModelSelectionErrorCode::UnsupportedProviderState,
            message: format!(
                "Model '{}' is not activatable by the current local llama.cpp provider state.",
                model_id
            ),
        }
    }

    pub(crate) fn persistence_unavailable(detail: impl std::fmt::Display) -> Self {
        Self {
            code: ModelSelectionErrorCode::PersistenceUnavailable,
            message: format!(
                "Active model selection could not be read: {}",
                sanitize_runtime_detail(&detail.to_string())
            ),
        }
    }
}

pub fn list_model_catalog(local_data_dir: &Path) -> Vec<ModelDescriptor> {
    let mut models = Vec::with_capacity(7);
    models.push(gemma_descriptor(local_data_dir));
    models.push(gemma4_e2b_descriptor(local_data_dir));
    models.push(qwen35_4b_descriptor(local_data_dir));
    models.push(qwen35_2b_descriptor(local_data_dir));
    models.extend(candidate_descriptors());
    models
}

pub fn get_active_model_selection(
    cache: &TranslationCache,
    catalog: &[ModelDescriptor],
) -> Result<ActiveModelSelection, ModelSelectionError> {
    let persisted = cache
        .get_active_model_id()
        .map_err(ModelSelectionError::persistence_unavailable)?;
    Ok(resolve_active_model_selection(
        catalog,
        persisted.as_deref(),
    ))
}

pub fn set_active_model_selection(
    cache: &TranslationCache,
    catalog: &[ModelDescriptor],
    model_id: &str,
) -> Result<SetActiveModelResult, ModelSelectionError> {
    let requested = model_id.trim();
    if requested.is_empty() {
        return Err(ModelSelectionError::empty_model_id());
    }

    let model = find_model(catalog, requested)
        .ok_or_else(|| ModelSelectionError::unknown_model_id(requested))?;
    ensure_activatable_model(model)?;

    let current = get_active_model_selection(cache, catalog)?;
    if current.model_id == requested {
        return Ok(SetActiveModelResult {
            selection: current,
            changed: false,
        });
    }

    cache
        .set_active_model_id(requested)
        .map_err(ModelSelectionError::persistence_unavailable)?;
    let selection = get_active_model_selection(cache, catalog)?;
    Ok(SetActiveModelResult {
        selection,
        changed: true,
    })
}

pub fn active_model_selection_from_runtime_identity(
    local_data_dir: &Path,
    catalog: &[ModelDescriptor],
    identity: &runtime::ServerIdentity,
) -> Result<Option<ActiveModelSelection>, ModelRuntimeStatusError> {
    for model in catalog {
        let model_path = runtime::get_installed_model_path_for_id(local_data_dir, &model.model_id)
            .map_err(ModelRuntimeStatusError::status_unavailable)?;
        if model_path == identity.model_path {
            return Ok(Some(active_selection_from_model(
                model,
                ActiveModelSelectionSource::Session,
                None,
            )));
        }
    }
    Ok(None)
}

pub fn find_setup_model<'a>(
    catalog: &'a [ModelDescriptor],
    requested_model_id: Option<&str>,
    fallback_model_id: &str,
) -> Result<&'a ModelDescriptor, ModelSelectionError> {
    let requested = requested_model_id
        .map(str::trim)
        .filter(|model_id| !model_id.is_empty())
        .unwrap_or(fallback_model_id);
    let model = find_model(catalog, requested)
        .ok_or_else(|| ModelSelectionError::unknown_model_id(requested))?;
    ensure_setup_installable_model(model)?;
    Ok(model)
}

pub fn active_model_selection_for_model_id(
    catalog: &[ModelDescriptor],
    model_id: &str,
) -> Result<ActiveModelSelection, ModelSelectionError> {
    let requested = model_id.trim();
    if requested.is_empty() {
        return Err(ModelSelectionError::empty_model_id());
    }

    let model = find_model(catalog, requested)
        .ok_or_else(|| ModelSelectionError::unknown_model_id(requested))?;
    ensure_setup_installable_model(model)?;
    Ok(active_selection_from_model(
        model,
        ActiveModelSelectionSource::Session,
        None,
    ))
}

pub fn runtime_install_spec_for_model(
    model: &ModelDescriptor,
) -> Result<runtime::RuntimeModelInstallSpec, ModelSelectionError> {
    ensure_setup_installable_model(model)?;
    let artifact_url = model
        .artifact_manifest
        .artifact_url
        .as_ref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| ModelSelectionError::unverified_manifest(&model.model_id))?;
    let sha256 = model
        .artifact_manifest
        .sha256
        .as_ref()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| ModelSelectionError::unverified_manifest(&model.model_id))?;
    if model
        .artifact_manifest
        .license
        .as_ref()
        .filter(|value| !value.trim().is_empty())
        .is_none()
    {
        return Err(ModelSelectionError::unverified_manifest(&model.model_id));
    }
    if !model.artifact_manifest.exact_artifact_verified
        || !model.artifact_manifest.launch_parameters_verified
        || !model.artifact_manifest.local_compatibility_verified
        || !model
            .supported_target_languages
            .iter()
            .any(|language| language == THAI)
    {
        return Err(ModelSelectionError::unverified_manifest(&model.model_id));
    }
    Ok(runtime::RuntimeModelInstallSpec {
        model_id: model.model_id.clone(),
        display_name: model.display_name.clone(),
        download_url: artifact_url.clone(),
        sha256: sha256.clone(),
        size_bytes: model.download_size_bytes,
        context_tokens: model
            .context_window_tokens
            .min(runtime::VN_TRANSLATION_CONTEXT_TOKENS),
    })
}

pub async fn get_model_runtime_status(
    local_data_dir: &Path,
    catalog: &[ModelDescriptor],
    active_model: ActiveModelSelection,
    observation: LocalRuntimeObservation,
) -> Result<ModelRuntimeStatus, ModelRuntimeStatusError> {
    let descriptor = find_model(catalog, &active_model.model_id).ok_or_else(|| {
        ModelRuntimeStatusError::active_selection_unavailable(format!(
            "model '{}' is not in the local catalog",
            active_model.model_id
        ))
    })?;
    let installation_state =
        existing_runtime_installation_state(local_data_dir, &descriptor.model_id)
            .map_err(ModelRuntimeStatusError::status_unavailable)?;
    let files_installed = installation_state == ModelInstallationState::Installed;
    let expected_model_path =
        runtime::get_installed_model_path_for_id(local_data_dir, &descriptor.model_id)
            .map_err(ModelRuntimeStatusError::status_unavailable)?;
    let owned_identity_matches = observation
        .owned_server_identity
        .as_ref()
        .map(|identity| identity.model_path == expected_model_path)
        .unwrap_or(false);
    let active_model_verified_for_provider = descriptor.provider_kind
        == ProviderKind::LocalLlamaCpp
        && descriptor.manifest_verification_state
            == ManifestVerificationState::VerifiedProductionManifest;
    let identity_ready =
        files_installed && observation.owned_server_running && owned_identity_matches;
    let (health_probe_attempted, health_probe_error) = match observation.health_probe_result {
        Some(Ok(())) => (true, None),
        Some(Err(error)) => (true, Some(error)),
        None => (false, None),
    };
    let provider_ready = identity_ready && health_probe_attempted && health_probe_error.is_none();
    let health_state = if provider_ready {
        ModelRuntimeHealthState::Healthy
    } else if observation.owned_server_running && (identity_ready || health_probe_attempted) {
        ModelRuntimeHealthState::Failed
    } else {
        ModelRuntimeHealthState::Unknown
    };

    Ok(ModelRuntimeStatus {
        active_model,
        provider_id: LOCAL_LLAMA_PROVIDER_ID.to_string(),
        provider_kind: ProviderKind::LocalLlamaCpp,
        installed_state: if files_installed {
            ModelRuntimeInstalledState::Installed
        } else {
            ModelRuntimeInstalledState::NotInstalled
        },
        active_state: ModelRuntimeActiveState::Active,
        loaded_state: if provider_ready {
            ModelRuntimeLoadedState::Loaded
        } else {
            ModelRuntimeLoadedState::NotLoaded
        },
        running_state: if provider_ready {
            ModelRuntimeRunningState::Running
        } else {
            ModelRuntimeRunningState::NotRunning
        },
        health_state,
        provider_state: if provider_ready {
            ModelRuntimeProviderState::ProviderReady
        } else {
            ModelRuntimeProviderState::ProviderNotReady
        },
        status_detail: runtime_status_detail(
            &descriptor.display_name,
            files_installed,
            observation.owned_server_running,
            owned_identity_matches,
            health_probe_error.as_deref(),
        ),
        diagnostics: ModelRuntimeDiagnostics {
            installation_state,
            active_model_verified_for_provider,
            owned_server_running: observation.owned_server_running,
            owned_server_identity_present: observation.owned_server_identity.is_some(),
            owned_server_model_matches_active: owned_identity_matches,
            health_probe_attempted,
        },
        compute_backend: observation
            .compute_backend
            .filter(|_| observation.owned_server_running && owned_identity_matches),
    })
}

pub fn generation_admission_status(
    runtime_status: &ModelRuntimeStatus,
) -> GenerationAdmissionStatus {
    let decision = if !runtime_status
        .diagnostics
        .active_model_verified_for_provider
    {
        GenerationAdmissionDecision::DeniedActiveModelInvalid
    } else if runtime_status.loaded_state != ModelRuntimeLoadedState::Loaded {
        GenerationAdmissionDecision::DeniedRuntimeNotLoaded
    } else if runtime_status.running_state != ModelRuntimeRunningState::Running {
        GenerationAdmissionDecision::DeniedRuntimeNotRunning
    } else if runtime_status.health_state != ModelRuntimeHealthState::Healthy
        || !runtime_status.diagnostics.health_probe_attempted
    {
        GenerationAdmissionDecision::DeniedHealthNotReady
    } else if runtime_status.provider_state != ModelRuntimeProviderState::ProviderReady {
        GenerationAdmissionDecision::DeniedProviderNotReady
    } else {
        GenerationAdmissionDecision::Admitted
    };
    let admitted = decision == GenerationAdmissionDecision::Admitted;

    GenerationAdmissionStatus {
        decision,
        admitted,
        active_model: runtime_status.active_model.clone(),
        provider_id: runtime_status.provider_id.clone(),
        provider_kind: runtime_status.provider_kind,
        loaded_state: runtime_status.loaded_state,
        running_state: runtime_status.running_state,
        health_state: runtime_status.health_state,
        provider_state: runtime_status.provider_state,
        generation_in_flight: false,
        status_detail: generation_admission_detail(decision),
    }
}

fn generation_admission_detail(decision: GenerationAdmissionDecision) -> String {
    match decision {
        GenerationAdmissionDecision::Admitted => {
            "K3 read-only status admits generation for the active local model.".to_string()
        }
        GenerationAdmissionDecision::DeniedActiveModelInvalid => {
            "Active model is not verified for the current local provider.".to_string()
        }
        GenerationAdmissionDecision::DeniedRuntimeNotLoaded => {
            "Active model is selected, but no local runtime is loaded.".to_string()
        }
        GenerationAdmissionDecision::DeniedRuntimeNotRunning => {
            "Active model is loaded state-wise, but the local runtime is not running.".to_string()
        }
        GenerationAdmissionDecision::DeniedHealthNotReady => {
            "Local runtime health is not proven healthy for generation.".to_string()
        }
        GenerationAdmissionDecision::DeniedProviderNotReady => {
            "Local provider is not ready for generation.".to_string()
        }
    }
}

fn runtime_status_detail(
    display_name: &str,
    files_installed: bool,
    owned_server_running: bool,
    owned_identity_matches: bool,
    health_probe_error: Option<&str>,
) -> String {
    if !files_installed {
        return format!(
            "{} / llama.cpp files are not installed in the local runtime directory.",
            display_name
        );
    }
    if owned_server_running && owned_identity_matches {
        if let Some(error) = health_probe_error {
            return format!(
                "Existing {} / llama.cpp runtime matches the active catalog entry, but health probe failed: {}",
                display_name,
                sanitize_runtime_detail(error)
            );
        }
        return format!(
            "Existing {} / llama.cpp runtime is owned by Kotone, matches the active catalog entry, and passed the local health probe.",
            display_name
        );
    }
    if owned_server_running {
        return "A local runtime process is present, but ownership or active-model identity is not verified.".to_string();
    }
    format!(
        "{} / llama.cpp files are installed, but no owned runtime process is loaded or running.",
        display_name
    )
}

fn resolve_active_model_selection(
    catalog: &[ModelDescriptor],
    persisted_model_id: Option<&str>,
) -> ActiveModelSelection {
    if let Some(model_id) = persisted_model_id {
        if let Some(model) = find_model(catalog, model_id) {
            if model.manifest_verification_state
                == ManifestVerificationState::VerifiedProductionManifest
                && model.provider_kind == ProviderKind::LocalLlamaCpp
            {
                return active_selection_from_model(
                    model,
                    ActiveModelSelectionSource::Persisted,
                    None,
                );
            }

            let reason = if model.manifest_verification_state
                == ManifestVerificationState::CandidateManifestNotVerified
            {
                ActiveModelFallbackReason::PersistedManifestNotVerified {
                    persisted_model_id: model_id.to_string(),
                }
            } else {
                ActiveModelFallbackReason::PersistedProviderUnsupported {
                    persisted_model_id: model_id.to_string(),
                }
            };
            return default_active_selection(catalog, Some(reason));
        }

        return default_active_selection(
            catalog,
            Some(ActiveModelFallbackReason::PersistedModelUnknown {
                persisted_model_id: model_id.to_string(),
            }),
        );
    }

    default_active_selection(catalog, None)
}

fn default_active_selection(
    catalog: &[ModelDescriptor],
    fallback_reason: Option<ActiveModelFallbackReason>,
) -> ActiveModelSelection {
    let model = find_model(catalog, runtime::DEFAULT_MODEL_ID)
        .or_else(|| catalog.first())
        .expect("model catalog must contain at least Gemma");
    active_selection_from_model(
        model,
        if fallback_reason.is_some() {
            ActiveModelSelectionSource::DefaultFallback
        } else {
            ActiveModelSelectionSource::Default
        },
        fallback_reason,
    )
}

fn active_selection_from_model(
    model: &ModelDescriptor,
    source: ActiveModelSelectionSource,
    fallback_reason: Option<ActiveModelFallbackReason>,
) -> ActiveModelSelection {
    ActiveModelSelection {
        model_id: model.model_id.clone(),
        display_name: model.display_name.clone(),
        provider_id: model.provider_id.clone(),
        provider_kind: model.provider_kind,
        source,
        fallback_reason,
    }
}

fn ensure_activatable_model(model: &ModelDescriptor) -> Result<(), ModelSelectionError> {
    if model.manifest_verification_state == ManifestVerificationState::CandidateManifestNotVerified
    {
        return Err(ModelSelectionError::unverified_manifest(&model.model_id));
    }
    if model.provider_kind != ProviderKind::LocalLlamaCpp {
        return Err(ModelSelectionError::unsupported_provider_state(
            &model.model_id,
        ));
    }
    Ok(())
}

fn ensure_setup_installable_model(model: &ModelDescriptor) -> Result<(), ModelSelectionError> {
    if model.manifest_verification_state != ManifestVerificationState::VerifiedProductionManifest
        || model.installability_state != ModelInstallabilityState::ExistingSetupFlowAvailable
    {
        return Err(ModelSelectionError::unverified_manifest(&model.model_id));
    }
    if model.provider_kind != ProviderKind::LocalLlamaCpp {
        return Err(ModelSelectionError::unsupported_provider_state(
            &model.model_id,
        ));
    }
    Ok(())
}

fn find_model<'a>(catalog: &'a [ModelDescriptor], model_id: &str) -> Option<&'a ModelDescriptor> {
    catalog.iter().find(|model| model.model_id == model_id)
}

fn gemma_descriptor(local_data_dir: &Path) -> ModelDescriptor {
    let installation_state =
        existing_runtime_installation_state(local_data_dir, runtime::DEFAULT_MODEL_ID)
            .unwrap_or(ModelInstallationState::ManifestNotVerified);
    ModelDescriptor {
        model_id: runtime::DEFAULT_MODEL_ID.to_string(),
        display_name: runtime::DEFAULT_MODEL_DISPLAY_NAME.to_string(),
        provider_id: LOCAL_LLAMA_PROVIDER_ID.to_string(),
        provider_kind: ProviderKind::LocalLlamaCpp,
        model_family: "gemma-4".to_string(),
        artifact_format: "gguf".to_string(),
        quantization: "Q4_K_M".to_string(),
        recommended_use:
            "recommended local VN translation: best Thai quality here, runs fully on a 4 GB+ GPU"
                .to_string(),
        capabilities: local_translation_capabilities(),
        download_size_bytes: Some(runtime::DEFAULT_MODEL_SIZE_BYTES),
        installed_size_estimate_bytes: Some(runtime::DEFAULT_MODEL_SIZE_BYTES),
        minimum_memory_mb: Some(GEMMA4_E4B_MINIMUM_MEMORY_MB),
        supported_target_languages: vec![
            THAI.to_string(),
            "en".to_string(),
            "ja".to_string(),
            "zh-Hans".to_string(),
            "zh-Hant".to_string(),
            "ko".to_string(),
        ],
        context_window_tokens: runtime::DEFAULT_MODEL_CONTEXT_TOKENS,
        min_recommended_context_for_vn: runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN,
        known_limitations: vec![ModelLimitation::HighResourceRequirement {
            ram_estimate_mb: GEMMA4_E4B_MINIMUM_MEMORY_MB,
        }],
        manifest_verification_state: ManifestVerificationState::VerifiedProductionManifest,
        installability_state: ModelInstallabilityState::ExistingSetupFlowAvailable,
        installation_state,
        artifact_manifest: ModelArtifactManifest {
            artifact_url: Some(runtime::DEFAULT_MODEL_DOWNLOAD_URL.to_string()),
            sha256: Some(runtime::DEFAULT_MODEL_SHA256.to_string()),
            license: Some(runtime::DEFAULT_MODEL_LICENSE.to_string()),
            exact_artifact_verified: true,
            launch_parameters_verified: true,
            local_compatibility_verified: true,
        },
        runtime_launch_parameters: local_runtime_launch_parameters(
            runtime::DEFAULT_MODEL_ID,
            runtime::DEFAULT_MODEL_CONTEXT_TOKENS,
        ),
        notes: vec![
            "Verified from pinned unsloth HF metadata (commit e94c24b0, published before llama.cpp b9839); size and SHA-256 rechecked 2026-11-14."
                .to_string(),
            "Tested on the b9839 Vulkan runtime with the app's GPU launch flags: fully offloaded on a 4 GB GPU, about 3.2 GB VRAM at 8192 context."
                .to_string(),
            "Highest Thai translation score of the catalog models (SEA-HELM Thai, English-Thai); slower than the 2B options on CPU-only machines."
                .to_string(),
            "Model supports 128k context; local runtime launch is capped to 8192 tokens for bounded VN translation latency."
                .to_string(),
        ],
    }
}

fn gemma4_e2b_descriptor(local_data_dir: &Path) -> ModelDescriptor {
    let installation_state =
        existing_runtime_installation_state(local_data_dir, GEMMA4_E2B_MODEL_ID)
            .unwrap_or(ModelInstallationState::ManifestNotVerified);
    ModelDescriptor {
        model_id: GEMMA4_E2B_MODEL_ID.to_string(),
        display_name: GEMMA4_E2B_DISPLAY_NAME.to_string(),
        provider_id: LOCAL_LLAMA_PROVIDER_ID.to_string(),
        provider_kind: ProviderKind::LocalLlamaCpp,
        model_family: "gemma-4".to_string(),
        artifact_format: "gguf".to_string(),
        quantization: "Q4_K_M".to_string(),
        recommended_use: "smaller Gemma 4 option for low-memory and CPU-only machines".to_string(),
        capabilities: local_translation_capabilities(),
        download_size_bytes: Some(GEMMA4_E2B_SIZE_BYTES),
        installed_size_estimate_bytes: Some(GEMMA4_E2B_SIZE_BYTES),
        minimum_memory_mb: Some(4096),
        supported_target_languages: vec![
            THAI.to_string(),
            "en".to_string(),
            "ja".to_string(),
            "zh-Hans".to_string(),
            "zh-Hant".to_string(),
            "ko".to_string(),
        ],
        context_window_tokens: GEMMA4_CONTEXT_TOKENS,
        min_recommended_context_for_vn: runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN,
        known_limitations: Vec::new(),
        manifest_verification_state: ManifestVerificationState::VerifiedProductionManifest,
        installability_state: ModelInstallabilityState::ExistingSetupFlowAvailable,
        installation_state,
        artifact_manifest: ModelArtifactManifest {
            artifact_url: Some(GEMMA4_E2B_DOWNLOAD_URL.to_string()),
            sha256: Some(GEMMA4_E2B_SHA256.to_string()),
            license: Some(GEMMA4_LICENSE.to_string()),
            exact_artifact_verified: true,
            launch_parameters_verified: true,
            local_compatibility_verified: true,
        },
        runtime_launch_parameters: local_runtime_launch_parameters(
            GEMMA4_E2B_MODEL_ID,
            GEMMA4_CONTEXT_TOKENS,
        ),
        notes: vec![
            "Previous default model; keeps its model id so existing installs and selections still work."
                .to_string(),
            "Model supports 128k context; local runtime launch is capped to 8192 tokens for bounded VN translation latency."
                .to_string(),
        ],
    }
}

fn qwen35_2b_descriptor(local_data_dir: &Path) -> ModelDescriptor {
    let installation_state =
        existing_runtime_installation_state(local_data_dir, QWEN35_2B_MODEL_ID)
            .unwrap_or(ModelInstallationState::ManifestNotVerified);
    ModelDescriptor {
        model_id: QWEN35_2B_MODEL_ID.to_string(),
        display_name: QWEN35_2B_DISPLAY_NAME.to_string(),
        provider_id: LOCAL_LLAMA_PROVIDER_ID.to_string(),
        provider_kind: ProviderKind::LocalLlamaCpp,
        model_family: "qwen3.5".to_string(),
        artifact_format: "gguf".to_string(),
        quantization: "Q4_K_M".to_string(),
        recommended_use: "compact Qwen3.5 local VN translation with long-context text support"
            .to_string(),
        capabilities: local_translation_capabilities(),
        download_size_bytes: Some(QWEN35_2B_SIZE_BYTES),
        installed_size_estimate_bytes: Some(QWEN35_2B_SIZE_BYTES),
        minimum_memory_mb: Some(3072),
        supported_target_languages: vec![
            THAI.to_string(),
            "en".to_string(),
            "ja".to_string(),
            "zh-Hans".to_string(),
            "zh-Hant".to_string(),
            "ko".to_string(),
        ],
        context_window_tokens: QWEN35_CONTEXT_TOKENS,
        min_recommended_context_for_vn: runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN,
        known_limitations: vec![ModelLimitation::HighResourceRequirement {
            ram_estimate_mb: 3072,
        }],
        manifest_verification_state: ManifestVerificationState::VerifiedProductionManifest,
        installability_state: ModelInstallabilityState::ExistingSetupFlowAvailable,
        installation_state,
        artifact_manifest: ModelArtifactManifest {
            artifact_url: Some(QWEN35_2B_DOWNLOAD_URL.to_string()),
            sha256: Some(QWEN35_2B_SHA256.to_string()),
            license: Some(QWEN35_LICENSE.to_string()),
            exact_artifact_verified: true,
            launch_parameters_verified: true,
            local_compatibility_verified: true,
        },
        runtime_launch_parameters: local_runtime_launch_parameters(
            QWEN35_2B_MODEL_ID,
            QWEN35_CONTEXT_TOKENS,
        ),
        notes: vec![
            "Verified from pinned lmstudio-community HF metadata (2026-06-29).".to_string(),
            "Smallest Qwen3.5 option here — 1.2 GB, lowest memory footprint (~3 GB RAM)."
                .to_string(),
            "Model supports 262k context; local runtime launch is capped to 8192 tokens for bounded VN translation latency."
                .to_string(),
        ],
    }
}

fn qwen35_4b_descriptor(local_data_dir: &Path) -> ModelDescriptor {
    let installation_state =
        existing_runtime_installation_state(local_data_dir, QWEN35_4B_MODEL_ID)
            .unwrap_or(ModelInstallationState::ManifestNotVerified);
    ModelDescriptor {
        model_id: QWEN35_4B_MODEL_ID.to_string(),
        display_name: QWEN35_4B_DISPLAY_NAME.to_string(),
        provider_id: LOCAL_LLAMA_PROVIDER_ID.to_string(),
        provider_kind: ProviderKind::LocalLlamaCpp,
        model_family: "qwen3.5".to_string(),
        artifact_format: "gguf".to_string(),
        quantization: "Q4_K_M".to_string(),
        recommended_use: "strong Qwen3.5 local VN translation with better long-context coverage"
            .to_string(),
        capabilities: local_translation_capabilities(),
        download_size_bytes: Some(QWEN35_4B_SIZE_BYTES),
        installed_size_estimate_bytes: Some(QWEN35_4B_SIZE_BYTES),
        minimum_memory_mb: Some(6144),
        supported_target_languages: vec![
            THAI.to_string(),
            "en".to_string(),
            "ja".to_string(),
            "zh-Hans".to_string(),
            "zh-Hant".to_string(),
            "ko".to_string(),
        ],
        context_window_tokens: QWEN35_CONTEXT_TOKENS,
        min_recommended_context_for_vn: runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN,
        known_limitations: vec![ModelLimitation::HighResourceRequirement {
            ram_estimate_mb: 6144,
        }],
        manifest_verification_state: ManifestVerificationState::VerifiedProductionManifest,
        installability_state: ModelInstallabilityState::ExistingSetupFlowAvailable,
        installation_state,
        artifact_manifest: ModelArtifactManifest {
            artifact_url: Some(QWEN35_4B_DOWNLOAD_URL.to_string()),
            sha256: Some(QWEN35_4B_SHA256.to_string()),
            license: Some(QWEN35_LICENSE.to_string()),
            exact_artifact_verified: true,
            launch_parameters_verified: true,
            local_compatibility_verified: true,
        },
        runtime_launch_parameters: local_runtime_launch_parameters(
            QWEN35_4B_MODEL_ID,
            QWEN35_CONTEXT_TOKENS,
        ),
        notes: vec![
            "Verified from the same pinned lmstudio-community HF source as the 2B build (2026-06-29)."
                .to_string(),
            "Largest Qwen3.5 option here — 2.6 GB, best quality of the two at higher RAM cost (~6 GB)."
                .to_string(),
            "Model supports 262k context; local runtime launch is capped to 8192 tokens for bounded VN translation latency."
                .to_string(),
            "Pinned llama.cpp b9839 runtime manifest; selected-model UI status requires this exact model loaded first."
                .to_string(),
        ],
    }
}

fn candidate_descriptors() -> Vec<ModelDescriptor> {
    vec![
        candidate_descriptor(
            "phi-4-mini-3-8b-q4-k-m",
            "Phi-4-mini 3.8B Q4_K_M",
            "phi-4-mini",
            "permissive-license local candidate",
            Some(2_500_000_000),
            Some(4096),
            vec![THAI, "ja", "en"],
            131_072,
            vec![ModelLimitation::UnverifiedArtifact],
            vec!["Candidate - Manifest Not Verified: exact artifact URL, SHA-256, license, launch params, and local compatibility are not verified in current source."],
        ),
        candidate_descriptor(
            "granite-4-1-3b-q4-k-m",
            "Granite 4.1 3B Q4_K_M",
            "granite-4.1",
            "JP/EN-only candidate; not suitable for Thai output",
            Some(2_100_000_000),
            Some(4096),
            vec!["ja", "en"],
            131_072,
            vec![
                ModelLimitation::UnverifiedArtifact,
                ModelLimitation::TargetLanguageNotSupported {
                    language: THAI.to_string(),
                },
            ],
            vec!["Candidate - Manifest Not Verified and Thai output is not listed as supported."],
        ),
    ]
}

fn candidate_descriptor(
    model_id: &str,
    display_name: &str,
    model_family: &str,
    recommended_use: &str,
    installed_size_estimate_bytes: Option<u64>,
    minimum_memory_mb: Option<u32>,
    supported_target_languages: Vec<&str>,
    context_window_tokens: u32,
    known_limitations: Vec<ModelLimitation>,
    notes: Vec<&str>,
) -> ModelDescriptor {
    ModelDescriptor {
        model_id: model_id.to_string(),
        display_name: display_name.to_string(),
        provider_id: LOCAL_LLAMA_PROVIDER_ID.to_string(),
        provider_kind: ProviderKind::LocalLlamaCpp,
        model_family: model_family.to_string(),
        artifact_format: "gguf".to_string(),
        quantization: "Q4_K_M".to_string(),
        recommended_use: recommended_use.to_string(),
        capabilities: local_translation_capabilities(),
        download_size_bytes: None,
        installed_size_estimate_bytes,
        minimum_memory_mb,
        supported_target_languages: supported_target_languages
            .into_iter()
            .map(str::to_string)
            .collect(),
        context_window_tokens,
        min_recommended_context_for_vn: runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN,
        known_limitations,
        manifest_verification_state: ManifestVerificationState::CandidateManifestNotVerified,
        installability_state: ModelInstallabilityState::DisabledCandidateManifestNotVerified,
        installation_state: ModelInstallationState::ManifestNotVerified,
        artifact_manifest: ModelArtifactManifest {
            artifact_url: None,
            sha256: None,
            license: None,
            exact_artifact_verified: false,
            launch_parameters_verified: false,
            local_compatibility_verified: false,
        },
        runtime_launch_parameters: Vec::new(),
        notes: notes.into_iter().map(str::to_string).collect(),
    }
}

fn local_runtime_launch_parameters(model_id: &str, native_context_tokens: u32) -> Vec<String> {
    vec![
        "llama-server.exe".to_string(),
        format!("-m <app-local-data>/ai_runtime/models/{model_id}/{model_id}.gguf"),
        "--host 127.0.0.1".to_string(),
        "--port <dynamic 11435-11445>".to_string(),
        "--api-key <ephemeral-session-token>".to_string(),
        "-np 1".to_string(),
        format!(
            "-c {}",
            native_context_tokens.min(runtime::VN_TRANSLATION_CONTEXT_TOKENS)
        ),
        "GPU: -dev <detected discrete Vulkan GPU> -ngl 999 --fit on -fa auto".to_string(),
        format!(
            "CPU: -dev none --threads <logical processors, at most {}>",
            runtime::LLAMA_SERVER_TRANSLATION_THREADS
        ),
    ]
}

fn local_translation_capabilities() -> ModelCapabilities {
    ModelCapabilities {
        text_generation: true,
        translation: true,
        local_only: true,
    }
}

fn existing_runtime_installation_state(
    local_data_dir: &Path,
    model_id: &str,
) -> Result<ModelInstallationState, String> {
    let server = runtime::get_server_path(local_data_dir);
    let model = runtime::get_installed_model_path_for_id(local_data_dir, model_id)?;
    Ok(
        match (
            runtime::is_readable_regular_file(&server),
            runtime::is_readable_regular_file(&model),
        ) {
            (true, true) => ModelInstallationState::Installed,
            (false, true) => ModelInstallationState::RuntimeMissing,
            (true, false) => ModelInstallationState::ModelMissing,
            (false, false) => ModelInstallationState::NotInstalled,
        },
    )
}

fn sanitize_runtime_detail(detail: &str) -> String {
    detail.replace('\r', " ").replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    fn temp_active_model_db_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "kotone-model-catalog-{}-{}.sqlite",
            name,
            std::process::id()
        ))
    }

    fn temp_runtime_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "kotone-model-catalog-runtime-{}-{}",
            name,
            std::process::id()
        ))
    }

    fn cleanup_active_model_db(path: &Path) {
        let _ = fs::remove_file(path);
    }

    fn cleanup_runtime_dir(path: &Path) {
        let _ = fs::remove_dir_all(path);
    }

    fn write_server_marker(path: &Path) {
        let server_path = runtime::get_server_path(path);
        fs::create_dir_all(server_path.parent().expect("server parent"))
            .expect("create engine dir");
        fs::write(server_path, b"server").expect("write server marker");
    }

    fn write_runtime_markers(path: &Path) {
        write_server_marker(path);
        let model_path = runtime::get_model_path(path);
        fs::create_dir_all(model_path.parent().expect("model parent")).expect("create model dir");
        fs::write(model_path, b"model").expect("write model marker");
    }

    fn write_runtime_markers_for_model(path: &Path, model_id: &str) {
        write_server_marker(path);
        let model_path = runtime::get_model_path_for_id(path, model_id).expect("model path");
        fs::create_dir_all(model_path.parent().expect("model parent")).expect("create model dir");
        fs::write(model_path, b"model").expect("write model marker");
    }

    fn test_gpu_compute_backend() -> ComputeBackendStatus {
        ComputeBackendStatus::for_device(&crate::translator::compute_backend::ComputeDevice::Gpu {
            device_id: "Vulkan1".to_string(),
            device_name: "NVIDIA GeForce GTX 1650 with Max-Q Design".to_string(),
        })
    }

    fn inactive_observation() -> LocalRuntimeObservation {
        LocalRuntimeObservation {
            owned_server_running: false,
            owned_server_identity: None,
            health_probe_result: None,
            compute_backend: None,
        }
    }

    fn ready_runtime_status_with_health_probe(health_probe_attempted: bool) -> ModelRuntimeStatus {
        let cache = TranslationCache::new_in_memory().expect("create cache");
        let catalog = list_model_catalog(Path::new("missing"));
        let active = get_active_model_selection(&cache, &catalog).expect("active selection");
        ModelRuntimeStatus {
            active_model: active,
            provider_id: LOCAL_LLAMA_PROVIDER_ID.to_string(),
            provider_kind: ProviderKind::LocalLlamaCpp,
            installed_state: ModelRuntimeInstalledState::Installed,
            active_state: ModelRuntimeActiveState::Active,
            loaded_state: ModelRuntimeLoadedState::Loaded,
            running_state: ModelRuntimeRunningState::Running,
            health_state: ModelRuntimeHealthState::Healthy,
            provider_state: ModelRuntimeProviderState::ProviderReady,
            status_detail: "Runtime is ready for generation.".to_string(),
            diagnostics: ModelRuntimeDiagnostics {
                installation_state: ModelInstallationState::Installed,
                active_model_verified_for_provider: true,
                owned_server_running: true,
                owned_server_identity_present: true,
                owned_server_model_matches_active: true,
                health_probe_attempted,
            },
            compute_backend: None,
        }
    }

    #[test]
    fn gemma_catalog_entry_uses_verified_runtime_manifest_and_limitations() {
        let catalog = list_model_catalog(Path::new("missing"));
        let gemma = catalog
            .iter()
            .find(|model| model.model_id == runtime::DEFAULT_MODEL_ID)
            .expect("default Gemma descriptor");

        assert_eq!(
            gemma.manifest_verification_state,
            ManifestVerificationState::VerifiedProductionManifest
        );
        assert_eq!(
            gemma.installability_state,
            ModelInstallabilityState::ExistingSetupFlowAvailable
        );
        assert_eq!(
            gemma.artifact_manifest.artifact_url.as_deref(),
            Some(runtime::DEFAULT_MODEL_DOWNLOAD_URL)
        );
        assert_eq!(
            gemma.artifact_manifest.sha256.as_deref(),
            Some(runtime::DEFAULT_MODEL_SHA256)
        );
        assert_eq!(
            gemma.artifact_manifest.license.as_deref(),
            Some(runtime::DEFAULT_MODEL_LICENSE)
        );
        assert!(gemma.artifact_manifest.exact_artifact_verified);
        assert!(gemma.artifact_manifest.launch_parameters_verified);
        assert!(gemma.artifact_manifest.local_compatibility_verified);
        assert!(gemma
            .supported_target_languages
            .iter()
            .any(|language| language == THAI));
        assert_eq!(
            gemma.context_window_tokens,
            runtime::DEFAULT_MODEL_CONTEXT_TOKENS
        );
        assert_eq!(
            gemma.min_recommended_context_for_vn,
            runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN
        );
        assert!(!gemma.known_limitations.iter().any(|limitation| {
            matches!(limitation, ModelLimitation::ContextWindowTooSmall { .. })
        }));
        assert_eq!(
            runtime_install_spec_for_model(gemma)
                .expect("gemma install spec")
                .context_tokens,
            runtime::VN_TRANSLATION_CONTEXT_TOKENS
        );
        assert!(gemma
            .runtime_launch_parameters
            .contains(&format!("-c {}", runtime::VN_TRANSLATION_CONTEXT_TOKENS)));
    }

    #[test]
    fn existing_gemma_installation_state_requires_server_and_model_files() {
        let temp = temp_runtime_dir("install-state");
        cleanup_runtime_dir(&temp);

        let missing = gemma_descriptor(&temp);
        assert_eq!(
            missing.installation_state,
            ModelInstallationState::NotInstalled
        );

        write_runtime_markers(&temp);
        let installed = gemma_descriptor(&temp);
        assert_eq!(
            installed.installation_state,
            ModelInstallationState::Installed
        );

        cleanup_runtime_dir(&temp);
    }

    #[test]
    fn qwen35_2b_catalog_entry_uses_verified_runtime_manifest() {
        let catalog = list_model_catalog(Path::new("missing"));
        let qwen = catalog
            .iter()
            .find(|model| model.model_id == QWEN35_2B_MODEL_ID)
            .expect("Qwen3.5 2B descriptor");

        assert_eq!(
            qwen.manifest_verification_state,
            ManifestVerificationState::VerifiedProductionManifest
        );
        assert_eq!(
            qwen.installability_state,
            ModelInstallabilityState::ExistingSetupFlowAvailable
        );
        assert_eq!(
            qwen.artifact_manifest.artifact_url.as_deref(),
            Some(QWEN35_2B_DOWNLOAD_URL)
        );
        assert_eq!(
            qwen.artifact_manifest.sha256.as_deref(),
            Some(QWEN35_2B_SHA256)
        );
        assert_eq!(
            qwen.artifact_manifest.license.as_deref(),
            Some(QWEN35_LICENSE)
        );
        assert!(qwen.artifact_manifest.exact_artifact_verified);
        assert!(qwen.artifact_manifest.launch_parameters_verified);
        assert!(qwen.artifact_manifest.local_compatibility_verified);
        assert!(qwen
            .supported_target_languages
            .iter()
            .any(|language| language == THAI));
        assert!(qwen.context_window_tokens >= runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN);
        assert!(!qwen
            .known_limitations
            .iter()
            .any(|limitation| matches!(limitation, ModelLimitation::UnverifiedArtifact)));
    }

    #[test]
    fn qwen35_4b_catalog_entry_uses_verified_runtime_manifest() {
        let catalog = list_model_catalog(Path::new("missing"));
        let qwen35 = catalog
            .iter()
            .find(|model| model.model_id == QWEN35_4B_MODEL_ID)
            .expect("Qwen3.5 4B descriptor");

        assert_eq!(
            qwen35.manifest_verification_state,
            ManifestVerificationState::VerifiedProductionManifest
        );
        assert_eq!(
            qwen35.installability_state,
            ModelInstallabilityState::ExistingSetupFlowAvailable
        );
        assert_eq!(
            qwen35.artifact_manifest.artifact_url.as_deref(),
            Some(QWEN35_4B_DOWNLOAD_URL)
        );
        assert_eq!(
            qwen35.artifact_manifest.sha256.as_deref(),
            Some(QWEN35_4B_SHA256)
        );
        assert_eq!(
            qwen35.artifact_manifest.license.as_deref(),
            Some(QWEN35_LICENSE)
        );
        assert!(qwen35.artifact_manifest.exact_artifact_verified);
        assert!(qwen35.artifact_manifest.launch_parameters_verified);
        assert!(qwen35.artifact_manifest.local_compatibility_verified);
        assert!(qwen35
            .supported_target_languages
            .iter()
            .any(|language| language == THAI));
        assert!(qwen35.context_window_tokens >= runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN);
        assert!(!qwen35
            .known_limitations
            .iter()
            .any(|limitation| matches!(limitation, ModelLimitation::UnverifiedArtifact)));
        assert!(qwen35.notes.iter().any(|note| note.contains("b9839")));
        assert!(qwen35
            .notes
            .iter()
            .any(|note| note.contains("selected-model UI status")));
    }

    #[test]
    fn verified_qwen35_2b_installation_state_uses_qwen35_model_file() {
        let temp = temp_runtime_dir("qwen35-install-state");
        cleanup_runtime_dir(&temp);

        write_runtime_markers_for_model(&temp, QWEN35_2B_MODEL_ID);
        let catalog = list_model_catalog(&temp);
        let qwen = catalog
            .iter()
            .find(|model| model.model_id == QWEN35_2B_MODEL_ID)
            .expect("Qwen3.5 2B descriptor");
        let gemma = catalog
            .iter()
            .find(|model| model.model_id == runtime::DEFAULT_MODEL_ID)
            .expect("Gemma descriptor");

        assert_eq!(qwen.installation_state, ModelInstallationState::Installed);
        assert_eq!(
            gemma.installation_state,
            ModelInstallationState::ModelMissing
        );

        cleanup_runtime_dir(&temp);
    }

    #[test]
    fn qwen35_2b_installation_state_rejects_missing_or_empty_model_file() {
        let temp = temp_runtime_dir("qwen35-missing-or-empty-model");
        cleanup_runtime_dir(&temp);
        write_server_marker(&temp);

        let missing_catalog = list_model_catalog(&temp);
        let missing_qwen = missing_catalog
            .iter()
            .find(|model| model.model_id == QWEN35_2B_MODEL_ID)
            .expect("Qwen3.5 2B descriptor");
        assert_eq!(
            missing_qwen.installation_state,
            ModelInstallationState::ModelMissing
        );

        let model_path =
            runtime::get_model_path_for_id(&temp, QWEN35_2B_MODEL_ID).expect("model path");
        fs::create_dir_all(model_path.parent().expect("model parent")).expect("create model dir");
        fs::write(&model_path, b"").expect("write empty model marker");

        let empty_catalog = list_model_catalog(&temp);
        let empty_qwen = empty_catalog
            .iter()
            .find(|model| model.model_id == QWEN35_2B_MODEL_ID)
            .expect("Qwen3.5 2B descriptor");
        assert_eq!(
            empty_qwen.installation_state,
            ModelInstallationState::ModelMissing
        );

        cleanup_runtime_dir(&temp);
    }

    #[test]
    fn verified_qwen35_4b_installation_state_uses_qwen35_model_file() {
        let temp = temp_runtime_dir("qwen35-4b-install-state");
        cleanup_runtime_dir(&temp);

        write_runtime_markers_for_model(&temp, QWEN35_4B_MODEL_ID);
        let catalog = list_model_catalog(&temp);
        let qwen35 = catalog
            .iter()
            .find(|model| model.model_id == QWEN35_4B_MODEL_ID)
            .expect("Qwen3.5 4B descriptor");
        let gemma = catalog
            .iter()
            .find(|model| model.model_id == runtime::DEFAULT_MODEL_ID)
            .expect("Gemma descriptor");

        assert_eq!(qwen35.installation_state, ModelInstallationState::Installed);
        assert_eq!(
            gemma.installation_state,
            ModelInstallationState::ModelMissing
        );

        cleanup_runtime_dir(&temp);
    }

    #[test]
    fn gemma_e4b_is_the_first_default_and_the_previous_e2b_default_stays_installable() {
        let catalog = list_model_catalog(Path::new("missing"));
        assert_eq!(catalog[0].model_id, runtime::DEFAULT_MODEL_ID);
        assert_eq!(runtime::DEFAULT_MODEL_ID, "gemma-4-E4B-it-Q4_K_M");
        assert_eq!(
            default_active_selection(&catalog, None).model_id,
            runtime::DEFAULT_MODEL_ID
        );

        let e2b = find_model(&catalog, GEMMA4_E2B_MODEL_ID).expect("Gemma 4 E2B descriptor");
        let spec = runtime_install_spec_for_model(e2b).expect("E2B stays installable");
        assert_eq!(spec.model_id, "gemma-4-E2B-it-Q4_K_M");
        assert_eq!(spec.sha256, GEMMA4_E2B_SHA256);
        assert_eq!(spec.size_bytes, Some(GEMMA4_E2B_SIZE_BYTES));
        assert_eq!(spec.context_tokens, runtime::VN_TRANSLATION_CONTEXT_TOKENS);
        assert!(spec.download_url.contains("/resolve/ecc8b33b"));
        assert_ne!(spec.sha256, runtime::DEFAULT_MODEL_SHA256);
    }

    #[test]
    fn at_least_two_installable_local_models_are_available() {
        let catalog = list_model_catalog(Path::new("missing"));
        let installable: Vec<_> = catalog
            .iter()
            .filter(|model| {
                model.provider_kind == ProviderKind::LocalLlamaCpp
                    && model.manifest_verification_state
                        == ManifestVerificationState::VerifiedProductionManifest
                    && model.installability_state
                        == ModelInstallabilityState::ExistingSetupFlowAvailable
            })
            .collect();

        assert!(installable
            .iter()
            .any(|model| model.model_id == runtime::DEFAULT_MODEL_ID));
        assert!(installable.iter().any(|model| {
            model.model_id != runtime::DEFAULT_MODEL_ID
                && model
                    .supported_target_languages
                    .iter()
                    .any(|lang| lang == THAI)
                && model.context_window_tokens >= runtime::MIN_RECOMMENDED_CONTEXT_FOR_VN
                && model.artifact_manifest.artifact_url.is_some()
                && model.artifact_manifest.sha256.is_some()
                && model.artifact_manifest.license.is_some()
        }));
    }

    #[test]
    fn all_remaining_unverified_candidates_are_disabled_until_manifest_verified() {
        let catalog = list_model_catalog(Path::new("missing"));
        let candidates: Vec<_> = catalog
            .iter()
            .filter(|model| {
                model.manifest_verification_state
                    == ManifestVerificationState::CandidateManifestNotVerified
            })
            .collect();

        assert_eq!(candidates.len(), 2);
        for candidate in candidates {
            assert_eq!(
                candidate.manifest_verification_state,
                ManifestVerificationState::CandidateManifestNotVerified
            );
            assert_eq!(
                candidate.installability_state,
                ModelInstallabilityState::DisabledCandidateManifestNotVerified
            );
            assert_eq!(
                candidate.installation_state,
                ModelInstallationState::ManifestNotVerified
            );
            assert!(candidate.artifact_manifest.artifact_url.is_none());
            assert!(candidate.artifact_manifest.sha256.is_none());
            assert!(candidate.artifact_manifest.license.is_none());
            assert!(!candidate.artifact_manifest.exact_artifact_verified);
            assert!(!candidate.artifact_manifest.launch_parameters_verified);
            assert!(!candidate.artifact_manifest.local_compatibility_verified);
            assert!(candidate.runtime_launch_parameters.is_empty());
            assert!(candidate
                .known_limitations
                .iter()
                .any(|limitation| matches!(limitation, ModelLimitation::UnverifiedArtifact)));
        }
    }

    #[test]
    fn setup_model_resolver_accepts_verified_gemma() {
        let catalog = list_model_catalog(Path::new("missing"));

        let model = find_setup_model(
            &catalog,
            Some(runtime::DEFAULT_MODEL_ID),
            runtime::DEFAULT_MODEL_ID,
        )
        .expect("Gemma setup model");

        assert_eq!(model.model_id, runtime::DEFAULT_MODEL_ID);
        assert_eq!(
            model.installability_state,
            ModelInstallabilityState::ExistingSetupFlowAvailable
        );
    }

    #[test]
    fn setup_model_resolver_accepts_verified_qwen35_2b() {
        let catalog = list_model_catalog(Path::new("missing"));

        let model = find_setup_model(
            &catalog,
            Some(QWEN35_2B_MODEL_ID),
            runtime::DEFAULT_MODEL_ID,
        )
        .expect("Qwen setup model");

        assert_eq!(model.model_id, QWEN35_2B_MODEL_ID);
        assert_eq!(
            model.installability_state,
            ModelInstallabilityState::ExistingSetupFlowAvailable
        );
    }

    #[test]
    fn setup_model_resolver_accepts_verified_qwen35_4b() {
        let catalog = list_model_catalog(Path::new("missing"));

        let model = find_setup_model(
            &catalog,
            Some(QWEN35_4B_MODEL_ID),
            runtime::DEFAULT_MODEL_ID,
        )
        .expect("Qwen3 setup model");

        assert_eq!(model.model_id, QWEN35_4B_MODEL_ID);
        assert_eq!(
            model.installability_state,
            ModelInstallabilityState::ExistingSetupFlowAvailable
        );
    }

    #[test]
    fn setup_model_resolver_rejects_unverified_candidate() {
        let catalog = list_model_catalog(Path::new("missing"));

        let err = find_setup_model(
            &catalog,
            Some("phi-4-mini-3-8b-q4-k-m"),
            runtime::DEFAULT_MODEL_ID,
        )
        .expect_err("candidate setup model is rejected");

        assert_eq!(err.code, ModelSelectionErrorCode::UnverifiedManifest);
    }

    #[test]
    fn granite_candidate_reports_thai_target_language_limitation() {
        let catalog = list_model_catalog(Path::new("missing"));
        let granite = catalog
            .iter()
            .find(|model| model.model_id == "granite-4-1-3b-q4-k-m")
            .expect("granite candidate");

        assert!(!granite
            .supported_target_languages
            .iter()
            .any(|language| language == THAI));
        assert!(granite.known_limitations.iter().any(|limitation| {
            matches!(
                limitation,
                ModelLimitation::TargetLanguageNotSupported { language } if language == THAI
            )
        }));
    }

    #[test]
    fn active_model_defaults_to_gemma_without_persisted_selection() {
        let cache = TranslationCache::new_in_memory().expect("create cache");
        let catalog = list_model_catalog(Path::new("missing"));

        let active = get_active_model_selection(&cache, &catalog).expect("active selection");

        assert_eq!(active.model_id, runtime::DEFAULT_MODEL_ID);
        assert_eq!(active.source, ActiveModelSelectionSource::Default);
        assert_eq!(active.fallback_reason, None);
    }

    #[test]
    fn set_active_model_is_read_only_noop_for_default_gemma() {
        let db_path = temp_active_model_db_path("read-only-noop");
        cleanup_active_model_db(&db_path);
        let cache = TranslationCache::new_persistent(&db_path).expect("create cache");
        let catalog = list_model_catalog(Path::new("missing"));

        let result = set_active_model_selection(&cache, &catalog, runtime::DEFAULT_MODEL_ID)
            .expect("default Gemma no-op succeeds");

        assert_eq!(result.selection.model_id, runtime::DEFAULT_MODEL_ID);
        assert!(!result.changed);
        assert_eq!(
            cache.get_active_model_id().expect("read active model id"),
            None
        );

        cleanup_active_model_db(&db_path);
    }

    #[test]
    fn verified_non_default_active_model_id_persists_selection() {
        let db_path = temp_active_model_db_path("verified-persisted");
        cleanup_active_model_db(&db_path);
        let cache = TranslationCache::new_persistent(&db_path).expect("create cache");
        let catalog = list_model_catalog(Path::new("missing"));

        let result = set_active_model_selection(&cache, &catalog, QWEN35_2B_MODEL_ID)
            .expect("non-default activation persists");

        assert_eq!(result.selection.model_id, QWEN35_2B_MODEL_ID);
        assert_eq!(
            result.selection.source,
            ActiveModelSelectionSource::Persisted
        );
        assert!(result.changed);
        assert_eq!(
            cache
                .get_active_model_id()
                .expect("read active model id")
                .as_deref(),
            Some(QWEN35_2B_MODEL_ID)
        );

        cleanup_active_model_db(&db_path);
    }

    #[test]
    fn candidate_active_model_id_is_rejected_without_persistence() {
        let db_path = temp_active_model_db_path("candidate-reject");
        cleanup_active_model_db(&db_path);
        let cache = TranslationCache::new_persistent(&db_path).expect("create cache");
        let catalog = list_model_catalog(Path::new("missing"));

        let err = set_active_model_selection(&cache, &catalog, "phi-4-mini-3-8b-q4-k-m")
            .expect_err("candidate activation rejected");

        assert_eq!(err.code, ModelSelectionErrorCode::UnverifiedManifest);
        assert_eq!(
            cache.get_active_model_id().expect("read active model id"),
            None
        );

        cleanup_active_model_db(&db_path);
    }

    #[tokio::test]
    async fn installed_file_markers_without_owned_process_are_not_loaded_or_running() {
        let temp = temp_runtime_dir("installed-not-running");
        cleanup_runtime_dir(&temp);
        write_runtime_markers(&temp);
        let cache = TranslationCache::new_in_memory().expect("create cache");
        let catalog = list_model_catalog(&temp);
        let active = get_active_model_selection(&cache, &catalog).expect("active selection");

        let status = get_model_runtime_status(&temp, &catalog, active, inactive_observation())
            .await
            .expect("runtime status");

        assert_eq!(
            status.installed_state,
            ModelRuntimeInstalledState::Installed
        );
        assert_eq!(status.loaded_state, ModelRuntimeLoadedState::NotLoaded);
        assert_eq!(status.running_state, ModelRuntimeRunningState::NotRunning);
        assert_eq!(status.health_state, ModelRuntimeHealthState::Unknown);
        assert_eq!(
            status.provider_state,
            ModelRuntimeProviderState::ProviderNotReady
        );

        cleanup_runtime_dir(&temp);
    }

    #[tokio::test]
    async fn qwen35_2b_runtime_status_matches_owned_qwen35_identity_path() {
        let temp = temp_runtime_dir("qwen35-owned-identity");
        cleanup_runtime_dir(&temp);
        write_runtime_markers_for_model(&temp, QWEN35_2B_MODEL_ID);
        let catalog = list_model_catalog(&temp);
        let qwen = catalog
            .iter()
            .find(|model| model.model_id == QWEN35_2B_MODEL_ID)
            .expect("Qwen descriptor");
        let active = ActiveModelSelection {
            model_id: qwen.model_id.clone(),
            display_name: qwen.display_name.clone(),
            provider_id: qwen.provider_id.clone(),
            provider_kind: qwen.provider_kind,
            source: ActiveModelSelectionSource::Session,
            fallback_reason: None,
        };
        let observation = LocalRuntimeObservation {
            owned_server_running: true,
            owned_server_identity: Some(runtime::ServerIdentity {
                port: 11435,
                pid: 42,
                session_token: "token".to_string(),
                model_path: runtime::get_model_path_for_id(&temp, QWEN35_2B_MODEL_ID)
                    .expect("Qwen model path"),
                server_path: runtime::get_server_path(&temp),
            }),
            health_probe_result: Some(Ok(())),
            compute_backend: Some(test_gpu_compute_backend()),
        };

        let status = get_model_runtime_status(&temp, &catalog, active, observation)
            .await
            .expect("runtime status");

        assert_eq!(status.active_model.model_id, QWEN35_2B_MODEL_ID);
        assert_eq!(
            status.installed_state,
            ModelRuntimeInstalledState::Installed
        );
        assert_eq!(status.loaded_state, ModelRuntimeLoadedState::Loaded);
        assert_eq!(status.running_state, ModelRuntimeRunningState::Running);
        assert!(status.diagnostics.owned_server_model_matches_active);
        assert_eq!(status.compute_backend, Some(test_gpu_compute_backend()));

        cleanup_runtime_dir(&temp);
    }

    #[tokio::test]
    async fn selected_qwen35_status_does_not_follow_different_loaded_model_identity() {
        let temp = temp_runtime_dir("qwen35-different-loaded-identity");
        cleanup_runtime_dir(&temp);
        write_runtime_markers_for_model(&temp, QWEN35_2B_MODEL_ID);
        let catalog = list_model_catalog(&temp);
        let active = active_model_selection_for_model_id(&catalog, QWEN35_2B_MODEL_ID)
            .expect("selected Qwen3.5 model");
        let observation = LocalRuntimeObservation {
            owned_server_running: true,
            owned_server_identity: Some(runtime::ServerIdentity {
                port: 11435,
                pid: 42,
                session_token: "token".to_string(),
                model_path: runtime::get_model_path(&temp),
                server_path: runtime::get_server_path(&temp),
            }),
            health_probe_result: Some(Ok(())),
            compute_backend: Some(test_gpu_compute_backend()),
        };

        let status = get_model_runtime_status(&temp, &catalog, active, observation)
            .await
            .expect("runtime status");

        assert_eq!(status.active_model.model_id, QWEN35_2B_MODEL_ID);
        assert_eq!(status.compute_backend, None);
        assert_eq!(status.loaded_state, ModelRuntimeLoadedState::NotLoaded);
        assert_eq!(status.running_state, ModelRuntimeRunningState::NotRunning);
        assert_eq!(
            status.provider_state,
            ModelRuntimeProviderState::ProviderNotReady
        );
        assert!(!status.diagnostics.owned_server_model_matches_active);

        cleanup_runtime_dir(&temp);
    }

    #[test]
    fn generation_admission_denies_when_runtime_health_was_not_probed() {
        let status = ready_runtime_status_with_health_probe(false);

        let admission = generation_admission_status(&status);

        assert_eq!(
            admission.decision,
            GenerationAdmissionDecision::DeniedHealthNotReady
        );
        assert!(!admission.admitted);
    }

    #[test]
    fn generation_admission_admits_only_when_runtime_is_loaded_running_and_health_proven() {
        let status = ready_runtime_status_with_health_probe(true);

        let admission = generation_admission_status(&status);

        assert_eq!(admission.decision, GenerationAdmissionDecision::Admitted);
        assert!(admission.admitted);
    }
}
