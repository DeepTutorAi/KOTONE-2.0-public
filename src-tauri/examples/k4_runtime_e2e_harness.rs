use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use tauri_app_lib::game_analysis;
use tauri_app_lib::profiles::{CreateGameProfileRequest, PreferredDeliveryMode};
use tauri_app_lib::source_capability;
use tauri_app_lib::translation_job::{
    self, TranslationJobStaticArtifactBuildOptions, TranslationJobStaticPatchOperation,
    TranslationJobStaticPatchOperationOptions,
};
use tauri_app_lib::translation_project;
use tauri_app_lib::translator::cache::TranslationCache;
use tauri_app_lib::translator::client::TranslationClient;

const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:11435/v1/chat/completions";
const MODEL_ID: &str = "qwen3-5-2b-q4-k-m";
const PROVIDER_ID: &str = "local-llama-server";

#[derive(Debug, Serialize)]
struct HarnessEvidence {
    app_local_data_dir: PathBuf,
    endpoint: String,
    provider_identity: String,
    model_identity: String,
    max_units: usize,
    games: Vec<GameEvidence>,
}

#[derive(Debug, Serialize)]
struct GameEvidence {
    requested_path: PathBuf,
    analysis_id: String,
    analysis_canonical_path: String,
    profile_id: Option<String>,
    display_name: Option<String>,
    engine_detected: String,
    engine_confidence: String,
    safety_classification: String,
    source_readiness_state: Option<String>,
    source_root: Option<String>,
    source_document_count: Option<usize>,
    source_documents: Vec<ProjectSourceDocumentEvidence>,
    draft_warnings: Vec<String>,
    draft_state: Option<String>,
    project_creation_allowed: Option<bool>,
    job_id: Option<String>,
    requested_unit_count: usize,
    accepted_unit_count: usize,
    artifact_root: Option<PathBuf>,
    generated_files: Vec<GeneratedFileEvidence>,
    operations: BTreeMap<String, OperationEvidence>,
    blockers: Vec<String>,
    status: String,
}

#[derive(Debug, Serialize)]
struct GeneratedFileEvidence {
    relative_path: String,
    before_apply_sha256: Option<String>,
    generated_sha256: String,
    after_apply_sha256: Option<String>,
    after_remove_sha256: Option<String>,
}

#[derive(Debug, Serialize)]
struct ProjectSourceDocumentEvidence {
    relative_path: String,
    extracted_unit_count: usize,
}

#[derive(Debug, Serialize)]
struct OperationEvidence {
    status: String,
    blockers: Vec<String>,
    planned_path_count: usize,
    hashes_checked: usize,
    error: Option<String>,
}

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let app_local_data_dir = env::var("KOTONE_E2E_LOCAL_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|_| {
            env::var("LOCALAPPDATA")
                .map(PathBuf::from)
                .map(|path| path.join("com.kotone.vntranslator"))
        })
        .map_err(|_| "LOCALAPPDATA is unavailable [E2E_LOCALAPPDATA]".to_string())?;
    if !app_local_data_dir.exists() {
        return Err(format!(
            "App local data directory is missing: {} [E2E_APP_DATA_MISSING]",
            app_local_data_dir.display()
        ));
    }

    let session_token = env::var("KOTONE_E2E_LLAMA_TOKEN")
        .map_err(|_| "KOTONE_E2E_LLAMA_TOKEN is required [E2E_TOKEN_MISSING]".to_string())?;
    let endpoint = env::var("KOTONE_E2E_ENDPOINT").unwrap_or_else(|_| DEFAULT_ENDPOINT.to_string());
    if !endpoint.starts_with("http://127.0.0.1:") {
        return Err(format!(
            "Harness endpoint must stay on loopback, got {endpoint} [E2E_ENDPOINT_NOT_LOOPBACK]"
        ));
    }
    let max_units = env::var("KOTONE_E2E_MAX_UNITS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(3)
        .clamp(1, 8);

    let game_paths = env::args().skip(1).map(PathBuf::from).collect::<Vec<_>>();
    if game_paths.is_empty() {
        return Err(
            "At least one game path argument is required [E2E_GAME_PATH_REQUIRED]".to_string(),
        );
    }

    let client = TranslationClient::new(endpoint.clone(), MODEL_ID.to_string(), session_token);
    let mut games = Vec::new();
    for game_path in game_paths {
        games.push(
            run_game_e2e(
                game_path,
                &app_local_data_dir,
                &endpoint,
                max_units,
                &client,
            )
            .await?,
        );
    }

    let evidence = HarnessEvidence {
        app_local_data_dir,
        endpoint,
        provider_identity: PROVIDER_ID.to_string(),
        model_identity: MODEL_ID.to_string(),
        max_units,
        games,
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&evidence)
            .map_err(|error| format!("Serialize evidence failed: {error} [E2E_SERIALIZE]"))?
    );
    Ok(())
}

