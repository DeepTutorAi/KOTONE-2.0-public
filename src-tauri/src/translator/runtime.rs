use futures_util::StreamExt;
use serde::Serialize;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

use super::compute_backend::{self, ComputeBackendStatus, ComputeDevice};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) static DOWNLOAD_PAUSED: AtomicBool = AtomicBool::new(false);

const DOWNLOAD_TIMEOUT_SECS: u64 = 30;
/// The error of a download the user paused.
const DOWNLOAD_PAUSED_ERROR: &str = "PAUSED";
const DOWNLOAD_RETRY_MAX: u32 = 5;
const DOWNLOAD_RETRY_BASE_DELAY_MS: u64 = 1000;
const DOWNLOAD_RETRY_MAX_DELAY_MS: u64 = 60000;
const FREE_SPACE_BUFFER_BYTES: u64 = 512 * 1024 * 1024;

// llama-server supervision constants
const LLAMA_SERVER_PORT_RANGE_START: u16 = 11435;
const LLAMA_SERVER_PORT_RANGE_END: u16 = 11445;
pub(crate) const CREATE_NO_WINDOW: u32 = 0x08000000;
const LLAMA_SERVER_STARTUP_TIMEOUT_MS: u64 = 120_000;
const LLAMA_SERVER_HEALTH_POLL_MS: u64 = 500;
const LLAMA_SERVER_LOG_DIR: &str = "logs";
const LLAMA_SERVER_LOG_FILENAME: &str = "llama-server.log";
const LLAMA_SERVER_EXIT_LOG_TAIL_LINES: usize = 20;
const REDACTED_SECRET: &str = "[redacted]";
/// Vulkan build: one runtime serves GPU offload and, with `-dev none`, the CPU.
pub const LLAMA_SERVER_DOWNLOAD_URL: &str =
    "https://github.com/ggml-org/llama.cpp/releases/download/b9839/llama-b9839-bin-win-vulkan-x64.zip";
pub const LLAMA_SERVER_EXPECTED_ZIP_SIZE: u64 = 32_077_682;
pub const LLAMA_SERVER_SHA256: &str =
    "0422c1a14b88997a2b1d66b9a9cbdf7a0c24d831011be46a7a7722a8329f1f2b";
const LLAMA_SERVER_RELEASE_TAG: &str = "b9839";
const LLAMA_SERVER_MANIFEST_FILENAME: &str = "llama_server_manifest.txt";
const LLAMA_SERVER_EXECUTABLE: &str = "llama-server.exe";
const LLAMA_SERVER_ENGINE_DIR: &str = "engine";
const RENAME_ATTEMPTS: u32 = 6;
const RENAME_RETRY_MS: u64 = 500;
const LLAMA_SERVER_REQUIRED_FILES: [&str; 4] = [
    LLAMA_SERVER_EXECUTABLE,
    "ggml.dll",
    "llama.dll",
    "ggml-vulkan.dll",
];
/// Loose engine files that installs before the dedicated engine folder left in ai_runtime.
const LEGACY_ROOT_ENGINE_FILE_EXTENSIONS: [&str; 2] = ["exe", "dll"];
const VERIFIED_MODEL_RECORD_EXTENSION: &str = "gguf.verified";
const GPU_OFFLOAD_ALL_LAYERS: &str = "999";
const LLAMA_SERVER_PARALLEL_SLOTS: &str = "1";

/// Identifies a running llama-server process for ownership verification.
#[derive(Debug, Clone)]
pub struct ServerIdentity {
    pub port: u16,
    pub pid: u32,
    pub session_token: String,
    pub model_path: PathBuf,
    pub server_path: PathBuf,
}

/// Generate a cryptographically random session token (32 hex chars = 128 bits).
pub fn generate_session_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

/// Find a free ephemeral port in the configured range.
pub fn find_free_port() -> Result<u16, String> {
    use std::net::TcpListener;
    for port in LLAMA_SERVER_PORT_RANGE_START..=LLAMA_SERVER_PORT_RANGE_END {
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Ok(port);
        }
    }
    Err(format!(
        "No free port available in range {}-{}",
        LLAMA_SERVER_PORT_RANGE_START, LLAMA_SERVER_PORT_RANGE_END
    ))
}

/// Wrapper to make Windows HANDLE Send + Sync for cross-thread use.
#[derive(Clone, Copy, Debug)]
pub struct SendHandle(pub HANDLE);
unsafe impl Send for SendHandle {}
unsafe impl Sync for SendHandle {}

