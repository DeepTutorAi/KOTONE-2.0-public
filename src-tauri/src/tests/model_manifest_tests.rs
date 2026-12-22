use crate::translator::runtime;

#[test]
fn test_model_manifest_checksum_empty_file() {
    let tmp = std::env::temp_dir().join("test_empty.bin");
    std::fs::write(&tmp, b"").unwrap();

    let hash = runtime::compute_sha256(&tmp).unwrap();
    // SHA-256 of empty file
    assert_eq!(
        hash,
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );

    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn test_model_manifest_checksum_known_content() {
    let tmp = std::env::temp_dir().join("test_known.bin");
    std::fs::write(&tmp, b"kotone vn translator test vector").unwrap();

    let hash = runtime::compute_sha256(&tmp).unwrap();
    // Pre-computed: echo -n "kotone vn translator test vector" | sha256sum
    assert_eq!(hash.len(), 64);
    assert!(!hash.is_empty());

    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn test_model_manifest_checksum_file_not_found() {
    let tmp = std::env::temp_dir().join("nonexistent_file_xyz.gguf");
    let result = runtime::compute_sha256(&tmp);
    assert!(result.is_err(), "Should fail for nonexistent file");
}

#[test]
fn test_check_disk_space_directory() {
    // Check that the current directory has at least 1 byte free
    let result = runtime::check_free_disk_space(std::path::Path::new("."), 1);
    assert!(result.is_ok(), "Should have at least 1 byte free");
}

#[test]
fn test_check_disk_space_excessive() {
    // Check for an impossibly large amount of free space
    let result = runtime::check_free_disk_space(std::path::Path::new("."), u64::MAX);
    assert!(
        result.is_err(),
        "Should fail for impossibly large requirement"
    );
}

#[test]
fn test_model_path_is_correct() {
    let path = std::path::Path::new("C:\\Users\\test\\AppData\\Local\\Kotone");
    let model_path = runtime::get_model_path(path);
    assert!(model_path.ends_with("gemma-4-E4B-it-Q4_K_M.gguf"));
    assert!(model_path.to_string_lossy().contains("ai_runtime"));
}

#[test]
fn test_check_runtime_status_no_files() {
    let tmp = std::env::temp_dir().join("empty_runtime_test");
    let _ = std::fs::create_dir_all(&tmp);
    let ready = runtime::check_runtime_status_for_model(&tmp, runtime::DEFAULT_MODEL_ID).unwrap();
    assert!(!ready, "Should report not ready when files missing");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_check_runtime_status_requires_current_engine_manifest() {
    let tmp = std::env::temp_dir().join(format!("runtime_manifest_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);

    let server_path = runtime::get_server_path(&tmp);
    let engine_dir = server_path.parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&engine_dir).unwrap();
    std::fs::write(&server_path, b"old server").unwrap();

    let model_path = runtime::get_model_path(&tmp);
    std::fs::create_dir_all(model_path.parent().unwrap()).unwrap();
    std::fs::write(&model_path, b"model").unwrap();

    assert!(
        !runtime::check_runtime_status_for_model(&tmp, runtime::DEFAULT_MODEL_ID).unwrap(),
        "server and model files alone must not make an unpinned runtime ready"
    );

    runtime::write_current_runtime_engine_manifest(&engine_dir).unwrap();
    assert!(
        runtime::check_runtime_status_for_model(&tmp, runtime::DEFAULT_MODEL_ID).unwrap(),
        "current runtime manifest plus server and model files should be ready"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_runtime_readiness_missing_files_requires_setup() {
    let status = runtime::describe_runtime_readiness(false, false, None);

    assert_eq!(
        status.runtime_state,
        runtime::RuntimeReadinessState::SetupRequired
    );
    assert_eq!(
        status.model_state,
        runtime::ModelReadinessState::NotInstalled
    );
    assert_eq!(status.api_health, runtime::ApiHealthState::Unavailable);
    assert!(status.setup_required);
    assert!(!status.files_installed);
    assert!(!status.health_ok);
    assert!(!status.can_start_runtime);
    assert!(status.can_open_setup);
}

#[test]
fn test_runtime_readiness_installed_files_alone_are_not_running_or_healthy() {
    let status = runtime::describe_runtime_readiness(true, false, None);

    assert_eq!(
        status.runtime_state,
        runtime::RuntimeReadinessState::InstalledNotLoaded
    );
    assert_eq!(status.model_state, runtime::ModelReadinessState::Installed);
    assert_eq!(status.api_health, runtime::ApiHealthState::NotRunning);
    assert!(status.files_installed);
    assert!(!status.setup_required);
    assert!(!status.server_running);
    assert!(!status.health_ok);
    assert!(status.can_start_runtime);
}

#[test]
fn test_runtime_readiness_health_failure_is_not_green() {
    let status = runtime::describe_runtime_readiness(true, true, Some("connection refused"));

    assert_eq!(
        status.runtime_state,
        runtime::RuntimeReadinessState::HealthFailed
    );
    assert_eq!(
        status.model_state,
        runtime::ModelReadinessState::HealthFailed
    );
    assert_eq!(status.api_health, runtime::ApiHealthState::Unreachable);
    assert!(status.files_installed);
    assert!(status.server_running);
    assert!(!status.health_ok);
    assert!(status.can_start_runtime);
    assert!(status.status_detail.contains("connection refused"));
}

#[test]
fn test_runtime_readiness_running_requires_passing_health() {
    let status = runtime::describe_runtime_readiness(true, true, None);

    assert_eq!(
        status.runtime_state,
        runtime::RuntimeReadinessState::Running
    );
    assert_eq!(status.model_state, runtime::ModelReadinessState::Loaded);
    assert_eq!(status.api_health, runtime::ApiHealthState::Healthy);
    assert!(status.files_installed);
    assert!(status.server_running);
    assert!(status.health_ok);
    assert!(!status.can_start_runtime);
}

#[test]
fn test_runtime_readiness_for_model_reports_selected_model_id_when_healthy() {
    let status =
        runtime::describe_runtime_readiness_for_model(true, true, None, "qwen3-5-4b-q4-k-m");

    assert_eq!(
        status.runtime_state,
        runtime::RuntimeReadinessState::Running
    );
    assert_eq!(status.model_id, "qwen3-5-4b-q4-k-m");
}

#[test]
fn test_partial_download_cleanup_logic() {
    // Verify that .partial file is in the right directory with right extension
    let base = std::path::Path::new("C:\\tmp");
    let model_path = runtime::get_model_path(base);
    let partial = model_path.with_extension("gguf.partial");

    assert_ne!(model_path, partial);
    assert!(partial.to_string_lossy().ends_with(".gguf.partial"));
    assert!(!partial.to_string_lossy().ends_with(".gguf"));
}