async fn run_game_e2e(
    requested_path: PathBuf,
    app_local_data_dir: &Path,
    endpoint: &str,
    max_units: usize,
    client: &TranslationClient,
) -> Result<GameEvidence, String> {
    let analysis_id = format!("k4-runtime-e2e-{}", stable_path_tag(&requested_path));
    let cancel = AtomicBool::new(false);
    let analysis = game_analysis::analyze_game_path(&requested_path, &analysis_id, &cancel)
        .map_err(|error| {
            format!(
                "Game analysis failed for {}: {error:?}",
                requested_path.display()
            )
        })?;
    let request = profile_request_from_analysis(&analysis);
    let cache = TranslationCache::new_in_memory()
        .map_err(|error| format!("Create in-memory cache failed: {error} [E2E_CACHE]"))?;
    let profile_result = cache
        .create_game_profile(request)
        .map_err(|error| format!("Create game profile failed: {error:?} [E2E_PROFILE]"))?;
    let profile = profile_result.profile;

    let mut blockers = Vec::new();
    let report = source_capability::scan_source_capability(&profile).map_err(|error| {
        format!(
            "Source capability scan failed: {}",
            error.to_client_message()
        )
    })?;
    let draft = translation_project::draft_translation_project(&report).map_err(|error| {
        format!(
            "Draft translation project failed: {}",
            error.to_client_message()
        )
    })?;

    let mut evidence = GameEvidence {
        requested_path,
        analysis_id: analysis.analysis_id.clone(),
        analysis_canonical_path: analysis.canonical_path.clone(),
        profile_id: Some(profile.profile_id.clone()),
        display_name: Some(profile.display_name.clone()),
        engine_detected: profile.engine.clone(),
        engine_confidence: profile.engine_confidence.clone(),
        safety_classification: profile.safety_classification.clone(),
        source_readiness_state: Some(enum_label(&report.readiness_state)),
        source_root: report.source_layout.source_root.clone(),
        source_document_count: Some(report.source_layout.source_document_count),
        source_documents: Vec::new(),
        draft_warnings: Vec::new(),
        draft_state: Some(enum_label(&draft.draft_state)),
        project_creation_allowed: Some(draft.project_creation_allowed),
        job_id: None,
        requested_unit_count: 0,
        accepted_unit_count: 0,
        artifact_root: None,
        generated_files: Vec::new(),
        operations: BTreeMap::new(),
        blockers: Vec::new(),
        status: "blocked".to_string(),
    };

    if !draft.project_creation_allowed {
        evidence.source_documents = draft
            .source_documents
            .iter()
            .take(12)
            .map(|document| ProjectSourceDocumentEvidence {
                relative_path: document.relative_path.clone(),
                extracted_unit_count: document.extracted_unit_count,
            })
            .collect();
        evidence.draft_warnings = draft
            .warnings
            .iter()
            .take(12)
            .map(|warning| {
                format!(
                    "{}:{}: {}",
                    warning.relative_path,
                    warning
                        .line_number
                        .map(|line| line.to_string())
                        .unwrap_or_else(|| "-".to_string()),
                    warning.reason
                )
            })
            .collect();
        blockers.extend(
            draft
                .blockers
                .iter()
                .map(|blocker| format!("{}: {}", blocker.code, blocker.reason)),
        );
        if blockers.is_empty() {
            blockers.push("project_creation_not_allowed".to_string());
        }
        evidence.blockers = blockers;
        return Ok(evidence);
    }
    if draft.units.is_empty() {
        evidence
            .blockers
            .push("draft has no translation units [E2E_UNITS_EMPTY]".to_string());
        return Ok(evidence);
    }

    let job = cache
        .create_translation_job_from_project(&report, &draft)
        .map_err(|error| format!("Create translation job failed: {error:?} [E2E_JOB]"))?;
    evidence.job_id = Some(job.job_id.clone());

    let requested_units = job
        .frozen_units
        .iter()
        .take(max_units)
        .cloned()
        .collect::<Vec<_>>();
    evidence.requested_unit_count = requested_units.len();

    let mut unit_results = Vec::with_capacity(requested_units.len());
    for unit in &requested_units {
        let trace_id = format!("{PROVIDER_ID}:{MODEL_ID}:{}", unit.unit_id);
        let result = match client.translate_text(&unit.frozen_text, None).await {
            Ok(translated_text) => translation_job::translation_result_from_model_output(
                unit,
                translated_text,
                Some(trace_id),
            ),
            Err(error) => translation_job::translation_result_from_provider_failure(
                unit,
                "local_model_generation_failed",
                error,
            ),
        };
        unit_results.push(result);
    }
    evidence.accepted_unit_count = unit_results
        .iter()
        .filter(|result| {
            matches!(
                result.state,
                translation_job::TranslationUnitTranslationState::Accepted
                    | translation_job::TranslationUnitTranslationState::RepairedAccepted
            )
        })
        .count();

    let output_root = app_local_data_dir
        .join("k4_static_patch_artifacts")
        .join(&job.job_id);
    let build_options = TranslationJobStaticArtifactBuildOptions {
        output_root: output_root.clone(),
        artifact_relative_path: None,
        target_language: "th".to_string(),
    };
    let build_result = cache
        .build_static_patch_artifact(&job.job_id, &report, &unit_results, &build_options)
        .map_err(|error| format!("Build static patch artifact failed: {error:?} [E2E_BUILD]"))?;
    if !build_result.can_build {
        evidence.blockers.extend(
            build_result
                .blockers
                .iter()
                .map(|blocker| format!("{}: {}", blocker.code, blocker.reason)),
        );
        return Ok(evidence);
    }
    let Some(artifact) = build_result.artifact else {
        evidence
            .blockers
            .push("build result has no artifact [E2E_ARTIFACT_MISSING]".to_string());
        return Ok(evidence);
    };
    evidence.artifact_root = Some(artifact.output_root.clone());

    let operation_options = TranslationJobStaticPatchOperationOptions {
        artifact_root: artifact.output_root.clone(),
        game_root: PathBuf::from(&profile.canonical_installation_path),
        game_executable_path: profile
            .canonical_executable_path
            .as_ref()
            .map(PathBuf::from),
        target_language: "th".to_string(),
    };
    let mut generated_files = artifact
        .manifest
        .generated_files
        .iter()
        .map(|file| {
            let destination = operation_options.game_root.join(&file.relative_path);
            Ok(GeneratedFileEvidence {
                relative_path: file.relative_path.clone(),
                before_apply_sha256: sha256_if_exists(&destination)?,
                generated_sha256: file.sha256.clone(),
                after_apply_sha256: None,
                after_remove_sha256: None,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;

    evidence.operations.insert(
        "dry_run".to_string(),
        run_operation(
            &cache,
            &job.job_id,
            &report,
            TranslationJobStaticPatchOperation::DryRun,
            &operation_options,
        ),
    );
    evidence.operations.insert(
        "apply".to_string(),
        run_operation(
            &cache,
            &job.job_id,
            &report,
            TranslationJobStaticPatchOperation::Apply,
            &operation_options,
        ),
    );
    for file in &mut generated_files {
        file.after_apply_sha256 =
            sha256_if_exists(&operation_options.game_root.join(&file.relative_path))?;
    }
    evidence.operations.insert(
        "verify".to_string(),
        run_operation(
            &cache,
            &job.job_id,
            &report,
            TranslationJobStaticPatchOperation::Verify,
            &operation_options,
        ),
    );
    evidence.operations.insert(
        "remove".to_string(),
        run_operation(
            &cache,
            &job.job_id,
            &report,
            TranslationJobStaticPatchOperation::Remove,
            &operation_options,
        ),
    );
    for file in &mut generated_files {
        file.after_remove_sha256 =
            sha256_if_exists(&operation_options.game_root.join(&file.relative_path))?;
    }

    evidence.generated_files = generated_files;
    let all_operations_ok = ["dry_run", "apply", "verify", "remove"].iter().all(|name| {
        evidence
            .operations
            .get(*name)
            .map(|operation| operation.error.is_none() && operation.blockers.is_empty())
            .unwrap_or(false)
    });
    let restored = evidence.generated_files.iter().all(|file| {
        file.before_apply_sha256 == file.after_remove_sha256
            && file.after_apply_sha256.as_deref() == Some(file.generated_sha256.as_str())
    });
    evidence.status = if all_operations_ok && restored {
        "pass".to_string()
    } else {
        "partial".to_string()
    };
    if endpoint.contains("127.0.0.1") && evidence.status == "pass" {
        evidence
            .blockers
            .retain(|blocker| !blocker.contains("cloud"));
    }
    Ok(evidence)
}

fn profile_request_from_analysis(
    report: &game_analysis::GameAnalysisReport,
) -> CreateGameProfileRequest {
    CreateGameProfileRequest {
        analysis_id: report.analysis_id.clone(),
        display_name: report.identity.name.clone(),
        canonical_installation_path: report.identity.root_dir.clone(),
        canonical_executable_path: report
            .executable
            .as_ref()
            .map(|executable| executable.canonical_path.clone())
            .or_else(|| report.identity.executable_path.clone()),
        executable_filename: report
            .executable
            .as_ref()
            .map(|executable| executable.filename.clone()),
        engine: enum_label(&report.engine.detected_engine),
        engine_confidence: enum_label(&report.engine.confidence),
        safety_classification: enum_label(&report.safety.classification),
        capability_static_patch: enum_label(&report.capabilities.static_patch),
        capability_game_bridge: enum_label(&report.capabilities.game_bridge),
        capability_overlay: enum_label(&report.capabilities.overlay),
        executable_architecture: report
            .executable
            .as_ref()
            .map(|executable| enum_label(&executable.architecture)),
        executable_file_size: report
            .executable
            .as_ref()
            .map(|executable| executable.file_size),
        executable_last_modified_unix_secs: report
            .executable
            .as_ref()
            .and_then(|executable| executable.last_modified_unix_secs),
        executable_sha256: report
            .executable
            .as_ref()
            .and_then(|executable| executable.sha256.clone()),
        preferred_delivery_mode: preferred_delivery_mode_from_analysis(report),
        source_language_override: None,
        user_notes: Some("K4 runtime E2E harness profile".to_string()),
    }
}

fn preferred_delivery_mode_from_analysis(
    report: &game_analysis::GameAnalysisReport,
) -> PreferredDeliveryMode {
    match enum_label(&report.capabilities.static_patch).as_str() {
        "unsupported" | "blocked" | "restricted" | "requires_verified_adapter" => {
            PreferredDeliveryMode::Overlay
        }
        _ => PreferredDeliveryMode::StaticPatch,
    }
}

fn run_operation(
    cache: &TranslationCache,
    job_id: &str,
    report: &source_capability::TranslationReadinessReport,
    operation: TranslationJobStaticPatchOperation,
    options: &TranslationJobStaticPatchOperationOptions,
) -> OperationEvidence {
    match cache.run_static_patch_artifact_operation(job_id, report, operation, options) {
        Ok(result) => OperationEvidence {
            status: enum_label(&result.status),
            blockers: result
                .blockers
                .iter()
                .map(|blocker| format!("{}: {}", blocker.code, blocker.reason))
                .collect(),
            planned_path_count: result.planned_paths.len(),
            hashes_checked: result.hashes_checked.len(),
            error: None,
        },
        Err(error) => OperationEvidence {
            status: "error".to_string(),
            blockers: Vec::new(),
            planned_path_count: 0,
            hashes_checked: 0,
            error: Some(format!("{error:?}")),
        },
    }
}

fn enum_label<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string())
}

fn stable_path_tag(path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    let digest = hasher.finalize();
    digest[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

fn sha256_if_exists(path: &Path) -> Result<Option<String>, String> {
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(sha256_file(path)?))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path)
        .map_err(|error| format!("Read hash target failed {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(format!("{:x}", hasher.finalize()))
}