#[derive(Clone, Serialize)]
pub struct SetupProgress {
    pub status: String,
    pub progress: f64,
    pub message: String,
    pub downloaded_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub speed_bps: Option<f64>,
    pub eta_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeModelInstallSpec {
    pub model_id: String,
    pub display_name: String,
    pub download_url: String,
    pub sha256: String,
    pub size_bytes: Option<u64>,
    pub context_tokens: u32,
}

/// Default local model: Gemma 4 E4B, pinned to the unsloth commit published before the
/// llama.cpp b9839 runtime and verified on it with a GPU launch.
pub const DEFAULT_MODEL_ID: &str = "gemma-4-E4B-it-Q4_K_M";
pub const DEFAULT_MODEL_DISPLAY_NAME: &str = "Gemma 4 E4B Q4_K_M";
pub const DEFAULT_MODEL_DOWNLOAD_URL: &str = "https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/e94c24b011f4856384db27f286b4f5a5414c861b/gemma-4-E4B-it-Q4_K_M.gguf?download=true";
pub const DEFAULT_MODEL_SIZE_BYTES: u64 = 4_977_169_568;
pub const DEFAULT_MODEL_SHA256: &str =
    "519b9793ed6ce0ff530f1b7c96e848e08e49e7af4d57bb97f76215963a54146d";
pub const DEFAULT_MODEL_LICENSE: &str = "Apache License 2.0";
/// Native context window of Gemma 4 E4B (128K).
pub const DEFAULT_MODEL_CONTEXT_TOKENS: u32 = 131_072;
pub const MIN_RECOMMENDED_CONTEXT_FOR_VN: u32 = 4_096;
pub const VN_TRANSLATION_CONTEXT_TOKENS: u32 = 8_192;
/// Upper bound for CPU inference threads.
pub const LLAMA_SERVER_TRANSLATION_THREADS: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeReadinessState {
    SetupRequired,
    InstalledNotLoaded,
    Running,
    HealthFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelReadinessState {
    NotInstalled,
    Installed,
    Loaded,
    HealthFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiHealthState {
    Unavailable,
    NotRunning,
    Healthy,
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RuntimeReadinessStatus {
    pub runtime_state: RuntimeReadinessState,
    pub model_state: ModelReadinessState,
    pub api_health: ApiHealthState,
    pub files_installed: bool,
    pub setup_required: bool,
    pub server_running: bool,
    pub health_ok: bool,
    pub can_start_runtime: bool,
    pub can_open_setup: bool,
    pub model_id: String,
    pub status_detail: String,
}

pub fn describe_runtime_readiness(
    files_installed: bool,
    server_running: bool,
    health_error: Option<&str>,
) -> RuntimeReadinessStatus {
    describe_runtime_readiness_for_model(
        files_installed,
        server_running,
        health_error,
        DEFAULT_MODEL_ID,
    )
}

pub fn describe_runtime_readiness_for_model(
    files_installed: bool,
    server_running: bool,
    health_error: Option<&str>,
    model_id: &str,
) -> RuntimeReadinessStatus {
    if !files_installed {
        return RuntimeReadinessStatus {
            runtime_state: RuntimeReadinessState::SetupRequired,
            model_state: ModelReadinessState::NotInstalled,
            api_health: ApiHealthState::Unavailable,
            files_installed: false,
            setup_required: true,
            server_running: false,
            health_ok: false,
            can_start_runtime: false,
            can_open_setup: true,
            model_id: model_id.to_string(),
            status_detail: "Runtime files are missing. Open Setup to install Local AI.".to_string(),
        };
    }

    if !server_running {
        return RuntimeReadinessStatus {
            runtime_state: RuntimeReadinessState::InstalledNotLoaded,
            model_state: ModelReadinessState::Installed,
            api_health: ApiHealthState::NotRunning,
            files_installed: true,
            setup_required: false,
            server_running: false,
            health_ok: false,
            can_start_runtime: true,
            can_open_setup: true,
            model_id: model_id.to_string(),
            status_detail: "Runtime files are installed, but the local AI server is not running."
                .to_string(),
        };
    }

    if let Some(error) = health_error {
        return RuntimeReadinessStatus {
            runtime_state: RuntimeReadinessState::HealthFailed,
            model_state: ModelReadinessState::HealthFailed,
            api_health: ApiHealthState::Unreachable,
            files_installed: true,
            setup_required: false,
            server_running: true,
            health_ok: false,
            can_start_runtime: true,
            can_open_setup: true,
            model_id: model_id.to_string(),
            status_detail: format!("Local AI server health check failed: {}", error),
        };
    }

    RuntimeReadinessStatus {
        runtime_state: RuntimeReadinessState::Running,
        model_state: ModelReadinessState::Loaded,
        api_health: ApiHealthState::Healthy,
        files_installed: true,
        setup_required: false,
        server_running: true,
        health_ok: true,
        can_start_runtime: false,
        can_open_setup: true,
        model_id: model_id.to_string(),
        status_detail: "Local AI server is running and healthy.".to_string(),
    }
}

pub fn get_ai_runtime_dir(local_data_dir: &Path) -> PathBuf {
    local_data_dir.join("ai_runtime")
}

fn get_runtime_engine_dir(local_data_dir: &Path) -> PathBuf {
    get_ai_runtime_dir(local_data_dir).join(LLAMA_SERVER_ENGINE_DIR)
}

pub fn get_server_path(local_data_dir: &Path) -> PathBuf {
    get_runtime_engine_dir(local_data_dir).join(LLAMA_SERVER_EXECUTABLE)
}

fn get_server_manifest_path(local_data_dir: &Path) -> PathBuf {
    get_runtime_engine_dir(local_data_dir).join(LLAMA_SERVER_MANIFEST_FILENAME)
}

pub(crate) fn current_runtime_engine_manifest() -> String {
    format!(
        "release_tag={}\ndownload_url={}\nzip_size={}\nsha256={}\n",
        LLAMA_SERVER_RELEASE_TAG,
        LLAMA_SERVER_DOWNLOAD_URL,
        LLAMA_SERVER_EXPECTED_ZIP_SIZE,
        LLAMA_SERVER_SHA256
    )
}

pub(crate) fn runtime_engine_manifest_matches_current_release(local_data_dir: &Path) -> bool {
    fs::read_to_string(get_server_manifest_path(local_data_dir))
        .map(|content| content == current_runtime_engine_manifest())
        .unwrap_or(false)
}

pub(crate) fn write_current_runtime_engine_manifest(engine_dir: &Path) -> Result<(), String> {
    fs::write(
        engine_dir.join(LLAMA_SERVER_MANIFEST_FILENAME),
        current_runtime_engine_manifest(),
    )
    .map_err(|e| {
        format!(
            "Failed to write runtime engine manifest: {} [FILE_WRITE_FAILED]",
            e
        )
    })
}

fn validated_model_id_for_path(model_id: &str) -> Result<&str, String> {
    let trimmed = model_id.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed
            .chars()
            .any(|ch| matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err("Invalid model id for local model path.".to_string());
    }
    Ok(trimmed)
}

pub fn get_models_dir(local_data_dir: &Path) -> PathBuf {
    get_ai_runtime_dir(local_data_dir).join("models")
}

pub fn get_model_dir_for_id(local_data_dir: &Path, model_id: &str) -> Result<PathBuf, String> {
    let model_id = validated_model_id_for_path(model_id)?;
    Ok(get_models_dir(local_data_dir).join(model_id))
}

pub fn get_model_path_for_id(local_data_dir: &Path, model_id: &str) -> Result<PathBuf, String> {
    let model_id = validated_model_id_for_path(model_id)?;
    Ok(get_model_dir_for_id(local_data_dir, model_id)?.join(format!("{}.gguf", model_id)))
}

fn get_legacy_model_path_for_id(local_data_dir: &Path, model_id: &str) -> Result<PathBuf, String> {
    let model_id = validated_model_id_for_path(model_id)?;
    Ok(get_ai_runtime_dir(local_data_dir).join(format!("{}.gguf", model_id)))
}

pub fn get_installed_model_path_for_id(
    local_data_dir: &Path,
    model_id: &str,
) -> Result<PathBuf, String> {
    let organized_path = get_model_path_for_id(local_data_dir, model_id)?;
    if organized_path.exists() {
        return Ok(organized_path);
    }

    let legacy_path = get_legacy_model_path_for_id(local_data_dir, model_id)?;
    if legacy_path.exists() {
        return Ok(legacy_path);
    }

    Ok(organized_path)
}

pub fn get_model_path(local_data_dir: &Path) -> PathBuf {
    get_model_path_for_id(local_data_dir, DEFAULT_MODEL_ID)
        .expect("default model id is a safe filename")
}

pub fn check_runtime_status_for_model(
    local_data_dir: &Path,
    model_id: &str,
) -> Result<bool, String> {
    let server = get_server_path(local_data_dir);
    let model = get_installed_model_path_for_id(local_data_dir, model_id)?;
    Ok(is_readable_regular_file(&server)
        && runtime_engine_manifest_matches_current_release(local_data_dir)
        && is_readable_regular_file(&model))
}

pub fn is_readable_regular_file(path: &Path) -> bool {
    ensure_readable_regular_file(path, "runtime file").is_ok()
}

pub fn ensure_readable_regular_file(path: &Path, label: &str) -> Result<(), String> {
    let metadata = fs::metadata(path).map_err(|error| {
        format!(
            "{} is missing or unreadable: {} ({}) [RUNTIME_FILE_NOT_READABLE]",
            label,
            path.display(),
            error
        )
    })?;
    if !metadata.is_file() {
        return Err(format!(
            "{} is not a regular file: {} [RUNTIME_FILE_NOT_READABLE]",
            label,
            path.display()
        ));
    }
    if metadata.len() == 0 {
        return Err(format!(
            "{} is empty: {} [RUNTIME_FILE_NOT_READABLE]",
            label,
            path.display()
        ));
    }
    File::open(path).map_err(|error| {
        format!(
            "{} cannot be opened for reading: {} ({}) [RUNTIME_FILE_NOT_READABLE]",
            label,
            path.display(),
            error
        )
    })?;
    Ok(())
}

/// Check that the target drive has enough free space for the download plus a safety buffer.
pub fn check_free_disk_space(dest_dir: &Path, required_bytes: u64) -> Result<(), String> {
    // walk up to find the mount point / drive root
    let mut check_path = dest_dir.to_path_buf();
    loop {
        if check_path.exists() {
            break;
        }
        if let Some(parent) = check_path.parent() {
            check_path = parent.to_path_buf();
        } else {
            break;
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

        let wide: Vec<u16> = check_path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_bytes: u64 = 0;
        let mut _total: u64 = 0;
        let mut _total_free: u64 = 0;

        unsafe {
            GetDiskFreeSpaceExW(
                windows::core::PCWSTR(wide.as_ptr()),
                Some(&mut free_bytes),
                Some(&mut _total),
                Some(&mut _total_free),
            )
        }
        .map_err(|e| format!("Failed to query free disk space: {}", e))?;

        let needed = required_bytes.saturating_add(FREE_SPACE_BUFFER_BYTES);
        if free_bytes < needed {
            return Err(format!(
                "Insufficient disk space. Need at least {:.1} GB (including safety buffer), but only {:.1} GB free.",
                needed as f64 / 1_073_741_824.0,
                free_bytes as f64 / 1_073_741_824.0
            ));
        }
    }
    // Non-Windows: skip check (not applicable for this target)
    Ok(())
}

fn build_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::default()) // Follow redirects automatically
        .build()
        .map_err(|e| format!("Failed to create HTTP client: {} [NETWORK_OFFLINE]", e))
}

/// Bytes of `path` on disk; 0 when there is none.
fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |metadata| metadata.len())
}

pub(crate) async fn download_file_resumable<F>(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(f64, u64, u64, Option<f64>, Option<u64>),
{
    let mut existing_bytes = file_len(dest);
    // A run that ended between the last byte and the final check left a whole file.
    if existing_bytes > 0 && expected_size == Some(existing_bytes) {
        return Ok(());
    }

    let res =
        loop {
            let mut request = client.get(url);
            if existing_bytes > 0 {
                request = request.header("Range", format!("bytes={}-", existing_bytes));
            }

            let send_fut = request.send();
            let response =
                match tokio::time::timeout(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS), send_fut)
                    .await
                {
                    Ok(Ok(r)) => r,
                    Ok(Err(e)) => {
                        let msg = e.to_string();
                        if e.is_timeout() {
                            return Err(format!("Download timed out: {} [TIMEOUT]", msg));
                        } else if msg.contains("dns") || msg.contains("resolve") {
                            return Err(format!("DNS resolution failed: {} [DNS_FAILURE]", msg));
                        } else {
                            return Err(format!("Connection offline: {} [NETWORK_OFFLINE]", msg));
                        }
                    }
                    Err(_) => {
                        return Err("Download request timed out [TIMEOUT]".to_string());
                    }
                };

            let status = response.status();

            // Nothing follows the bytes on disk: they are the whole file, or of another file.
            if status.as_u16() == 416 && existing_bytes > 0 {
                if content_range_total(&response) == Some(existing_bytes) {
                    return Ok(());
                }
                fs::remove_file(dest).map_err(|e| {
                    format!("Failed to replace a damaged download: {e} [FILE_WRITE_FAILED]")
                })?;
                existing_bytes = 0;
                continue; // Re-attempt download from 0
            }

            break response;
        };

    let status = res.status();
    if status.as_u16() == 404 {
        return Err("Download target not found: HTTP 404 [HTTP_404]".to_string());
    }
    if !status.is_success() {
        return Err(format!(
            "Server error: HTTP {} [HTTP_FAILURE]",
            status.as_u16()
        ));
    }

    let is_partial = status.as_u16() == 206;

    // Open file for append (resume) or create (and truncate if HTTP 200, which means server ignored range)
    let mut file = if is_partial && existing_bytes > 0 {
        OpenOptions::new()
            .append(true)
            .open(dest)
            .map_err(|e| format!("Failed to open file for resume: {} [FILE_WRITE_FAILED]", e))?
    } else {
        File::create(dest)
            .map_err(|e| format!("Failed to create file: {} [FILE_WRITE_FAILED]", e))?
    };

    let start_bytes = if is_partial { existing_bytes } else { 0 };
    let mut downloaded = start_bytes;
    let total_size = if is_partial {
        content_range_total(&res).or(expected_size).unwrap_or(0)
    } else {
        res.content_length().or(expected_size).unwrap_or(0)
    };

    if total_size == 0 {
        return Err("Could not determine download size [HTTP_FAILURE]".to_string());
    }

    // Disk space pre-check
    if let Some(parent) = dest.parent() {
        let remaining = total_size.saturating_sub(downloaded);
        check_free_disk_space(parent, remaining).map_err(|e| format!("{} [DISK_SPACE]", e))?;
    }

    let mut stream = res.bytes_stream();
    let started_at = Instant::now();

    loop {
        if DOWNLOAD_PAUSED.load(Ordering::SeqCst) {
            return Err(DOWNLOAD_PAUSED_ERROR.to_string());
        }

        let next_chunk_fut = stream.next();
        let item_res =
            match tokio::time::timeout(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS), next_chunk_fut)
                .await
            {
                Ok(Some(item)) => item,
                Ok(None) => break, // Stream ended
                Err(_) => {
                    return Err("Download timed out mid-transfer [TIMEOUT]".to_string());
                }
            };

        if DOWNLOAD_PAUSED.load(Ordering::SeqCst) {
            return Err(DOWNLOAD_PAUSED_ERROR.to_string());
        }

        let chunk = item_res.map_err(|e| {
            let msg = e.to_string();
            if e.is_timeout() {
                "Download timed out mid-transfer [TIMEOUT]".to_string()
            } else {
                format!("Stream read error: {} [NETWORK_OFFLINE]", msg)
            }
        })?;

        file.write_all(&chunk)
            .map_err(|e| format!("Failed to write chunk: {} [FILE_WRITE_FAILED]", e))?;
        downloaded += chunk.len() as u64;

        let percentage = (downloaded as f64 / total_size as f64) * 100.0;
        let elapsed = started_at.elapsed().as_secs_f64();
        let speed_bps = if elapsed > 0.0 {
            Some(downloaded.saturating_sub(start_bytes) as f64 / elapsed)
        } else {
            None
        };
        let eta_seconds = speed_bps.and_then(|speed| {
            if speed > 0.0 {
                Some(((total_size.saturating_sub(downloaded) as f64) / speed).ceil() as u64)
            } else {
                None
            }
        });

        on_progress(percentage, downloaded, total_size, speed_bps, eta_seconds);
    }

    file.sync_all()
        .map_err(|e| format!("File sync failed: {} [FILE_WRITE_FAILED]", e))?;

    if downloaded != total_size {
        // A short file is resumed by the next attempt; a longer one cannot be the right file.
        if downloaded > total_size {
            let _ = fs::remove_file(dest);
        }
        return Err("Download size mismatch [INCOMPLETE_DOWNLOAD]".to_string());
    }

    Ok(())
}

/// The whole file's size from `Content-Range: bytes 0-9/20` or `bytes */20`.
fn content_range_total(response: &reqwest::Response) -> Option<u64> {
    let value = response.headers().get("content-range")?.to_str().ok()?;
    value.rsplit_once('/')?.1.trim().parse().ok()
}

/// Downloads a file, resuming it after a failure with growing pauses. It gives up after
/// DOWNLOAD_RETRY_MAX failures in a row that added nothing to the file, so a line that keeps
/// breaking still finishes a file of several GB.
pub(crate) async fn download_with_retry<F>(
    client: &reqwest::Client,
    url: &str,
    dest: &Path,
    expected_size: Option<u64>,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(f64, u64, u64, Option<f64>, Option<u64>),
{
    let mut failures = 0;
    loop {
        let bytes_before = file_len(dest);
        let error =
            match download_file_resumable(client, url, dest, expected_size, &mut on_progress).await
            {
                Ok(()) => return Ok(()),
                Err(error) => error,
            };
        if DOWNLOAD_PAUSED.load(Ordering::SeqCst) || error == DOWNLOAD_PAUSED_ERROR {
            return Err(DOWNLOAD_PAUSED_ERROR.to_string());
        }
        if file_len(dest) > bytes_before {
            failures = 0;
        }
        failures += 1;
        if failures > DOWNLOAD_RETRY_MAX {
            return Err(format!(
                "Download failed after {failures} attempts: {error}"
            ));
        }
        let delay = (DOWNLOAD_RETRY_BASE_DELAY_MS * 2u64.pow(failures - 1))
            .min(DOWNLOAD_RETRY_MAX_DELAY_MS);
        let jitter = (delay as f64 * 0.25 * rand::random::<f64>()) as u64;
        eprintln!(
            "Retry {failures}/{DOWNLOAD_RETRY_MAX} after {}ms: {error}",
            delay + jitter
        );
        tokio::time::sleep(Duration::from_millis(delay + jitter)).await;
    }
}

fn find_file_in_dir(dir: &Path, filename: &str) -> Option<PathBuf> {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(found) = find_file_in_dir(&path, filename) {
                    return Some(found);
                }
            } else if path.file_name().and_then(|n| n.to_str()) == Some(filename) {
                return Some(path);
            }
        }
    }
    None
}

fn download_size_label(size_bytes: Option<u64>) -> String {
    match size_bytes {
        Some(bytes) if bytes >= 1_000_000_000 => format!("{:.2}GB", bytes as f64 / 1_000_000_000.0),
        Some(bytes) if bytes >= 1_000_000 => format!("{:.1}MB", bytes as f64 / 1_000_000.0),
        Some(bytes) => format!("{} bytes", bytes),
        None => "unknown size".to_string(),
    }
}

fn move_legacy_model_file_if_needed(
    legacy_path: &Path,
    organized_path: &Path,
    file_label: &str,
) -> Result<(), String> {
    if organized_path.exists() || !legacy_path.exists() {
        return Ok(());
    }

    if let Some(parent) = organized_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create organized model folder: {}", e))?;
    }

    fs::rename(legacy_path, organized_path).map_err(|e| {
        format!(
            "Failed to move legacy {} into the organized model folder: {} [FILE_WRITE_FAILED]",
            file_label, e
        )
    })
}

pub async fn download_ai_runtime_for_model(
    local_data_dir: &Path,
    app_handle: AppHandle,
    spec: &RuntimeModelInstallSpec,
) -> Result<(), String> {
    let runtime_dir = get_ai_runtime_dir(local_data_dir);
    fs::create_dir_all(&runtime_dir).map_err(|e| e.to_string())?;

    let server_path = get_server_path(local_data_dir);
    let model_path = get_model_path_for_id(local_data_dir, &spec.model_id)?;
    let partial_path = model_path.with_extension("gguf.partial");
    let model_dir = get_model_dir_for_id(local_data_dir, &spec.model_id)?;
    fs::create_dir_all(&model_dir).map_err(|e| e.to_string())?;

    let legacy_model_path = get_legacy_model_path_for_id(local_data_dir, &spec.model_id)?;
    let legacy_partial_path = legacy_model_path.with_extension("gguf.partial");
    move_legacy_model_file_if_needed(&legacy_model_path, &model_path, "model file")?;
    move_legacy_model_file_if_needed(&legacy_partial_path, &partial_path, "partial download")?;

    let client = build_http_client()?;

    // 1. Download llama-server zip when missing or when the pinned runtime manifest changes.
    if !server_path.exists() || !runtime_engine_manifest_matches_current_release(local_data_dir) {
        let zip_path = runtime_dir.join("llama_server.zip.tmp");

        emit_progress(
            &app_handle,
            "downloading_server",
            0.0,
            "กำลังดาวน์โหลดเครื่องยนต์ AI (llama-server.exe)...",
            None,
            None,
            None,
            None,
        );

        download_with_retry(
            &client,
            LLAMA_SERVER_DOWNLOAD_URL,
            &zip_path,
            Some(LLAMA_SERVER_EXPECTED_ZIP_SIZE),
            |progress, downloaded, total, speed, eta| {
                emit_progress(
                    &app_handle,
                    "downloading_server",
                    progress,
                    "กำลังดาวน์โหลดเครื่องยนต์ AI (llama-server.exe)...",
                    Some(downloaded),
                    Some(total),
                    speed,
                    eta,
                );
            },
        )
        .await?;

        emit_progress(
            &app_handle,
            "downloading_server",
            99.0,
            "กำลังตรวจสอบความถูกต้องของไฟล์เครื่องยนต์ AI (SHA-256)...",
            None,
            None,
            None,
            None,
        );

        // Validate llama-server.zip checksum
        let actual_zip_sha = compute_sha256(&zip_path)
            .map_err(|e| format!("Failed to compute zip hash: {} [FILE_WRITE_FAILED]", e))?;
        if !actual_zip_sha.eq_ignore_ascii_case(LLAMA_SERVER_SHA256) {
            let _ = fs::remove_file(&zip_path);
            return Err(format!(
                "Runtime engine zip checksum FAILED [CHECKSUM_MISMATCH]\nExpected: {}\nGot: {}",
                LLAMA_SERVER_SHA256, actual_zip_sha
            ));
        }

        emit_progress(
            &app_handle,
            "extracting_server",
            99.5,
            "กำลังแตกไฟล์เครื่องยนต์ AI...",
            None,
            None,
            None,
            None,
        );
        install_runtime_engine_from_zip(&zip_path, local_data_dir)?;
        remove_legacy_root_engine_files(&runtime_dir);

        // Clean up zip file
        let _ = fs::remove_file(&zip_path);
    }

    // 2. Download the selected verified local GGUF model if missing.
    // Post-setup verification checks readability and SHA-256 before runtime use.
    if !model_path.exists() {
        let size_label = download_size_label(spec.size_bytes);
        let model_start_message = format!(
            "กำลังดาวน์โหลดโมเดลแปลภาษา {} ({}) อาจใช้เวลาสักครู่...",
            spec.display_name, size_label
        );
        let model_progress_message = format!(
            "กำลังดาวน์โหลดโมเดลแปลภาษา {} ({})...",
            spec.display_name, size_label
        );

        emit_progress(
            &app_handle,
            "downloading_model",
            0.0,
            &model_start_message,
            None,
            None,
            None,
            None,
        );

        download_with_retry(
            &client,
            &spec.download_url,
            &partial_path,
            spec.size_bytes,
            |progress, downloaded, total, speed, eta| {
                emit_progress(
                    &app_handle,
                    "downloading_model",
                    progress,
                    &model_progress_message,
                    Some(downloaded),
                    Some(total),
                    speed,
                    eta,
                );
            },
        )
        .await?;

        emit_progress(
            &app_handle,
            "downloading_model",
            99.0,
            "กำลังตรวจสอบความถูกต้องของไฟล์โมเดล (SHA-256)...",
            None,
            None,
            None,
            None,
        );

        // SHA-256 checksum verification
        let actual_sha256 = compute_sha256(&partial_path)
            .map_err(|e| format!("Failed to compute model checksum: {}", e))?;
        if !actual_sha256.eq_ignore_ascii_case(&spec.sha256) {
            let _ = fs::remove_file(&partial_path);
            return Err(format!(
                "Model checksum verification FAILED [CHECKSUM_MISMATCH]\nExpected: {}\nGot:      {}\nThe corrupted file has been removed. Please try again.",
                spec.sha256, actual_sha256
            ));
        }

        emit_progress(
            &app_handle,
            "downloading_model",
            99.9,
            "กำลังยืนยันไฟล์โมเดล...",
            None,
            None,
            None,
            None,
        );
        // Atomic rename after verification
        retry_rename(|| fs::rename(&partial_path, &model_path))
            .map_err(|e| format!("Failed to finalize model file: {e} [FILE_WRITE_FAILED]"))?;
        match verified_model_record(&model_path, &spec.sha256) {
            Ok(record) => {
                write_verified_model_record(&verified_model_record_path(&model_path), &record)
            }
            Err(error) => eprintln!("Verified model record was not written: {error}"),
        }
    }

    emit_progress(
        &app_handle,
        "files_verified",
        100.0,
        &format!("ติดตั้งระบบ AI ท้องถิ่นสำหรับ {} เสร็จสิ้น!", spec.display_name),
        None,
        None,
        None,
        None,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_progress(
    app_handle: &AppHandle,
    status: &str,
    progress: f64,
    message: &str,
    downloaded_bytes: Option<u64>,
    total_bytes: Option<u64>,
    speed_bps: Option<f64>,
    eta_seconds: Option<u64>,
) {
    let _ = app_handle.emit(
        "runtime-setup-progress",
        SetupProgress {
            status: status.to_string(),
            progress,
            message: message.to_string(),
            downloaded_bytes,
            total_bytes,
            speed_bps,
            eta_seconds,
        },
    );
}

fn extract_zip(zip_path: &Path, extract_dir: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        let outpath = match file.enclosed_name() {
            Some(path) => extract_dir.join(path),
            None => continue,
        };

        if file.name().ends_with('/') {
            fs::create_dir_all(&outpath).map_err(|e| e.to_string())?;
        } else {
            if let Some(p) = outpath.parent() {
                if !p.exists() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
            }
            let mut outfile = File::create(&outpath).map_err(|e| e.to_string())?;
            io::copy(&mut file, &mut outfile).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Extracts the verified runtime archive into a fresh staging folder next to the engine
/// folder and swaps it into place only once it is complete, so the engine never mixes
/// files from two releases. The previous engine folder is removed after the swap.
fn install_runtime_engine_from_zip(zip_path: &Path, local_data_dir: &Path) -> Result<(), String> {
    let engine_dir = get_runtime_engine_dir(local_data_dir);
    let staging_dir = engine_dir.with_extension("staging");
    let retired_dir = engine_dir.with_extension("previous");
    remove_dir_if_present(&staging_dir)?;
    remove_dir_if_present(&retired_dir)?;
    fs::create_dir_all(&staging_dir).map_err(|e| {
        format!(
            "Failed to create AI engine staging folder {}: {} [FILE_WRITE_FAILED]",
            staging_dir.display(),
            e
        )
    })?;
    let result = stage_and_swap_runtime_engine(zip_path, &staging_dir, &engine_dir, &retired_dir);
    let _ = fs::remove_dir_all(&staging_dir);
    result
}

fn stage_and_swap_runtime_engine(
    zip_path: &Path,
    staging_dir: &Path,
    engine_dir: &Path,
    retired_dir: &Path,
) -> Result<(), String> {
    extract_zip(zip_path, staging_dir)?;
    let staged_server =
        find_file_in_dir(staging_dir, LLAMA_SERVER_EXECUTABLE).ok_or_else(|| {
            format!(
                "Required file {} missing in archive [MODEL_VERIFICATION_FAILED]",
                LLAMA_SERVER_EXECUTABLE
            )
        })?;
    let staged_engine_dir = staged_server
        .parent()
        .ok_or_else(|| "Staged llama-server.exe has no parent folder".to_string())?
        .to_path_buf();
    for file in LLAMA_SERVER_REQUIRED_FILES {
        ensure_readable_regular_file(&staged_engine_dir.join(file), file)
            .map_err(|error| format!("{error} [MODEL_VERIFICATION_FAILED]"))?;
    }
    write_current_runtime_engine_manifest(&staged_engine_dir)?;

    if engine_dir.exists() {
        retry_rename(|| fs::rename(engine_dir, retired_dir)).map_err(|e| {
            format!(
                "Failed to retire the previous AI engine folder {}: {} [FILE_WRITE_FAILED]",
                engine_dir.display(),
                e
            )
        })?;
    }
    if let Err(error) = retry_rename(|| fs::rename(&staged_engine_dir, engine_dir)) {
        if retired_dir.exists() {
            let _ = retry_rename(|| fs::rename(retired_dir, engine_dir));
        }
        return Err(format!(
            "Failed to install the AI engine folder {}: {} [FILE_WRITE_FAILED]",
            engine_dir.display(),
            error
        ));
    }
    let _ = fs::remove_dir_all(retired_dir);
    Ok(())
}

/// Runs a rename of downloaded files again after a short pause while it fails, because a
/// real-time antivirus scan briefly holds new files open. Bounded by RENAME_ATTEMPTS; a missing
/// file or folder is not retried.
fn retry_rename(mut rename: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut attempt = 1;
    loop {
        match rename() {
            Err(error) if error.kind() != io::ErrorKind::NotFound && attempt < RENAME_ATTEMPTS => {
                std::thread::sleep(Duration::from_millis(RENAME_RETRY_MS));
                attempt += 1;
            }
            result => return result,
        }
    }
}

fn remove_dir_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Failed to remove leftover folder {}: {} [FILE_WRITE_FAILED]",
            path.display(),
            error
        )),
    }
}

/// Best-effort removal of the engine files that installs before the engine folder
/// extracted directly into ai_runtime. Models, logs and folders are left untouched.
fn remove_legacy_root_engine_files(runtime_dir: &Path) {
    let Ok(entries) = fs::read_dir(runtime_dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        let is_legacy_engine_file = path.is_file()
            && (path
                .file_name()
                .is_some_and(|name| name == LLAMA_SERVER_MANIFEST_FILENAME)
                || path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        LEGACY_ROOT_ENGINE_FILE_EXTENSIONS
                            .iter()
                            .any(|legacy| extension.eq_ignore_ascii_case(legacy))
                    }));
        if is_legacy_engine_file {
            let _ = fs::remove_file(&path);
        }
    }
}

// ── llama-server process supervision ──

/// Check if a llama-server on a specific port is healthy.
pub async fn check_llama_health_on_port(port: u16, token: &str) -> Result<(), String> {
    let url = format!("http://127.0.0.1:{}/health", port);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .map_err(|e| format!("Failed to build health-check client: {}", e))?;

    let resp = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", token))
        .send()
        .await
        .map_err(|e| format!("llama-server health check failed: {}", e))?;

    let status = resp.status().as_u16();
    if status == 200 || status == 401 {
        // 401 = token rejected but server is alive → still "healthy" for identity check
        let body = resp.text().await.unwrap_or_default();
        if body.contains("ok") || body.contains("healthy") || status == 200 {
            return Ok(());
        }
    }
    if status == 503 {
        return Err("llama-server is loading the model".to_string());
    }
    if status == 404 {
        let url2 = format!("http://127.0.0.1:{}/v1/models", port);
        let resp2 = client
            .get(&url2)
            .header("Authorization", format!("Bearer {}", token))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if resp2.status().as_u16() == 200 {
            return Ok(());
        }
    }
    Err(format!(
        "llama-server not ready on port {} (HTTP {})",
        port, status
    ))
}

/// What llama-server is launched with. A crash restart reuses it unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamaServerLaunch {
    pub model_id: String,
    pub context_tokens: u32,
    pub device: ComputeDevice,
}

/// The active local runtime launch and the compute backend it ended up on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRuntimeSession {
    pub launch: LlamaServerLaunch,
    pub compute_backend: ComputeBackendStatus,
}

/// A llama-server process started by this app, owned by the caller until it is
/// registered in AppState or shut down.
pub struct OwnedLlamaServer {
    pub child: Child,
    pub job: SendHandle,
    pub identity: ServerIdentity,
    pub log_path: PathBuf,
}

fn cpu_inference_threads() -> u32 {
    std::thread::available_parallelism()
        .map(|threads| u32::try_from(threads.get()).unwrap_or(u32::MAX))
        .unwrap_or(LLAMA_SERVER_TRANSLATION_THREADS)
        .min(LLAMA_SERVER_TRANSLATION_THREADS)
}

/// Device, offload and context flags for a launch. Shared flags (model, host, port,
/// key) are added by the caller.
fn llama_server_backend_args(launch: &LlamaServerLaunch, cpu_threads: u32) -> Vec<String> {
    let mut args = match &launch.device {
        ComputeDevice::Gpu { device_id, .. } => vec![
            "-dev".to_string(),
            device_id.clone(),
            "-ngl".to_string(),
            GPU_OFFLOAD_ALL_LAYERS.to_string(),
            "--fit".to_string(),
            "on".to_string(),
            "-fa".to_string(),
            "auto".to_string(),
        ],
        ComputeDevice::Cpu => vec!["-dev".to_string(), "none".to_string()],
    };
    args.extend([
        "-np".to_string(),
        LLAMA_SERVER_PARALLEL_SLOTS.to_string(),
        "-c".to_string(),
        launch.context_tokens.to_string(),
    ]);
    if launch.device == ComputeDevice::Cpu {
        args.extend(["--threads".to_string(), cpu_threads.to_string()]);
    }
    args
}

/// Creates a Job Object that kills its processes when the app exits.
fn create_kill_on_close_job() -> Result<SendHandle, String> {
    // SAFETY: the job handle is owned here and closed on every error path.
    unsafe {
        let job = CreateJobObjectW(None, None)
            .map_err(|e| format!("Failed to create Job Object: {}", e))?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Err(error) = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) {
            let _ = CloseHandle(job);
            return Err(format!("Failed to set Job Object information: {}", error));
        }
        Ok(SendHandle(job))
    }
}

pub fn start_llama_server_for_model(
    local_data_dir: &Path,
    port: u16,
    token: &str,
    launch: &LlamaServerLaunch,
) -> Result<OwnedLlamaServer, String> {
    let server_path = get_server_path(local_data_dir);
    let model_path = get_installed_model_path_for_id(local_data_dir, &launch.model_id)?;

    ensure_readable_regular_file(&server_path, "llama-server executable")?;
    ensure_readable_regular_file(&model_path, "selected GGUF model")?;

    let log_dir = local_data_dir.join(LLAMA_SERVER_LOG_DIR);
    let log_path = log_dir.join(LLAMA_SERVER_LOG_FILENAME);
    let stdout_log = fs::create_dir_all(&log_dir)
        .and_then(|()| File::create(&log_path))
        .map_err(|e| {
            format!(
                "Failed to create llama-server log {}: {} [FILE_WRITE_FAILED]",
                log_path.display(),
                e
            )
        })?;
    let stderr_log = stdout_log.try_clone().map_err(|e| {
        format!(
            "Failed to share llama-server log handle: {} [FILE_WRITE_FAILED]",
            e
        )
    })?;

    let mut command = Command::new(&server_path);
    command
        .arg("-m")
        .arg(&model_path)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--api-key")
        .arg(token)
        .args(llama_server_backend_args(launch, cpu_inference_threads()))
        .stdout(stdout_log)
        .stderr(stderr_log)
        .creation_flags(CREATE_NO_WINDOW);

    let job = create_kill_on_close_job()?;
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            // SAFETY: `job` is an open handle owned by this function.
            let _ = unsafe { CloseHandle(job.0) };
            return Err(format!("Failed to spawn llama-server: {}", error));
        }
    };
    // SAFETY: `job` and the child process handle are open for the duration of the call.
    if let Err(error) =
        unsafe { AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle() as _)) }
    {
        shutdown_llama_server(&mut child, job);
        return Err(format!("Failed to assign process to Job Object: {}", error));
    }

    let identity = ServerIdentity {
        port,
        pid: child.id(),
        session_token: token.to_string(),
        model_path,
        server_path,
    };
    Ok(OwnedLlamaServer {
        child,
        job,
        identity,
        log_path,
    })
}

/// Wait for a started llama-server to become healthy. Fails immediately, with the
/// exit status and the last log lines, if the server process exits first.
pub async fn wait_for_llama_ready(server: &mut OwnedLlamaServer) -> Result<(), String> {
    let port = server.identity.port;
    let start = Instant::now();
    loop {
        let exit_status = server
            .child
            .try_wait()
            .map_err(|e| format!("Failed to check the llama-server process: {}", e))?;
        if let Some(exit_status) = exit_status {
            return Err(llama_server_exit_error(
                exit_status,
                &server.log_path,
                &server.identity.session_token,
            ));
        }
        if start.elapsed() > Duration::from_millis(LLAMA_SERVER_STARTUP_TIMEOUT_MS) {
            return Err(format!(
                "llama-server on port {} failed to become ready within {} seconds",
                port,
                LLAMA_SERVER_STARTUP_TIMEOUT_MS / 1000
            ));
        }
        if check_llama_health_on_port(port, &server.identity.session_token)
            .await
            .is_ok()
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(LLAMA_SERVER_HEALTH_POLL_MS)).await;
    }
}

/// Starts llama-server for `launch` on a free port and returns it once it is healthy.
/// A server that fails to become healthy is shut down before the error is returned.
pub async fn start_healthy_llama_server(
    local_data_dir: &Path,
    launch: &LlamaServerLaunch,
) -> Result<OwnedLlamaServer, String> {
    let port = find_free_port()?;
    let token = generate_session_token();
    let mut server = start_llama_server_for_model(local_data_dir, port, &token, launch)?;
    if let Err(error) = wait_for_llama_ready(&mut server).await {
        shutdown_llama_server(&mut server.child, server.job);
        return Err(error);
    }
    Ok(server)
}

/// Starts llama-server on `launch.device`. When a GPU launch does not become healthy,
/// relaunches once on the CPU with the same model and records why.
/// `gpu_detection_failure` is the reason a CPU launch was chosen because GPU detection
/// failed; it is reported as the CPU fallback reason.
pub async fn start_healthy_llama_server_with_cpu_fallback(
    local_data_dir: &Path,
    launch: LlamaServerLaunch,
    gpu_detection_failure: Option<String>,
) -> Result<(OwnedLlamaServer, LocalRuntimeSession), String> {
    start_with_cpu_fallback(launch, gpu_detection_failure, |launch| async move {
        start_healthy_llama_server(local_data_dir, &launch).await
    })
    .await
}

async fn start_with_cpu_fallback<Server, StartFuture>(
    launch: LlamaServerLaunch,
    gpu_detection_failure: Option<String>,
    start_server: impl Fn(LlamaServerLaunch) -> StartFuture,
) -> Result<(Server, LocalRuntimeSession), String>
where
    StartFuture: std::future::Future<Output = Result<Server, String>>,
{
    let gpu_error = match start_server(launch.clone()).await {
        Ok(server) => {
            let compute_backend = match gpu_detection_failure {
                Some(reason) if launch.device == ComputeDevice::Cpu => {
                    ComputeBackendStatus::cpu_fallback(reason)
                }
                _ => ComputeBackendStatus::for_device(&launch.device),
            };
            return Ok((
                server,
                LocalRuntimeSession {
                    launch,
                    compute_backend,
                },
            ));
        }
        Err(error) if launch.device != ComputeDevice::Cpu => error,
        Err(error) => return Err(error),
    };
    eprintln!("GPU launch of llama-server failed; relaunching on the CPU: {gpu_error}");
    let cpu_launch = LlamaServerLaunch {
        device: ComputeDevice::Cpu,
        ..launch
    };
    let server = start_server(cpu_launch.clone())
        .await
        .map_err(|cpu_error| {
            format!(
                "llama-server failed on the GPU and on the CPU.\nGPU: {gpu_error}\nCPU: {cpu_error}"
            )
        })?;
    Ok((
        server,
        LocalRuntimeSession {
            launch: cpu_launch,
            compute_backend: ComputeBackendStatus::cpu_fallback(
                compute_backend::gpu_start_failure_reason(&gpu_error),
            ),
        },
    ))
}

/// Startup failure message for a server that exited before it became healthy.
fn llama_server_exit_error(
    exit_status: ExitStatus,
    log_path: &Path,
    session_token: &str,
) -> String {
    let exit_status = match exit_status.code() {
        Some(code) => {
            let code = code as u32;
            format!("exit code {code} (0x{code:08X})")
        }
        None => "exit code unavailable".to_string(),
    };
    let log = fs::read(log_path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    format!(
        "llama-server exited before it became ready ({}) [LLAMA_SERVER_EXITED]\nLast lines of {}:\n{}",
        exit_status,
        log_path.display(),
        llama_server_log_tail(log.as_deref(), session_token)
    )
}

/// Last lines of the llama-server log for an error message, with the session API
/// key replaced so it never reaches the UI or a support report.
fn llama_server_log_tail(log: Option<&str>, session_token: &str) -> String {
    let Some(log) = log else {
        return "(llama-server log is unavailable)".to_string();
    };
    let lines = log.lines().collect::<Vec<_>>();
    let tail = lines[lines.len().saturating_sub(LLAMA_SERVER_EXIT_LOG_TAIL_LINES)..].join("\n");
    if tail.trim().is_empty() {
        return "(llama-server wrote no output)".to_string();
    }
    if session_token.is_empty() {
        return tail;
    }
    tail.replace(session_token, REDACTED_SECRET)
}

/// Shut down a running llama-server instance cleanly.
pub fn shutdown_llama_server(child: &mut Child, job: SendHandle) {
    let _ = child.kill();
    let _ = child.wait();
    unsafe {
        let _ = CloseHandle(job.0);
    }
}

/// Compute SHA-256 hash of a file.
/// Used for model integrity verification after download.
pub fn compute_sha256(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};

    let mut file =
        File::open(path).map_err(|e| format!("Failed to open file for checksum: {}", e))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];

    loop {
        let bytes_read = file
            .read(&mut buffer)
            .map_err(|e| format!("Failed to read file for checksum: {}", e))?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }

    Ok(format!("{:x}", hasher.finalize()))
}

fn verified_model_record_path(model_path: &Path) -> PathBuf {
    model_path.with_extension(VERIFIED_MODEL_RECORD_EXTENSION)
}

/// Record of a full SHA-256 verification, bound to the file's current size and
/// modification time.
fn verified_model_record(model_path: &Path, sha256: &str) -> Result<String, String> {
    let metadata = fs::metadata(model_path)
        .map_err(|e| format!("Failed to read model file metadata: {}", e))?;
    let modified_unix_nanos = metadata
        .modified()
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .ok_or_else(|| "Model file modification time is unavailable".to_string())?
        .as_nanos();
    Ok(format!(
        "sha256={}\nsize={}\nmodified_unix_nanos={}\n",
        sha256.to_ascii_lowercase(),
        metadata.len(),
        modified_unix_nanos
    ))
}

fn write_verified_model_record(record_path: &Path, record: &str) {
    if let Err(error) = fs::write(record_path, record) {
        eprintln!(
            "Verified model record {} was not written; the next start re-hashes the model: {}",
            record_path.display(),
            error
        );
    }
}

/// Drops the verification record so the next check hashes the whole model file.
pub fn forget_verified_model_record(model_path: &Path) -> Result<(), String> {
    remove_file_if_present(&verified_model_record_path(model_path))
}

fn remove_file_if_present(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!(
            "Failed to remove {}: {} [FILE_WRITE_FAILED]",
            path.display(),
            error
        )),
    }
}

/// Checks a model file against its pinned SHA-256. The full hash is skipped only when
/// the record of an earlier full verification still matches the file size, modification
/// time and pinned hash; any mismatch hashes the whole file again.
pub fn verify_model_file_sha256(model_path: &Path, expected_sha256: &str) -> Result<(), String> {
    let record = verified_model_record(model_path, expected_sha256)?;
    let record_path = verified_model_record_path(model_path);
    if fs::read_to_string(&record_path).is_ok_and(|existing| existing == record) {
        return Ok(());
    }
    let actual_sha256 = compute_sha256(model_path)?;
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        let _ = fs::remove_file(&record_path);
        return Err(format!(
            "Installed model checksum does not match the pinned manifest [MODEL_FILE_POSTCONDITION_FAILED]\nExpected: {}\nGot:      {}",
            expected_sha256, actual_sha256
        ));
    }
    write_verified_model_record(&record_path, &record);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SESSION_TOKEN: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn llama_server_log_tail_keeps_only_the_last_lines() {
        let log = (1..=30)
            .map(|line| format!("log line {line}"))
            .collect::<Vec<_>>()
            .join("\n");

        let tail = llama_server_log_tail(Some(&log), TEST_SESSION_TOKEN);
        let lines = tail.lines().collect::<Vec<_>>();

        assert_eq!(lines.len(), LLAMA_SERVER_EXIT_LOG_TAIL_LINES);
        assert_eq!(lines.first(), Some(&"log line 11"));
        assert_eq!(lines.last(), Some(&"log line 30"));
    }

    #[test]
    fn llama_server_log_tail_redacts_session_token() {
        let log = format!(
            "main: loading model\nmain: api_keys = {TEST_SESSION_TOKEN}\nerror: bind failed for {TEST_SESSION_TOKEN}-session\n"
        );

        let tail = llama_server_log_tail(Some(&log), TEST_SESSION_TOKEN);

        assert!(!tail.contains(TEST_SESSION_TOKEN));
        assert!(tail.contains("main: api_keys = [redacted]"));
        assert!(tail.contains("error: bind failed for [redacted]-session"));
    }

    #[test]
    fn llama_server_log_tail_reports_missing_or_empty_log() {
        assert_eq!(
            llama_server_log_tail(None, TEST_SESSION_TOKEN),
            "(llama-server log is unavailable)"
        );
        assert_eq!(
            llama_server_log_tail(Some("\n\n"), TEST_SESSION_TOKEN),
            "(llama-server wrote no output)"
        );
    }

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kotone_runtime_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn write_log_with_session_token(log_dir: &Path) -> PathBuf {
        let log_path = log_dir.join(LLAMA_SERVER_LOG_FILENAME);
        fs::write(
            &log_path,
            format!("main: api_keys = {TEST_SESSION_TOKEN}\nerror: failed to allocate KV cache\n"),
        )
        .expect("write log");
        log_path
    }

    fn assert_exit_error_reports_status_and_redacted_tail(exit_error: &str) {
        assert!(
            exit_error.contains("exit code 3 (0x00000003)"),
            "{exit_error}"
        );
        assert!(exit_error.contains("[LLAMA_SERVER_EXITED]"));
        assert!(exit_error.contains("error: failed to allocate KV cache"));
        assert!(exit_error.contains("main: api_keys = [redacted]"));
        assert!(!exit_error.contains(TEST_SESSION_TOKEN));
    }

    fn write_engine_zip(zip_path: &Path, entries: &[&str]) {
        use zip::write::SimpleFileOptions;
        let mut writer = zip::ZipWriter::new(File::create(zip_path).expect("create zip"));
        for entry in entries {
            writer
                .start_file(*entry, SimpleFileOptions::default())
                .expect("start zip entry");
            writer.write_all(b"engine").expect("write zip entry");
        }
        writer.finish().expect("finish zip");
    }

    fn sorted_file_names(dir: &Path) -> Vec<String> {
        let mut names = fs::read_dir(dir)
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[test]
    fn startup_exit_error_reports_exit_status_and_redacted_log_tail() {
        let log_dir = temp_test_dir("exit_error_log");
        let log_path = write_log_with_session_token(&log_dir);
        let exit_status = Command::new("cmd")
            .args(["/C", "exit 3"])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .expect("run short-lived process");

        let exit_error = llama_server_exit_error(exit_status, &log_path, TEST_SESSION_TOKEN);
        let _ = fs::remove_dir_all(&log_dir);

        assert_exit_error_reports_status_and_redacted_tail(&exit_error);
    }

    #[tokio::test]
    async fn readiness_wait_fails_fast_when_the_owned_process_exits() {
        let log_dir = temp_test_dir("readiness_exit");
        let log_path = write_log_with_session_token(&log_dir);
        let job = create_kill_on_close_job().expect("create job");
        let child = Command::new("cmd")
            .args(["/C", "exit 3"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn short-lived process");
        let mut server = OwnedLlamaServer {
            identity: ServerIdentity {
                port: find_free_port().expect("free port"),
                pid: child.id(),
                session_token: TEST_SESSION_TOKEN.to_string(),
                model_path: PathBuf::new(),
                server_path: PathBuf::new(),
            },
            child,
            job,
            log_path,
        };

        let started = Instant::now();
        let result = wait_for_llama_ready(&mut server).await;
        shutdown_llama_server(&mut server.child, server.job);
        let _ = fs::remove_dir_all(&log_dir);

        let exit_error = result.expect_err("exited process is reported");
        assert_exit_error_reports_status_and_redacted_tail(&exit_error);
        assert!(started.elapsed() < Duration::from_millis(LLAMA_SERVER_STARTUP_TIMEOUT_MS));
    }

    #[test]
    fn gpu_launch_offloads_all_layers_to_the_selected_device() {
        let launch = LlamaServerLaunch {
            model_id: DEFAULT_MODEL_ID.to_string(),
            context_tokens: VN_TRANSLATION_CONTEXT_TOKENS,
            device: ComputeDevice::Gpu {
                device_id: "Vulkan1".to_string(),
                device_name: "NVIDIA GeForce GTX 1650 with Max-Q Design".to_string(),
            },
        };

        assert_eq!(
            llama_server_backend_args(&launch, 6),
            [
                "-dev", "Vulkan1", "-ngl", "999", "--fit", "on", "-fa", "auto", "-np", "1", "-c",
                "8192"
            ]
        );
    }

    #[test]
    fn cpu_launch_disables_offload_and_bounds_threads() {
        let launch = LlamaServerLaunch {
            model_id: DEFAULT_MODEL_ID.to_string(),
            context_tokens: VN_TRANSLATION_CONTEXT_TOKENS,
            device: ComputeDevice::Cpu,
        };

        assert_eq!(
            llama_server_backend_args(&launch, 6),
            ["-dev", "none", "-np", "1", "-c", "8192", "--threads", "6"]
        );
        let threads = cpu_inference_threads();
        assert!((1..=LLAMA_SERVER_TRANSLATION_THREADS).contains(&threads));
    }

    #[test]
    fn engine_install_replaces_the_previous_engine_folder_completely() {
        let data_dir = temp_test_dir("engine_install");
        let engine_dir = get_runtime_engine_dir(&data_dir);
        fs::create_dir_all(&engine_dir).expect("create old engine");
        fs::write(engine_dir.join("ggml-cpu-old.dll"), b"old").expect("write stale file");
        let zip_path = data_dir.join("engine.zip");
        write_engine_zip(
            &zip_path,
            &[
                "build/bin/llama-server.exe",
                "build/bin/ggml.dll",
                "build/bin/llama.dll",
                "build/bin/ggml-vulkan.dll",
                "build/bin/ggml-cpu-haswell.dll",
            ],
        );

        install_runtime_engine_from_zip(&zip_path, &data_dir).expect("install engine");

        let installed = sorted_file_names(&engine_dir);
        let manifest_matches = runtime_engine_manifest_matches_current_release(&data_dir);
        let leftovers = [
            engine_dir.with_extension("staging"),
            engine_dir.with_extension("previous"),
        ]
        .iter()
        .any(|path| path.exists());
        let _ = fs::remove_dir_all(&data_dir);

        assert_eq!(
            installed,
            [
                "ggml-cpu-haswell.dll",
                "ggml-vulkan.dll",
                "ggml.dll",
                "llama-server.exe",
                "llama.dll",
                LLAMA_SERVER_MANIFEST_FILENAME,
            ]
        );
        assert!(manifest_matches);
        assert!(!leftovers);
    }

    #[test]
    fn engine_install_keeps_the_previous_engine_when_the_archive_is_incomplete() {
        let data_dir = temp_test_dir("engine_install_incomplete");
        let engine_dir = get_runtime_engine_dir(&data_dir);
        fs::create_dir_all(&engine_dir).expect("create old engine");
        fs::write(engine_dir.join(LLAMA_SERVER_EXECUTABLE), b"old").expect("write old server");
        let zip_path = data_dir.join("engine.zip");
        write_engine_zip(&zip_path, &["llama-server.exe", "ggml.dll", "llama.dll"]);

        let result = install_runtime_engine_from_zip(&zip_path, &data_dir);
        let old_server = fs::read(engine_dir.join(LLAMA_SERVER_EXECUTABLE)).ok();
        let staging_left = engine_dir.with_extension("staging").exists();
        let _ = fs::remove_dir_all(&data_dir);

        let error = result.expect_err("missing ggml-vulkan.dll is rejected");
        assert!(error.contains("ggml-vulkan.dll"), "{error}");
        assert!(error.contains("[MODEL_VERIFICATION_FAILED]"), "{error}");
        assert_eq!(old_server.as_deref(), Some(&b"old"[..]));
        assert!(!staging_left);
    }

    #[test]
    fn legacy_root_engine_files_are_removed_without_touching_models() {
        let data_dir = temp_test_dir("legacy_root_engine");
        let runtime_dir = get_ai_runtime_dir(&data_dir);
        fs::create_dir_all(get_runtime_engine_dir(&data_dir)).expect("create engine dir");
        fs::create_dir_all(get_models_dir(&data_dir)).expect("create models dir");
        for file in [
            "llama-server.exe",
            "ggml-cpu-x64.dll",
            LLAMA_SERVER_MANIFEST_FILENAME,
            "qwen3-5-4b-q4-k-m.gguf",
        ] {
            fs::write(runtime_dir.join(file), b"file").expect("write runtime file");
        }

        remove_legacy_root_engine_files(&runtime_dir);
        let remaining = sorted_file_names(&runtime_dir);
        let _ = fs::remove_dir_all(&data_dir);

        assert_eq!(remaining, ["engine", "models", "qwen3-5-4b-q4-k-m.gguf"]);
    }

    #[test]
    fn verified_model_record_skips_rehash_only_while_size_and_mtime_match() {
        let dir = temp_test_dir("verified_model_record");
        let model_path = dir.join("model.gguf");
        fs::write(&model_path, b"model-bytes").expect("write model");
        let pinned_sha256 = compute_sha256(&model_path).expect("hash model");
        let set_modified = |modified: std::time::SystemTime| {
            File::options()
                .write(true)
                .open(&model_path)
                .and_then(|file| file.set_modified(modified))
                .expect("set model mtime")
        };

        verify_model_file_sha256(&model_path, &pinned_sha256).expect("first full verification");
        let record_written = verified_model_record_path(&model_path).exists();

        // Same size and restored mtime: the record is trusted and the content is not re-read.
        let recorded_mtime = fs::metadata(&model_path)
            .and_then(|m| m.modified())
            .expect("mtime");
        fs::write(&model_path, b"MODEL-BYTES").expect("overwrite model");
        set_modified(recorded_mtime);
        let trusted = verify_model_file_sha256(&model_path, &pinned_sha256);

        // A changed mtime invalidates the record and exposes the changed content.
        set_modified(recorded_mtime + Duration::from_secs(60));
        let changed = verify_model_file_sha256(&model_path, &pinned_sha256);
        let record_removed = !verified_model_record_path(&model_path).exists();

        // A record for one pinned hash is never trusted for another.
        fs::write(&model_path, b"model-bytes").expect("restore model");
        verify_model_file_sha256(&model_path, &pinned_sha256).expect("second full verification");
        let other_pin = verify_model_file_sha256(&model_path, &"0".repeat(64));
        let _ = fs::remove_dir_all(&dir);

        assert!(record_written);
        assert!(trusted.is_ok());
        assert!(changed
            .expect_err("changed mtime re-hashes")
            .contains("[MODEL_FILE_POSTCONDITION_FAILED]"));
        assert!(record_removed);
        assert!(other_pin
            .expect_err("other pin re-hashes")
            .contains("[MODEL_FILE_POSTCONDITION_FAILED]"));
    }

    #[test]
    fn forgotten_verified_model_record_forces_a_full_hash() {
        let dir = temp_test_dir("forget_verified_model_record");
        let model_path = dir.join("model.gguf");
        fs::write(&model_path, b"model-bytes").expect("write model");
        let pinned_sha256 = compute_sha256(&model_path).expect("hash model");
        verify_model_file_sha256(&model_path, &pinned_sha256).expect("first full verification");
        let recorded_mtime = fs::metadata(&model_path)
            .and_then(|m| m.modified())
            .expect("mtime");
        fs::write(&model_path, b"MODEL-BYTES").expect("overwrite model");
        File::options()
            .write(true)
            .open(&model_path)
            .and_then(|file| file.set_modified(recorded_mtime))
            .expect("restore mtime");

        forget_verified_model_record(&model_path).expect("forget record");
        let result = verify_model_file_sha256(&model_path, &pinned_sha256);
        forget_verified_model_record(&model_path).expect("forget missing record");
        let _ = fs::remove_dir_all(&dir);

        assert!(result
            .expect_err("full hash detects the changed content")
            .contains("[MODEL_FILE_POSTCONDITION_FAILED]"));
    }

    #[test]
    fn engine_folder_rename_is_retried_a_bounded_number_of_times() {
        let calls = std::cell::Cell::new(0);
        let failing_rename = |kind: io::ErrorKind, failures: u32| {
            calls.set(0);
            retry_rename(|| {
                calls.set(calls.get() + 1);
                if calls.get() <= failures {
                    Err(io::Error::from(kind))
                } else {
                    Ok(())
                }
            })
            .map(|()| calls.get())
            .map_err(|error| (error.kind(), calls.get()))
        };

        assert_eq!(failing_rename(io::ErrorKind::PermissionDenied, 2), Ok(3));
        assert_eq!(
            failing_rename(io::ErrorKind::PermissionDenied, u32::MAX),
            Err((io::ErrorKind::PermissionDenied, RENAME_ATTEMPTS))
        );
        assert_eq!(
            failing_rename(io::ErrorKind::NotFound, u32::MAX),
            Err((io::ErrorKind::NotFound, 1))
        );
    }

    fn launch_on(device: ComputeDevice) -> LlamaServerLaunch {
        LlamaServerLaunch {
            model_id: DEFAULT_MODEL_ID.to_string(),
            context_tokens: VN_TRANSLATION_CONTEXT_TOKENS,
            device,
        }
    }

    fn discrete_gpu() -> ComputeDevice {
        ComputeDevice::Gpu {
            device_id: "Vulkan1".to_string(),
            device_name: "NVIDIA GeForce GTX 1650 with Max-Q Design".to_string(),
        }
    }

    /// Runs the CPU-fallback launcher with a stand-in starter that fails on the given
    /// devices, and returns the outcome and every device it tried to launch on.
    async fn launch_with_failures(
        launch: LlamaServerLaunch,
        gpu_detection_failure: Option<String>,
        failing_devices: &[ComputeDevice],
    ) -> (
        Result<(&'static str, LocalRuntimeSession), String>,
        Vec<ComputeDevice>,
    ) {
        let attempted = std::cell::RefCell::new(Vec::new());
        let result = start_with_cpu_fallback(launch, gpu_detection_failure, |launch| {
            attempted.borrow_mut().push(launch.device.clone());
            let result = if failing_devices.contains(&launch.device) {
                Err(match launch.device {
                    ComputeDevice::Gpu { .. } => "llama-server exited before it became ready (exit code 1)\nvk::Device::allocateMemory: ErrorOutOfDeviceMemory".to_string(),
                    ComputeDevice::Cpu => "llama-server exited before it became ready (exit code 3)".to_string(),
                })
            } else {
                Ok("server")
            };
            async move { result }
        })
        .await;
        (result, attempted.into_inner())
    }

    #[tokio::test]
    async fn failed_gpu_launch_is_relaunched_once_on_the_cpu_with_the_reason() {
        let (result, attempted) =
            launch_with_failures(launch_on(discrete_gpu()), None, &[discrete_gpu()]).await;

        let (_, session) = result.expect("CPU relaunch succeeds");
        assert_eq!(attempted, [discrete_gpu(), ComputeDevice::Cpu]);
        assert_eq!(session.launch, launch_on(ComputeDevice::Cpu));
        assert_eq!(
            session.compute_backend,
            ComputeBackendStatus::cpu_fallback("GPU start failed: out of memory".to_string())
        );
    }

    #[tokio::test]
    async fn successful_launch_reports_its_backend_without_a_relaunch() {
        let (gpu, gpu_attempts) = launch_with_failures(launch_on(discrete_gpu()), None, &[]).await;
        let (cpu, cpu_attempts) = launch_with_failures(
            launch_on(ComputeDevice::Cpu),
            Some("GPU detection failed: timed out".to_string()),
            &[],
        )
        .await;

        let (_, gpu_session) = gpu.expect("GPU launch");
        assert_eq!(gpu_attempts, [discrete_gpu()]);
        assert_eq!(gpu_session.launch, launch_on(discrete_gpu()));
        assert_eq!(
            gpu_session.compute_backend,
            ComputeBackendStatus::for_device(&discrete_gpu())
        );
        let (_, cpu_session) = cpu.expect("CPU launch");
        assert_eq!(cpu_attempts, [ComputeDevice::Cpu]);
        assert_eq!(
            cpu_session.compute_backend,
            ComputeBackendStatus::cpu_fallback("GPU detection failed: timed out".to_string())
        );
    }

    #[tokio::test]
    async fn failed_cpu_launch_is_not_relaunched() {
        let (cpu_only, cpu_attempts) =
            launch_with_failures(launch_on(ComputeDevice::Cpu), None, &[ComputeDevice::Cpu]).await;
        let (both, both_attempts) = launch_with_failures(
            launch_on(discrete_gpu()),
            None,
            &[discrete_gpu(), ComputeDevice::Cpu],
        )
        .await;

        assert_eq!(cpu_attempts, [ComputeDevice::Cpu]);
        assert_eq!(
            cpu_only.expect_err("CPU launch fails"),
            "llama-server exited before it became ready (exit code 3)"
        );
        assert_eq!(both_attempts, [discrete_gpu(), ComputeDevice::Cpu]);
        let error = both.expect_err("both launches fail");
        assert!(error.starts_with("llama-server failed on the GPU and on the CPU."));
        assert!(error.contains("GPU: llama-server exited"), "{error}");
        assert!(error.contains("CPU: llama-server exited"), "{error}");
    }
}
