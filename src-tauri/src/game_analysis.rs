//! Read-only game installation analyzer for the K1 Analyzer gate.
//!
//! This module only inspects filesystem metadata and bounded directory
//! structure. It does not execute binaries, load DLLs, or write to the game
//! installation.

use crate::source_capability::{self, TranslationSupport};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};

pub const ANALYSIS_TIMEOUT_SECS: u64 = 15;
const DEFAULT_MAX_FILES: usize = 20_000;
const DEFAULT_MAX_DEPTH: usize = 6;
const DEFAULT_MAX_HASH_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SIBLING_SUMMARY: usize = 32;
/// Shown when Kotone cannot patch the game's text yet; the on-screen overlay was removed.
const UNSUPPORTED_GAME_RECOMMENDATION: &str = "Not Supported Yet";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GameAnalysisInputKind {
    Executable,
    Directory,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    UnityMono,
    UnityIl2Cpp,
    Renpy,
    RpgMaker,
    Kirikiri,
    TyranoScript,
    Nscripter,
    SiglusEngine,
    ArtemisSystemNnn,
    Iga0Himorogi,
    Unreal,
    Unknown,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceTier {
    High,
    Medium,
    Low,
    None,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExecutableArchitecture {
    X86,
    X64,
    Arm64,
    Unknown,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SafetyClass {
    SafeOffline,
    LikelyOffline,
    UnknownMixed,
    OnlineOrAntiCheatRisk,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RiskSignalLevel {
    Informational,
    Warning,
    Blocking,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    Supported,
    Candidate,
    ManualReview,
    Unsupported,
    RequiresVerifiedAdapter,
    Blocked,
    Available,
    RecommendedFallback,
    Restricted,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BridgeAdapterKind {
    BepinexHarmony,
    KirikiriTvpPlugin,
    RgssTextHook,
    RenpyRuntimeHook,
    Unknown,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InjectionMethod {
    BepinexHarmony,
    NativePlugin,
    ScriptHook,
    RuntimePatch,
    None,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AdapterComplexity {
    Low,
    Medium,
    High,
    Blocked,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BridgeAdapterCandidate {
    pub kind: BridgeAdapterKind,
    pub compatible: bool,
    pub injection_method: InjectionMethod,
    pub blocking_reasons: Vec<String>,
    pub estimated_complexity: AdapterComplexity,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AnalysisEvidence {
    pub category: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GameIdentityCandidate {
    pub name: String,
    pub root_dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable_path: Option<String>,
    pub confidence: ConfidenceTier,
    pub evidence: Vec<AnalysisEvidence>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct EngineDetection {
    pub detected_engine: EngineKind,
    pub confidence: ConfidenceTier,
    pub evidence: Vec<AnalysisEvidence>,
    pub contradictory_evidence: Vec<AnalysisEvidence>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ExecutableMetadata {
    pub filename: String,
    pub canonical_path: String,
    pub architecture: ExecutableArchitecture,
    pub file_size: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_modified_unix_secs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company_name: Option<String>,
    pub sibling_directory_structure: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RiskSignal {
    pub level: RiskSignalLevel,
    pub name: String,
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SafetyClassification {
    pub classification: SafetyClass,
    pub reasons: Vec<String>,
    pub risk_signals: Vec<RiskSignal>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CapabilityAssessment {
    pub static_patch: CapabilityStatus,
    pub game_bridge: CapabilityStatus,
    pub game_bridge_supported: bool,
    pub bridge_adapter_candidates: Vec<BridgeAdapterCandidate>,
    pub bridge_blocking_reasons: Vec<String>,
    pub overlay: CapabilityStatus,
    pub recommended_translation_mode: String,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AnalysisLimits {
    pub files_scanned: usize,
    pub directories_scanned: usize,
    pub files_skipped: usize,
    pub max_files: usize,
    pub max_depth: usize,
    pub permission_denied: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GameAnalysisReport {
    pub analysis_id: String,
    pub requested_path: String,
    pub canonical_path: String,
    pub input_kind: GameAnalysisInputKind,
    pub identity: GameIdentityCandidate,
    pub engine: EngineDetection,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub executable: Option<ExecutableMetadata>,
    pub safety: SafetyClassification,
    pub capabilities: CapabilityAssessment,
    /// Whether Start translation would accept the game.
    pub translation_support: TranslationSupport,
    pub evidence: Vec<AnalysisEvidence>,
    pub warnings: Vec<String>,
    pub limits: AnalysisLimits,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalysisError {
    pub code: &'static str,
    pub message: String,
}

impl AnalysisError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn to_client_message(&self) -> String {
        format!("{} [{}]", self.message, self.code)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnalysisCancelReason {
    UserRequested,
    Superseded,
    CloseUnloadCleanup,
    Timeout,
}

impl AnalysisCancelReason {
    pub fn as_log_value(self) -> &'static str {
        match self {
            Self::UserRequested => "user_requested",
            Self::Superseded => "superseded",
            Self::CloseUnloadCleanup => "close_unload_cleanup",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AnalysisRun {
    pub analysis_id: String,
    generation: u64,
    pub cancel_flag: Arc<AtomicBool>,
    cancel_reason: Arc<Mutex<Option<AnalysisCancelReason>>>,
}

impl AnalysisRun {
    pub(crate) fn cancel_with_reason(&self, reason: AnalysisCancelReason) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.cancel_reason.lock() {
            *guard = Some(reason);
        }
    }

    pub fn cancel_reason(&self) -> Option<AnalysisCancelReason> {
        self.cancel_reason.lock().ok().and_then(|guard| *guard)
    }
}

#[derive(Debug, Default)]
pub struct GameAnalysisState {
    current: Option<AnalysisRun>,
    generation: u64,
}

impl GameAnalysisState {
    pub fn start(&mut self, analysis_id: String) -> AnalysisRun {
        if let Some(active) = &self.current {
            active.cancel_with_reason(AnalysisCancelReason::Superseded);
        }

        self.generation = self.generation.saturating_add(1);
        let run = AnalysisRun {
            analysis_id,
            generation: self.generation,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_reason: Arc::new(Mutex::new(None)),
        };
        self.current = Some(run.clone());
        run
    }

    pub fn cancel(&mut self, analysis_id: &str) -> bool {
        let Some(active) = &self.current else {
            return false;
        };
        if active.analysis_id != analysis_id {
            return false;
        }
        active.cancel_with_reason(AnalysisCancelReason::UserRequested);
        self.current = None;
        true
    }

    pub fn cancel_active_for_cleanup(&mut self) -> Option<String> {
        let active = self.current.take()?;
        active.cancel_with_reason(AnalysisCancelReason::CloseUnloadCleanup);
        Some(active.analysis_id)
    }

    pub fn is_current(&self, run: &AnalysisRun) -> bool {
        self.current.as_ref().is_some_and(|active| {
            active.analysis_id == run.analysis_id
                && active.generation == run.generation
                && !active.cancel_flag.load(Ordering::SeqCst)
        })
    }

    pub fn finish(&mut self, run: &AnalysisRun) {
        if self.current.as_ref().is_some_and(|active| {
            active.analysis_id == run.analysis_id && active.generation == run.generation
        }) {
            self.current = None;
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct AnalyzerOptions {
    max_files: usize,
    max_depth: usize,
    max_hash_bytes: u64,
}

impl Default for AnalyzerOptions {
    fn default() -> Self {
        Self {
            max_files: DEFAULT_MAX_FILES,
            max_depth: DEFAULT_MAX_DEPTH,
            max_hash_bytes: DEFAULT_MAX_HASH_BYTES,
        }
    }
}

#[derive(Debug, Clone)]
struct ScannedEntry {
    relative_path: String,
    canonical_path: PathBuf,
    file_name_lower: String,
    is_dir: bool,
}

#[derive(Debug)]
struct DirectoryScan {
    root: PathBuf,
    entries: Vec<ScannedEntry>,
    limits: AnalysisLimits,
    evidence: Vec<AnalysisEvidence>,
}

impl DirectoryScan {
    fn new(root: PathBuf, options: AnalyzerOptions) -> Self {
        Self {
            root,
            entries: Vec::new(),
            limits: AnalysisLimits {
                files_scanned: 0,
                directories_scanned: 0,
                files_skipped: 0,
                max_files: options.max_files,
                max_depth: options.max_depth,
                permission_denied: 0,
                truncated: false,
            },
            evidence: Vec::new(),
        }
    }

    fn collect(
        &mut self,
        dir: &Path,
        depth: usize,
        options: AnalyzerOptions,
        cancel_flag: &AtomicBool,
    ) -> Result<(), AnalysisError> {
        check_cancel(cancel_flag)?;
        if depth > options.max_depth || self.limits.truncated {
            self.limits.truncated = true;
            return Ok(());
        }

        self.limits.directories_scanned = self.limits.directories_scanned.saturating_add(1);
        let read_dir = match fs::read_dir(dir) {
            Ok(read_dir) => read_dir,
            Err(err) => {
                self.record_read_dir_error(dir, &err);
                return Ok(());
            }
        };

        for entry in read_dir {
            check_cancel(cancel_flag)?;
            if self.entries.len() >= options.max_files {
                self.limits.truncated = true;
                self.limits.files_skipped = self.limits.files_skipped.saturating_add(1);
                break;
            }

            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    self.record_read_dir_error(dir, &err);
                    continue;
                }
            };

            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(err) => {
                    self.record_read_dir_error(&entry.path(), &err);
                    continue;
                }
            };

            if file_type.is_symlink() {
                self.limits.files_skipped = self.limits.files_skipped.saturating_add(1);
                self.evidence.push(AnalysisEvidence::new(
                    "path_safety",
                    Some(display_path(&entry.path())),
                    "Skipped symlink/reparse point during read-only bounded scan",
                ));
                continue;
            }

            let canonical = match entry.path().canonicalize() {
                Ok(path) => path,
                Err(err) => {
                    self.record_read_dir_error(&entry.path(), &err);
                    continue;
                }
            };

            if !canonical.starts_with(&self.root) {
                self.limits.files_skipped = self.limits.files_skipped.saturating_add(1);
                self.evidence.push(AnalysisEvidence::new(
                    "path_safety",
                    Some(display_path(&canonical)),
                    "Skipped path whose canonical target leaves the selected installation root",
                ));
                continue;
            }

            let relative_path = relative_display(&self.root, &canonical);
            let file_name_lower = canonical
                .file_name()
                .map(|name| name.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            if file_type.is_dir() {
                self.entries.push(ScannedEntry {
                    relative_path,
                    canonical_path: canonical.clone(),
                    file_name_lower,
                    is_dir: true,
                });
                self.collect(&canonical, depth.saturating_add(1), options, cancel_flag)?;
            } else if file_type.is_file() {
                self.limits.files_scanned = self.limits.files_scanned.saturating_add(1);
                self.entries.push(ScannedEntry {
                    relative_path,
                    canonical_path: canonical,
                    file_name_lower,
                    is_dir: false,
                });
            } else {
                self.limits.files_skipped = self.limits.files_skipped.saturating_add(1);
            }
        }

        Ok(())
    }

    fn record_read_dir_error(&mut self, path: &Path, err: &io::Error) {
        if err.kind() == io::ErrorKind::PermissionDenied {
            self.limits.permission_denied = self.limits.permission_denied.saturating_add(1);
            self.evidence.push(AnalysisEvidence::new(
                "permission_denied",
                Some(display_path(path)),
                "Permission denied while reading part of the selected installation",
            ));
        } else {
            self.limits.files_skipped = self.limits.files_skipped.saturating_add(1);
            self.evidence.push(AnalysisEvidence::new(
                "scan_warning",
                Some(display_path(path)),
                format!("Skipped unreadable path: {}", sanitize_io_kind(err)),
            ));
        }
    }
}

impl AnalysisEvidence {
    fn new(
        category: impl Into<String>,
        path: Option<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            category: category.into(),
            path,
            description: description.into(),
        }
    }
}

pub fn analyze_game_path(
    input_path: &Path,
    analysis_id: &str,
    cancel_flag: &AtomicBool,
) -> Result<GameAnalysisReport, AnalysisError> {
    analyze_game_path_with_options(
        input_path,
        analysis_id,
        cancel_flag,
        AnalyzerOptions::default(),
    )
}

fn analyze_game_path_with_options(
    input_path: &Path,
    analysis_id: &str,
    cancel_flag: &AtomicBool,
    options: AnalyzerOptions,
) -> Result<GameAnalysisReport, AnalysisError> {
    let started = Instant::now();
    check_cancel(cancel_flag)?;

    if analysis_id.trim().is_empty() {
        return Err(AnalysisError::new(
            "ANALYSIS_ID_EMPTY",
            "Analysis ID is required",
        ));
    }

    if input_path.as_os_str().is_empty() {
        return Err(AnalysisError::new("PATH_EMPTY", "Path is required"));
    }

    let requested_path = display_path(input_path);
    let canonical_path = input_path.canonicalize().map_err(|err| {
        AnalysisError::new(
            "INVALID_PATH",
            format!("Selected path cannot be read: {}", sanitize_io_kind(&err)),
        )
    })?;

    let metadata = fs::metadata(&canonical_path).map_err(|err| {
        AnalysisError::new(
            "INVALID_PATH",
            format!(
                "Selected path metadata cannot be read: {}",
                sanitize_io_kind(&err)
            ),
        )
    })?;

    let (input_kind, root_dir, selected_executable) = if metadata.is_file() {
        if !is_executable_path(&canonical_path) {
            return Err(AnalysisError::new(
                "UNSUPPORTED_PATH",
                "Selected file is not a supported Windows executable",
            ));
        }
        let parent = canonical_path.parent().ok_or_else(|| {
            AnalysisError::new(
                "UNSUPPORTED_PATH",
                "Selected executable does not have a parent installation directory",
            )
        })?;
        (
            GameAnalysisInputKind::Executable,
            parent.to_path_buf(),
            Some(canonical_path.clone()),
        )
    } else if metadata.is_dir() {
        (
            GameAnalysisInputKind::Directory,
            canonical_path.clone(),
            None,
        )
    } else {
        return Err(AnalysisError::new(
            "UNSUPPORTED_PATH",
            "Selected path is neither a file nor a directory",
        ));
    };

    let mut scan = DirectoryScan::new(root_dir.clone(), options);
    scan.collect(&root_dir, 0, options, cancel_flag)?;
    check_cancel(cancel_flag)?;

    // A helper program saved or picked for the game gives way to the game's own program.
    let executable_path = selected_executable
        .filter(|path| {
            !path
                .file_name()
                .is_some_and(|name| is_helper_program(&name.to_string_lossy().to_lowercase()))
        })
        .or_else(|| select_executable_candidate(&scan.entries));
    let executable = match executable_path.as_ref() {
        Some(path) => build_executable_metadata(path, &scan, options.max_hash_bytes, cancel_flag)?,
        None => None,
    };
    let engine = detect_engine(&scan.entries);
    let safety = classify_safety(&scan.entries, &engine);
    let capabilities = assess_capabilities(&engine, &safety);
    let translation_support = source_capability::translation_support(
        &root_dir,
        &engine.detected_engine,
        safety.classification == SafetyClass::OnlineOrAntiCheatRisk,
    )
    .map_err(|err| AnalysisError::new(err.code, err.message))?;
    check_cancel(cancel_flag)?;
    let identity = build_identity(&root_dir, executable_path.as_ref(), &input_kind);

    let mut evidence = scan.evidence;
    evidence.push(AnalysisEvidence::new(
        "input",
        Some(display_path(&canonical_path)),
        match input_kind {
            GameAnalysisInputKind::Executable => "Selected executable canonicalized successfully",
            GameAnalysisInputKind::Directory => {
                "Selected installation directory canonicalized successfully"
            }
        },
    ));

    if scan.limits.truncated {
        evidence.push(AnalysisEvidence::new(
            "scan_limit",
            Some(display_path(&root_dir)),
            "Directory scan reached configured bounds before visiting every entry",
        ));
    }

    let mut warnings = Vec::new();
    if scan.limits.permission_denied > 0 {
        warnings.push(format!(
            "{} path(s) could not be scanned because permission was denied",
            scan.limits.permission_denied
        ));
    }
    if scan.limits.truncated {
        warnings.push("Scan was truncated by the configured file/depth bounds".to_string());
    }
    if safety.classification == SafetyClass::SafeOffline {
        warnings.push(
            "Safe Offline means no known risk signal was found in this bounded scan, not a 100% offline guarantee"
                .to_string(),
        );
    }

    Ok(GameAnalysisReport {
        analysis_id: analysis_id.to_string(),
        requested_path,
        canonical_path: display_path(&canonical_path),
        input_kind,
        identity,
        engine,
        executable,
        safety,
        capabilities,
        translation_support,
        evidence,
        warnings,
        limits: scan.limits,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

fn check_cancel(cancel_flag: &AtomicBool) -> Result<(), AnalysisError> {
    if cancel_flag.load(Ordering::SeqCst) {
        Err(AnalysisError::new(
            "ANALYSIS_CANCELED",
            "Game analysis was canceled",
        ))
    } else {
        Ok(())
    }
}

fn is_executable_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.to_string_lossy().eq_ignore_ascii_case("exe"))
}

fn build_identity(
    root_dir: &Path,
    executable_path: Option<&PathBuf>,
    input_kind: &GameAnalysisInputKind,
) -> GameIdentityCandidate {
    let mut evidence = Vec::new();
    let (name, confidence) = if let Some(exe) = executable_path {
        evidence.push(AnalysisEvidence::new(
            "identity",
            Some(display_path(exe)),
            "Executable candidate found without executing it",
        ));
        (
            exe.file_stem()
                .map(|name| name.to_string_lossy().to_string())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "Unknown Game".to_string()),
            match input_kind {
                GameAnalysisInputKind::Executable => ConfidenceTier::High,
                GameAnalysisInputKind::Directory => ConfidenceTier::Medium,
            },
        )
    } else {
        evidence.push(AnalysisEvidence::new(
            "identity",
            Some(display_path(root_dir)),
            "No executable candidate found in bounded scan; using directory name",
        ));
        (
            root_dir
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "Unknown Game".to_string()),
            ConfidenceTier::Low,
        )
    };

    GameIdentityCandidate {
        name,
        root_dir: display_path(root_dir),
        executable_path: executable_path.map(|path| display_path(path)),
        confidence,
        evidence,
    }
}

fn build_executable_metadata(
    executable_path: &Path,
    scan: &DirectoryScan,
    max_hash_bytes: u64,
    cancel_flag: &AtomicBool,
) -> Result<Option<ExecutableMetadata>, AnalysisError> {
    let metadata = match fs::metadata(executable_path) {
        Ok(metadata) => metadata,
        Err(_) => return Ok(None),
    };
    let filename = executable_path
        .file_name()
        .map(|name| name.to_string_lossy().to_string());
    let Some(filename) = filename else {
        return Ok(None);
    };
    let last_modified_unix_secs = metadata
        .modified()
        .ok()
        .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs());

    Ok(Some(ExecutableMetadata {
        filename,
        canonical_path: display_path(executable_path),
        architecture: detect_executable_architecture(executable_path)
            .unwrap_or(ExecutableArchitecture::Unknown),
        file_size: metadata.len(),
        last_modified_unix_secs,
        sha256: hash_file_if_bounded(executable_path, metadata.len(), max_hash_bytes, cancel_flag)?,
        product_name: None,
        company_name: None,
        sibling_directory_structure: summarize_siblings(scan),
    }))
}

fn detect_executable_architecture(path: &Path) -> Option<ExecutableArchitecture> {
    let mut file = fs::File::open(path).ok()?;

    let mut mz = [0u8; 2];
    file.read_exact(&mut mz).ok()?;
    if &mz != b"MZ" {
        return Some(ExecutableArchitecture::Unknown);
    }

    file.seek(SeekFrom::Start(0x3c)).ok()?;
    let mut pe_offset_bytes = [0u8; 4];
    file.read_exact(&mut pe_offset_bytes).ok()?;
    let pe_offset = u32::from_le_bytes(pe_offset_bytes) as u64;

    file.seek(SeekFrom::Start(pe_offset)).ok()?;
    let mut pe_header = [0u8; 6];
    file.read_exact(&mut pe_header).ok()?;
    if &pe_header[0..4] != b"PE\0\0" {
        return Some(ExecutableArchitecture::Unknown);
    }

    let machine = u16::from_le_bytes([pe_header[4], pe_header[5]]);
    Some(match machine {
        0x014c => ExecutableArchitecture::X86,
        0x8664 => ExecutableArchitecture::X64,
        0xaa64 => ExecutableArchitecture::Arm64,
        _ => ExecutableArchitecture::Unknown,
    })
}

fn hash_file_if_bounded(
    path: &Path,
    file_size: u64,
    max_hash_bytes: u64,
    cancel_flag: &AtomicBool,
) -> Result<Option<String>, AnalysisError> {
    if file_size > max_hash_bytes {
        return Ok(None);
    }

    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return Ok(None),
    };
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        check_cancel(cancel_flag)?;
        let read = match file.read(&mut buffer) {
            Ok(read) => read,
            Err(_) => return Ok(None),
        };
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }

    Ok(Some(
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{:02x}", byte))
            .collect::<String>(),
    ))
}

fn summarize_siblings(scan: &DirectoryScan) -> Vec<String> {
    let mut siblings: Vec<String> = scan
        .entries
        .iter()
        .filter(|entry| !entry.relative_path.contains('/'))
        .map(|entry| {
            if entry.is_dir {
                format!("{}/", entry.relative_path)
            } else {
                entry.relative_path.clone()
            }
        })
        .collect();
    siblings.sort();
    siblings.truncate(MAX_SIBLING_SUMMARY);
    siblings
}

/// The game's own program: the one nearest to the chosen folder. A program that sets up, updates
/// or reports for a game is only taken when the folder holds nothing else.
fn select_executable_candidate(entries: &[ScannedEntry]) -> Option<PathBuf> {
    entries
        .iter()
        .filter(|entry| !entry.is_dir && entry.file_name_lower.ends_with(".exe"))
        .min_by_key(|entry| {
            (
                is_helper_program(&entry.file_name_lower),
                path_depth(&entry.relative_path),
                entry.relative_path.len(),
                entry.relative_path.as_str(),
            )
        })
        .map(|entry| entry.canonical_path.clone())
}

fn is_helper_program(file_name_lower: &str) -> bool {
    const NAME_STARTS: [&str; 6] = [
        "unins",
        "notification_helper",
        "vcredist",
        "vc_redist",
        "dxsetup",
        "dotnet",
    ];
    // Games are named with these too, such as "Crashlands", so they count only as a whole word.
    const FIRST_WORDS: [&str; 9] = [
        "setup",
        "install",
        "installer",
        "config",
        "configuration",
        "update",
        "updater",
        "crashpad",
        "crashreporter",
    ];
    let first_word = file_name_lower
        .split(|ch: char| !ch.is_alphabetic())
        .next()
        .unwrap_or_default();
    NAME_STARTS
        .iter()
        .any(|start| file_name_lower.starts_with(start))
        || FIRST_WORDS.contains(&first_word)
        || file_name_lower.contains("crashhandler")
}

fn detect_engine(entries: &[ScannedEntry]) -> EngineDetection {
    let mut buckets: HashMap<EngineKind, Vec<(u32, AnalysisEvidence)>> = HashMap::new();

    for entry in entries {
        let rel = entry.relative_path.to_lowercase();
        let file = &entry.file_name_lower;

        if !entry.is_dir && rel.contains("_data/managed/assembly-csharp.dll") {
            push_engine(
                &mut buckets,
                EngineKind::UnityMono,
                3,
                entry,
                "Unity Mono managed assembly found",
            );
        }
        if !entry.is_dir && file == "gameassembly.dll" {
            push_engine(
                &mut buckets,
                EngineKind::UnityIl2Cpp,
                2,
                entry,
                "Unity IL2CPP GameAssembly.dll found",
            );
        }
        if !entry.is_dir && rel.ends_with("global-metadata.dat") {
            push_engine(
                &mut buckets,
                EngineKind::UnityIl2Cpp,
                2,
                entry,
                "Unity IL2CPP global-metadata.dat found",
            );
        }
        if entry.is_dir && rel == "renpy" {
            push_engine(
                &mut buckets,
                EngineKind::Renpy,
                2,
                entry,
                "Ren'Py runtime directory found",
            );
        }
        if !entry.is_dir && file.ends_with(".rpa") {
            push_engine(
                &mut buckets,
                EngineKind::Renpy,
                2,
                entry,
                "Ren'Py archive file found",
            );
        }
        if entry.is_dir && rel == "www/js" {
            push_engine(
                &mut buckets,
                EngineKind::RpgMaker,
                2,
                entry,
                "RPG Maker MV/MZ www/js directory found",
            );
        }
        if !entry.is_dir && matches!(rel.as_str(), "js/rmmz_core.js" | "js/rpg_core.js") {
            push_engine(
                &mut buckets,
                EngineKind::RpgMaker,
                4,
                entry,
                "RPG Maker MV/MZ core script found",
            );
        }
        if !entry.is_dir && file.starts_with("game.rgss") {
            push_engine(
                &mut buckets,
                EngineKind::RpgMaker,
                3,
                entry,
                "RPG Maker RGSS game archive found",
            );
        }
        if !entry.is_dir && file.ends_with(".xp3") {
            push_engine(
                &mut buckets,
                EngineKind::Kirikiri,
                3,
                entry,
                "Kirikiri XP3 archive found",
            );
        }
        if !entry.is_dir && file == "krkrz.exe" {
            push_engine(
                &mut buckets,
                EngineKind::Kirikiri,
                3,
                entry,
                "KiriKiri Z executable found",
            );
        }
        if entry.is_dir && rel == "tyranoscript" {
            push_engine(
                &mut buckets,
                EngineKind::TyranoScript,
                2,
                entry,
                "TyranoScript runtime directory found",
            );
        }
        if !entry.is_dir && file == "tyrano.js" {
            push_engine(
                &mut buckets,
                EngineKind::TyranoScript,
                3,
                entry,
                "TyranoScript tyrano.js runtime file found",
            );
        }
        if !entry.is_dir && rel.starts_with("data/scenario/") && file.ends_with(".ks") {
            push_engine(
                &mut buckets,
                EngineKind::TyranoScript,
                2,
                entry,
                "TyranoScript KAG scenario file found",
            );
        }
        if !entry.is_dir && file == "nscript.dat" {
            push_engine(
                &mut buckets,
                EngineKind::Nscripter,
                3,
                entry,
                "NScripter nscript.dat script archive found",
            );
        }
        if !entry.is_dir && (file == "ons.cfg" || file == "0.txt" || file == "nscript.txt") {
            push_engine(
                &mut buckets,
                EngineKind::Nscripter,
                2,
                entry,
                "NScripter/ONScripter script configuration found",
            );
        }
        if !entry.is_dir && file == "siglusengine.exe" {
            push_engine(
                &mut buckets,
                EngineKind::SiglusEngine,
                4,
                entry,
                "SiglusEngine executable found",
            );
        }
        if !entry.is_dir && file.ends_with(".sig") {
            push_engine(
                &mut buckets,
                EngineKind::SiglusEngine,
                2,
                entry,
                "SiglusEngine SIG archive found",
            );
        }
        if !entry.is_dir && file == "artemis.exe" {
            push_engine(
                &mut buckets,
                EngineKind::ArtemisSystemNnn,
                3,
                entry,
                "Artemis executable found",
            );
        }
        if rel.contains("systemnnn") {
            push_engine(
                &mut buckets,
                EngineKind::ArtemisSystemNnn,
                3,
                entry,
                "SystemNNN engine marker found",
            );
        }
        if !entry.is_dir && (file == "himorogi.dll" || rel.ends_with("/plugin/himorogi.dll")) {
            push_engine(
                &mut buckets,
                EngineKind::Iga0Himorogi,
                4,
                entry,
                "Himorogi runtime plugin found",
            );
        }
        if !entry.is_dir && (file == "script.iga" || file == "system.iga") {
            push_engine(
                &mut buckets,
                EngineKind::Iga0Himorogi,
                2,
                entry,
                "IGA0 script/system archive candidate found",
            );
        }
        if !entry.is_dir && file.ends_with(".iga") {
            push_engine(
                &mut buckets,
                EngineKind::Iga0Himorogi,
                1,
                entry,
                "IGA archive file found",
            );
        }
        if entry.is_dir && rel == "engine/binaries" {
            push_engine(
                &mut buckets,
                EngineKind::Unreal,
                2,
                entry,
                "Unreal Engine/Binaries directory found",
            );
        }
        if entry.is_dir && rel == "content/paks" {
            push_engine(
                &mut buckets,
                EngineKind::Unreal,
                2,
                entry,
                "Unreal Content/Paks directory found",
            );
        }
        if !entry.is_dir && file.ends_with(".pak") && rel.contains("content/paks/") {
            push_engine(
                &mut buckets,
                EngineKind::Unreal,
                1,
                entry,
                "Unreal pak file found",
            );
        }
    }

    if buckets.is_empty() {
        return EngineDetection {
            detected_engine: EngineKind::Unknown,
            confidence: ConfidenceTier::None,
            evidence: Vec::new(),
            contradictory_evidence: Vec::new(),
        };
    }

    let mut scored: Vec<(EngineKind, u32, Vec<AnalysisEvidence>)> = buckets
        .into_iter()
        .map(|(engine, values)| {
            let score = values.iter().map(|(points, _)| *points).sum();
            let evidence = values.into_iter().map(|(_, evidence)| evidence).collect();
            (engine, score, evidence)
        })
        .collect();
    scored.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| engine_rank(&a.0).cmp(&engine_rank(&b.0)))
    });

    let top = scored.remove(0);
    let top_has_tie = scored.first().is_some_and(|next| next.1 == top.1);
    let mut contradictory_evidence: Vec<AnalysisEvidence> = scored
        .iter()
        .flat_map(|(_, _, evidence)| evidence.clone())
        .collect();

    if top_has_tie {
        contradictory_evidence.extend(top.2.clone());
        return EngineDetection {
            detected_engine: EngineKind::Unknown,
            confidence: ConfidenceTier::Low,
            evidence: Vec::new(),
            contradictory_evidence,
        };
    }

    EngineDetection {
        detected_engine: top.0,
        confidence: confidence_from_score(top.1),
        evidence: top.2,
        contradictory_evidence,
    }
}

fn push_engine(
    buckets: &mut HashMap<EngineKind, Vec<(u32, AnalysisEvidence)>>,
    engine: EngineKind,
    points: u32,
    entry: &ScannedEntry,
    description: &'static str,
) {
    buckets
        .entry(engine)
        .or_default()
        .push((points, entry_evidence("engine", entry, description)));
}

fn engine_rank(engine: &EngineKind) -> u8 {
    match engine {
        EngineKind::UnityMono => 0,
        EngineKind::UnityIl2Cpp => 1,
        EngineKind::Renpy => 2,
        EngineKind::RpgMaker => 3,
        EngineKind::Kirikiri => 4,
        EngineKind::TyranoScript => 5,
        EngineKind::Nscripter => 6,
        EngineKind::SiglusEngine => 7,
        EngineKind::ArtemisSystemNnn => 8,
        EngineKind::Iga0Himorogi => 9,
        EngineKind::Unreal => 10,
        EngineKind::Unknown => 11,
    }
}

fn confidence_from_score(score: u32) -> ConfidenceTier {
    match score {
        4.. => ConfidenceTier::High,
        2..=3 => ConfidenceTier::Medium,
        1 => ConfidenceTier::Low,
        _ => ConfidenceTier::None,
    }
}

fn classify_safety(entries: &[ScannedEntry], engine: &EngineDetection) -> SafetyClassification {
    let mut signals = Vec::new();

    for entry in entries.iter().filter(|entry| !entry.is_dir) {
        let file = entry.file_name_lower.as_str();
        let rel = entry.relative_path.to_lowercase();

        if let Some(name) = blocking_signal_name(&rel) {
            signals.push(RiskSignal {
                level: RiskSignalLevel::Blocking,
                name: name.to_string(),
                path: entry.relative_path.clone(),
                reason: "Known anti-cheat driver/service/component artifact found".to_string(),
            });
            continue;
        }

        if let Some(name) = warning_signal_name(file, &rel) {
            signals.push(RiskSignal {
                level: RiskSignalLevel::Warning,
                name: name.to_string(),
                path: entry.relative_path.clone(),
                reason: "Online, server, launcher, or service indicator requires manual review"
                    .to_string(),
            });
            continue;
        }

        if let Some(name) = informational_signal_name(file, &rel) {
            signals.push(RiskSignal {
                level: RiskSignalLevel::Informational,
                name: name.to_string(),
                path: entry.relative_path.clone(),
                reason: "Common component; not enough by itself to classify a game as online"
                    .to_string(),
            });
        }
    }

    let has_blocking = signals
        .iter()
        .any(|signal| signal.level == RiskSignalLevel::Blocking);
    let has_warning = signals
        .iter()
        .any(|signal| signal.level == RiskSignalLevel::Warning);
    let has_info = signals
        .iter()
        .any(|signal| signal.level == RiskSignalLevel::Informational);

    let (classification, reasons) = if has_blocking {
        (
            SafetyClass::OnlineOrAntiCheatRisk,
            vec![
                "Blocking anti-cheat or high-risk online artifact found".to_string(),
                "Game Bridge and DLL injection must be blocked for this assessment".to_string(),
            ],
        )
    } else if has_warning {
        (
            SafetyClass::UnknownMixed,
            vec![
                "Warning-level online/service artifact found".to_string(),
                "Uncertain safety means Game Bridge must not be proposed".to_string(),
            ],
        )
    } else if engine.detected_engine == EngineKind::Unknown {
        (
            SafetyClass::UnknownMixed,
            vec![
                "Engine is unknown from bounded structural evidence".to_string(),
                "No known blocking anti-cheat artifact was found, but offline status is unproven"
                    .to_string(),
            ],
        )
    } else if has_info {
        (
            SafetyClass::LikelyOffline,
            vec![
                "Only informational signals were found".to_string(),
                "Informational components such as Steamworks or network DLLs do not block by themselves"
                    .to_string(),
            ],
        )
    } else {
        (
            SafetyClass::SafeOffline,
            vec![
                "Known engine structure found with no known online or anti-cheat risk signals in bounded scan"
                    .to_string(),
                "This is not a guarantee that the game is offline-only".to_string(),
            ],
        )
    };

    SafetyClassification {
        classification,
        reasons,
        risk_signals: signals,
    }
}

/// The anti-cheat system a file belongs to, by its path in lower case.
fn blocking_signal_name(rel: &str) -> Option<&'static str> {
    const NAMES: [(&str, &str); 11] = [
        ("easyanticheat", "Easy Anti-Cheat"),
        ("eosanticheat", "EOS Anti-Cheat"),
        ("beservice", "BattlEye Service"),
        ("bedaisy", "BattlEye Driver"),
        ("beclient", "BattlEye"),
        ("riot vanguard", "Riot Vanguard"),
        ("vgk.sys", "Riot Vanguard Driver"),
        ("xigncode", "XIGNCODE"),
        ("x3.xem", "XIGNCODE"),
        ("gamemon.des", "nProtect/GameGuard"),
        ("npggnt", "nProtect/GameGuard"),
    ];
    // Ordinary names hold these too, such as `FaceItems.png` or `Unprotected.ogg`, so they count
    // only as the whole name of a folder or a program.
    const WHOLE_NAMES: [(&str, &str); 5] = [
        ("nprotect", "nProtect/GameGuard"),
        ("gameguard", "nProtect/GameGuard"),
        ("battleye", "BattlEye"),
        ("faceit", "FACEIT Anti-Cheat"),
        ("vgc", "Riot Vanguard"),
    ];
    let (folders, file) = rel.rsplit_once('/').unwrap_or(("", rel));
    let is_whole_name = |name: &str| {
        program_name(file) == Some(name) || folders.split('/').any(|folder| folder == name)
    };
    NAMES
        .iter()
        .find(|(name, _)| rel.contains(name))
        .or_else(|| WHOLE_NAMES.iter().find(|(name, _)| is_whole_name(name)))
        .map(|(_, system)| *system)
}

/// The name of a program, program library or GameGuard part without its extension; None for any
/// other file.
fn program_name(file_name_lower: &str) -> Option<&str> {
    [".exe", ".dll", ".sys", ".des"]
        .iter()
        .find_map(|extension| file_name_lower.strip_suffix(extension))
}

fn warning_signal_name(file: &str, rel: &str) -> Option<&'static str> {
    if file == "dedicatedserver.exe"
        || file.ends_with("_server.exe")
        || file.ends_with("-server.exe")
        || rel.contains("dedicated_server")
        || rel.contains("multiplayer")
    {
        Some("Online/server component")
    } else if program_name(file)
        .is_some_and(|name| name.contains("launcher") || name.contains("service"))
    {
        Some("Launcher/service component")
    } else {
        None
    }
}

fn informational_signal_name(file: &str, rel: &str) -> Option<&'static str> {
    match file {
        "steam_api.dll" | "steam_api64.dll" => Some("Steamworks API"),
        "winhttp.dll" => Some("WinHTTP DLL"),
        "ws2_32.dll" => Some("Winsock DLL"),
        _ if rel.contains("steamworks") => Some("Steamworks component"),
        _ if file.contains("updater") => Some("Updater component"),
        _ if file.contains("achievement") => Some("Achievement component"),
        _ if file.contains("crash") && file.contains("report") => Some("Crash reporter"),
        _ if file.contains("telemetry") => Some("Telemetry component"),
        _ => None,
    }
}

fn assess_capabilities(
    engine: &EngineDetection,
    safety: &SafetyClassification,
) -> CapabilityAssessment {
    if safety.classification == SafetyClass::OnlineOrAntiCheatRisk {
        return capability_assessment(
            CapabilityStatus::ManualReview,
            CapabilityStatus::Blocked,
            CapabilityStatus::Restricted,
            "Manual Review",
            vec![
                "Blocking risk signal prevents Game Bridge assessment".to_string(),
                "Static patch requires manual review because online/anti-cheat risk is present"
                    .to_string(),
                "Overlay is restricted until the operator confirms it is safe for this title"
                    .to_string(),
            ],
            engine,
            safety,
        );
    }

    if safety.classification == SafetyClass::UnknownMixed
        || engine.detected_engine == EngineKind::Unknown
    {
        return capability_assessment(
            CapabilityStatus::ManualReview,
            CapabilityStatus::Blocked,
            CapabilityStatus::RecommendedFallback,
            UNSUPPORTED_GAME_RECOMMENDATION,
            vec![
                "Unknown or mixed evidence means Game Bridge must not be proposed".to_string(),
                "Overlay remains the least invasive assessment path".to_string(),
            ],
            engine,
            safety,
        );
    }

    match engine.detected_engine {
        EngineKind::Renpy
        | EngineKind::RpgMaker
        | EngineKind::Kirikiri
        | EngineKind::TyranoScript => capability_assessment(
            CapabilityStatus::Candidate,
            CapabilityStatus::RequiresVerifiedAdapter,
            CapabilityStatus::Available,
            "Static Translation Patch Candidate",
            vec![
                "Engine has static asset/archive structures that can be reviewed later".to_string(),
                "No bridge is installed in K1 Analyzer; any adapter remains verification-gated"
                    .to_string(),
            ],
            engine,
            safety,
        ),
        EngineKind::Iga0Himorogi
        | EngineKind::Nscripter
        | EngineKind::SiglusEngine
        | EngineKind::ArtemisSystemNnn => capability_assessment(
            CapabilityStatus::Unsupported,
            CapabilityStatus::RequiresVerifiedAdapter,
            CapabilityStatus::Available,
            UNSUPPORTED_GAME_RECOMMENDATION,
            vec![
                "Detected engine requires a future verified source adapter; no K4 reader/writer is available for this engine yet"
                    .to_string(),
                "Static patch support requires an adapter that can parse, rebuild, back up, verify, and restore this engine's script/archive format"
                    .to_string(),
            ],
            engine,
            safety,
        ),
        EngineKind::UnityMono => capability_assessment(
            CapabilityStatus::ManualReview,
            CapabilityStatus::RequiresVerifiedAdapter,
            CapabilityStatus::Available,
            "Verified Adapter Review",
            vec![
                "Unity structure detected, but K1 Analyzer only assesses capability".to_string(),
                "Game Bridge requires a verified adapter and is not installed by this phase"
                    .to_string(),
            ],
            engine,
            safety,
        ),
        EngineKind::UnityIl2Cpp => capability_assessment(
            CapabilityStatus::ManualReview,
            CapabilityStatus::Blocked,
            CapabilityStatus::Available,
            UNSUPPORTED_GAME_RECOMMENDATION,
            vec![
                "Unity IL2CPP structure detected, but IL2CPP bridge injection is not supported in K2.5"
                    .to_string(),
                "Static patch requires manual review for Unity IL2CPP layouts".to_string(),
            ],
            engine,
            safety,
        ),
        EngineKind::Unreal => capability_assessment(
            CapabilityStatus::Unsupported,
            CapabilityStatus::Blocked,
            CapabilityStatus::Available,
            UNSUPPORTED_GAME_RECOMMENDATION,
            vec![
                "Unreal pak structure is detected but static patching is not supported by this phase"
                    .to_string(),
                "Any bridge work requires a future verified adapter phase".to_string(),
            ],
            engine,
            safety,
        ),
        EngineKind::Unknown => unreachable!("unknown engine handled before capability match"),
    }
}

fn capability_assessment(
    static_patch: CapabilityStatus,
    game_bridge: CapabilityStatus,
    overlay: CapabilityStatus,
    recommended_translation_mode: &str,
    reasons: Vec<String>,
    engine: &EngineDetection,
    safety: &SafetyClassification,
) -> CapabilityAssessment {
    let bridge_adapter_candidates = bridge_adapter_candidates(engine, safety);
    let game_bridge_supported = bridge_adapter_candidates
        .iter()
        .any(|candidate| candidate.compatible);
    let bridge_blocking_reasons = bridge_blocking_reasons(&bridge_adapter_candidates);
    CapabilityAssessment {
        static_patch,
        game_bridge,
        game_bridge_supported,
        bridge_adapter_candidates,
        bridge_blocking_reasons,
        overlay,
        recommended_translation_mode: recommended_translation_mode.to_string(),
        reasons,
    }
}

fn bridge_adapter_candidates(
    engine: &EngineDetection,
    safety: &SafetyClassification,
) -> Vec<BridgeAdapterCandidate> {
    let safety_reasons = bridge_safety_blocking_reasons(safety);
    match engine.detected_engine {
        EngineKind::UnityMono => vec![bridge_candidate(
            BridgeAdapterKind::BepinexHarmony,
            true,
            InjectionMethod::BepinexHarmony,
            AdapterComplexity::High,
            &safety_reasons,
            Vec::new(),
        )],
        EngineKind::UnityIl2Cpp => vec![bridge_candidate(
            BridgeAdapterKind::BepinexHarmony,
            false,
            InjectionMethod::BepinexHarmony,
            AdapterComplexity::High,
            &safety_reasons,
            vec!["IL2CPP not supported in K2.5".to_string()],
        )],
        EngineKind::Kirikiri => vec![bridge_candidate(
            BridgeAdapterKind::KirikiriTvpPlugin,
            true,
            InjectionMethod::NativePlugin,
            AdapterComplexity::Low,
            &safety_reasons,
            Vec::new(),
        )],
        EngineKind::RpgMaker => {
            let rgss_archive = engine_evidence_path_matches(engine, |path| {
                path.rsplit('/')
                    .next()
                    .is_some_and(|file| file.starts_with("game.rgss"))
            });
            let blocking_reasons = if rgss_archive {
                Vec::new()
            } else {
                vec![
                    "RPG Maker MV/MZ JavaScript adapter is future scope; RGSS text hook is not compatible"
                        .to_string(),
                ]
            };
            vec![bridge_candidate(
                BridgeAdapterKind::RgssTextHook,
                rgss_archive,
                InjectionMethod::ScriptHook,
                AdapterComplexity::Medium,
                &safety_reasons,
                blocking_reasons,
            )]
        }
        EngineKind::Renpy => vec![bridge_candidate(
            BridgeAdapterKind::RenpyRuntimeHook,
            false,
            InjectionMethod::RuntimePatch,
            AdapterComplexity::Medium,
            &safety_reasons,
            vec![
                "Ren'Py runtime hook is future scope; K4 static patch or overlay is recommended"
                    .to_string(),
            ],
        )],
        EngineKind::Unknown => vec![unknown_bridge_candidate(
            &safety_reasons,
            "Cannot determine engine",
        )],
        EngineKind::Unreal => vec![unknown_bridge_candidate(
            &safety_reasons,
            "Unreal bridge adapter is not in K1/K5 scope",
        )],
        EngineKind::TyranoScript => vec![unknown_bridge_candidate(
            &safety_reasons,
            "TyranoScript uses the K4 static .ks path; no bridge adapter is defined",
        )],
        EngineKind::Nscripter => vec![unknown_bridge_candidate(
            &safety_reasons,
            "NScripter/ONScripter bridge adapter is not defined",
        )],
        EngineKind::SiglusEngine => vec![unknown_bridge_candidate(
            &safety_reasons,
            "SiglusEngine bridge adapter is not defined",
        )],
        EngineKind::ArtemisSystemNnn => vec![unknown_bridge_candidate(
            &safety_reasons,
            "Artemis/SystemNNN bridge adapter is not defined",
        )],
        EngineKind::Iga0Himorogi => vec![unknown_bridge_candidate(
            &safety_reasons,
            "IGA0/Himorogi bridge adapter is not verified",
        )],
    }
}

fn bridge_candidate(
    kind: BridgeAdapterKind,
    compatible_when_safe: bool,
    injection_method: InjectionMethod,
    estimated_complexity: AdapterComplexity,
    safety_reasons: &[String],
    adapter_blocking_reasons: Vec<String>,
) -> BridgeAdapterCandidate {
    let mut blocking_reasons = safety_reasons.to_vec();
    blocking_reasons.extend(adapter_blocking_reasons);
    let compatible = compatible_when_safe && blocking_reasons.is_empty();
    BridgeAdapterCandidate {
        kind,
        compatible,
        injection_method,
        blocking_reasons,
        estimated_complexity: if compatible {
            estimated_complexity
        } else {
            AdapterComplexity::Blocked
        },
    }
}

fn unknown_bridge_candidate(
    safety_reasons: &[String],
    reason: &'static str,
) -> BridgeAdapterCandidate {
    bridge_candidate(
        BridgeAdapterKind::Unknown,
        false,
        InjectionMethod::None,
        AdapterComplexity::Blocked,
        safety_reasons,
        vec![reason.to_string()],
    )
}

fn bridge_safety_blocking_reasons(safety: &SafetyClassification) -> Vec<String> {
    match safety.classification {
        SafetyClass::SafeOffline | SafetyClass::LikelyOffline => Vec::new(),
        SafetyClass::UnknownMixed => {
            vec!["Unknown/mixed safety classification blocks bridge compatibility".to_string()]
        }
        SafetyClass::OnlineOrAntiCheatRisk => {
            vec!["Online or anti-cheat risk blocks bridge compatibility".to_string()]
        }
    }
}

fn bridge_blocking_reasons(candidates: &[BridgeAdapterCandidate]) -> Vec<String> {
    let mut reasons = Vec::new();
    for candidate in candidates {
        for reason in &candidate.blocking_reasons {
            if !reasons.contains(reason) {
                reasons.push(reason.clone());
            }
        }
    }
    reasons
}

fn engine_evidence_path_matches(
    engine: &EngineDetection,
    predicate: impl Fn(&str) -> bool,
) -> bool {
    engine.evidence.iter().any(|evidence| {
        evidence
            .path
            .as_deref()
            .map(|path| predicate(&path.to_lowercase()))
            .unwrap_or(false)
    })
}

fn entry_evidence(
    category: impl Into<String>,
    entry: &ScannedEntry,
    description: impl Into<String>,
) -> AnalysisEvidence {
    AnalysisEvidence::new(category, Some(entry.relative_path.clone()), description)
}

fn path_depth(relative_path: &str) -> usize {
    relative_path
        .split('/')
        .filter(|part| !part.is_empty())
        .count()
}

fn relative_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn display_path(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

fn sanitize_io_kind(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::NotFound => "not found".to_string(),
        io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        io::ErrorKind::InvalidInput => "invalid input".to_string(),
        io::ErrorKind::InvalidData => "invalid data".to_string(),
        io::ErrorKind::TimedOut => "timed out".to_string(),
        io::ErrorKind::Interrupted => "interrupted".to_string(),
        io::ErrorKind::OutOfMemory => "out of memory".to_string(),
        io::ErrorKind::Other => "other I/O error".to_string(),
        _ => "I/O error".to_string(),
    }
}

#[allow(dead_code)]
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::panic;
    use std::sync::atomic::AtomicU64;
    use std::thread;
    use std::time::Duration;

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "kotone_game_analysis_{}_{}_{}",
            std::process::id(),
            seq,
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp fixture dir");
        dir
    }

    fn cleanup(path: &Path) {
        let _ = fs::remove_dir_all(path);
    }

    fn write_file(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture parent");
        }
        fs::write(path, b"fixture").expect("write fixture file");
    }

    fn write_sparse_file(path: &Path, len: u64) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture parent");
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .expect("create sparse fixture file");
        file.set_len(len).expect("size sparse fixture file");
    }

    struct K1FixturePack {
        root: PathBuf,
        safe_renpy: PathBuf,
        unity_mono: PathBuf,
        unity_il2cpp: PathBuf,
        rpg_maker: PathBuf,
        rpg_maker_rgss: PathBuf,
        kirikiri: PathBuf,
        tyrano_script: PathBuf,
        nscripter: PathBuf,
        siglus_engine: PathBuf,
        artemis_system_nnn: PathBuf,
        iga0_himorogi: PathBuf,
        unreal: PathBuf,
        unknown_game: PathBuf,
        risk_anticheat: PathBuf,
        permission_denied: PathBuf,
        slow_scan_for_cancel: PathBuf,
        stale_race_a: PathBuf,
        stale_race_b: PathBuf,
    }

    impl Drop for K1FixturePack {
        fn drop(&mut self) {
            cleanup(&self.root);
        }
    }

    fn create_k1_fixture_pack() -> K1FixturePack {
        let root = temp_dir("k1_fixture_pack");
        let safe_renpy = root.join("safe-renpy");
        write_file(&safe_renpy.join("Game.exe"));
        write_file(&safe_renpy.join("renpy/__init__.py"));
        write_file(&safe_renpy.join("archive.rpa"));

        let unity_mono = root.join("unity-mono");
        write_file(&unity_mono.join("Game.exe"));
        write_file(&unity_mono.join("Game_Data/Managed/Assembly-CSharp.dll"));

        let unity_il2cpp = root.join("unity-il2cpp");
        write_file(&unity_il2cpp.join("Game.exe"));
        write_file(&unity_il2cpp.join("GameAssembly.dll"));
        write_file(&unity_il2cpp.join("Game_Data/il2cpp_data/Metadata/global-metadata.dat"));

        let rpg_maker = root.join("rpg-maker");
        write_file(&rpg_maker.join("Game.exe"));
        write_file(&rpg_maker.join("www/js/rpg_core.js"));

        let rpg_maker_rgss = root.join("rpg-maker-rgss");
        write_file(&rpg_maker_rgss.join("Game.exe"));
        write_file(&rpg_maker_rgss.join("Game.rgss3a"));

        let kirikiri = root.join("kirikiri");
        write_file(&kirikiri.join("Game.exe"));
        write_file(&kirikiri.join("data.xp3"));

        let tyrano_script = root.join("tyrano-script");
        write_file(&tyrano_script.join("Game.exe"));
        write_file(&tyrano_script.join("index.html"));
        write_file(&tyrano_script.join("tyrano.js"));
        write_file(&tyrano_script.join("data/scenario/scene1.ks"));

        let nscripter = root.join("nscripter");
        write_file(&nscripter.join("Game.exe"));
        write_file(&nscripter.join("nscript.dat"));
        write_file(&nscripter.join("0.txt"));
        write_file(&nscripter.join("ons.cfg"));

        let siglus_engine = root.join("siglus-engine");
        write_file(&siglus_engine.join("SiglusEngine.exe"));
        write_file(&siglus_engine.join("script.sig"));

        let artemis_system_nnn = root.join("artemis-system-nnn");
        write_file(&artemis_system_nnn.join("artemis.exe"));
        write_file(&artemis_system_nnn.join("systemNNN/script.dat"));

        let iga0_himorogi = root.join("iga0-himorogi");
        write_file(&iga0_himorogi.join("Game.exe"));
        write_file(&iga0_himorogi.join("script.iga"));
        write_file(&iga0_himorogi.join("system.iga"));
        write_file(&iga0_himorogi.join("plugin/Himorogi.dll"));
        write_file(&iga0_himorogi.join("plugin/Script.dll"));

        let unreal = root.join("unreal");
        write_file(&unreal.join("Game.exe"));
        write_file(&unreal.join("Engine/Binaries/Win64/Game-Win64-Shipping.exe"));
        write_file(&unreal.join("Content/Paks/game.pak"));

        let unknown_game = root.join("unknown-game");
        write_file(&unknown_game.join("Game.exe"));
        write_file(&unknown_game.join("readme.dat"));

        let risk_anticheat = root.join("risk-anticheat");
        write_file(&risk_anticheat.join("Game.exe"));
        write_file(&risk_anticheat.join("Game_Data/Managed/Assembly-CSharp.dll"));
        write_file(&risk_anticheat.join("EasyAntiCheat/EasyAntiCheat_EOS.sys"));

        let permission_denied = root.join("permission-denied");
        write_file(&permission_denied.join("Game.exe"));
        fs::create_dir_all(permission_denied.join("locked")).expect("create locked fixture dir");

        let slow_scan_for_cancel = root.join("slow-scan-for-cancel");
        write_file(&slow_scan_for_cancel.join("renpy/__init__.py"));
        write_file(&slow_scan_for_cancel.join("archive.rpa"));
        write_sparse_file(&slow_scan_for_cancel.join("Game.exe"), 128 * 1024 * 1024);

        let stale_race_a = root.join("stale-race-A");
        write_file(&stale_race_a.join("renpy/__init__.py"));
        write_file(&stale_race_a.join("archive.rpa"));
        write_sparse_file(&stale_race_a.join("Game.exe"), 128 * 1024 * 1024);

        let stale_race_b = root.join("stale-race-B");
        write_file(&stale_race_b.join("Game.exe"));
        write_file(&stale_race_b.join("www/js/rpg_core.js"));

        K1FixturePack {
            root,
            safe_renpy,
            unity_mono,
            unity_il2cpp,
            rpg_maker,
            rpg_maker_rgss,
            kirikiri,
            tyrano_script,
            nscripter,
            siglus_engine,
            artemis_system_nnn,
            iga0_himorogi,
            unreal,
            unknown_game,
            risk_anticheat,
            permission_denied,
            slow_scan_for_cancel,
            stale_race_a,
            stale_race_b,
        }
    }

    fn analyze_fixture(root: &Path) -> GameAnalysisReport {
        analyze_game_path(root, "analysis-test", &AtomicBool::new(false)).expect("analyze fixture")
    }

    fn only_bridge_candidate(report: &GameAnalysisReport) -> &BridgeAdapterCandidate {
        assert_eq!(
            report.capabilities.bridge_adapter_candidates.len(),
            1,
            "expected one bridge adapter candidate"
        );
        &report.capabilities.bridge_adapter_candidates[0]
    }

    #[test]
    fn k1_fixture_pack_covers_required_engine_and_safety_cases() {
        let pack = create_k1_fixture_pack();
        let cases = [
            (
                &pack.safe_renpy,
                EngineKind::Renpy,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.unity_mono,
                EngineKind::UnityMono,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.unity_il2cpp,
                EngineKind::UnityIl2Cpp,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.rpg_maker,
                EngineKind::RpgMaker,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.rpg_maker_rgss,
                EngineKind::RpgMaker,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.kirikiri,
                EngineKind::Kirikiri,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.tyrano_script,
                EngineKind::TyranoScript,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.nscripter,
                EngineKind::Nscripter,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.siglus_engine,
                EngineKind::SiglusEngine,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.artemis_system_nnn,
                EngineKind::ArtemisSystemNnn,
                SafetyClass::SafeOffline,
            ),
            (
                &pack.iga0_himorogi,
                EngineKind::Iga0Himorogi,
                SafetyClass::SafeOffline,
            ),
            (&pack.unreal, EngineKind::Unreal, SafetyClass::SafeOffline),
            (
                &pack.unknown_game,
                EngineKind::Unknown,
                SafetyClass::UnknownMixed,
            ),
            (
                &pack.risk_anticheat,
                EngineKind::UnityMono,
                SafetyClass::OnlineOrAntiCheatRisk,
            ),
        ];

        for (path, engine, safety) in cases {
            let report = analyze_fixture(path);
            eprintln!(
                "[Kotone][K1Harness] fixture name={} engine={:?} safety={:?} bridge={:?}",
                path.file_name()
                    .map(|name| name.to_string_lossy())
                    .unwrap_or_default(),
                report.engine.detected_engine,
                report.safety.classification,
                report.capabilities.game_bridge
            );
            assert_eq!(report.engine.detected_engine, engine);
            assert_eq!(report.safety.classification, safety);
            if engine == EngineKind::Iga0Himorogi {
                assert_eq!(
                    report.capabilities.static_patch,
                    CapabilityStatus::Unsupported
                );
                assert_eq!(
                    report.capabilities.game_bridge,
                    CapabilityStatus::RequiresVerifiedAdapter
                );
                assert_eq!(report.capabilities.overlay, CapabilityStatus::Available);
                assert_eq!(
                    report.capabilities.recommended_translation_mode,
                    UNSUPPORTED_GAME_RECOMMENDATION
                );
            }
            if matches!(
                safety,
                SafetyClass::UnknownMixed | SafetyClass::OnlineOrAntiCheatRisk
            ) {
                assert_eq!(report.capabilities.game_bridge, CapabilityStatus::Blocked);
            }
        }
    }

    #[test]
    fn k1_permission_denied_fixture_records_warning_without_hanging() {
        let pack = create_k1_fixture_pack();
        let mut scan =
            DirectoryScan::new(pack.permission_denied.clone(), AnalyzerOptions::default());
        scan.record_read_dir_error(
            &pack.permission_denied.join("locked"),
            &io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        assert_eq!(scan.limits.permission_denied, 1);
        assert_eq!(scan.evidence[0].category, "permission_denied");
        eprintln!(
            "[Kotone][K1Harness] permission_denied fixture={} warnings={}",
            pack.permission_denied.display(),
            scan.limits.permission_denied
        );
    }

    #[test]
    fn k1_cancel_during_slow_scan_hash_returns_canceled_error() {
        let pack = create_k1_fixture_pack();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let path = pack.slow_scan_for_cancel.clone();
        eprintln!("[Kotone][K1Harness] analysis start analysis_id=harness-cancel");
        let worker =
            thread::spawn(move || analyze_game_path(&path, "harness-cancel", &worker_cancel));
        thread::sleep(Duration::from_millis(5));
        eprintln!(
            "[Kotone][K1Harness] cancel_requested analysis_id=harness-cancel reason=user_requested"
        );
        cancel.store(true, Ordering::SeqCst);
        let err = worker
            .join()
            .expect("analysis worker should not panic")
            .expect_err("slow hash analysis should observe cancellation");
        assert_eq!(err.code, "ANALYSIS_CANCELED");
        eprintln!(
            "[Kotone][K1Harness] canceled analysis_id=harness-cancel code={}",
            err.code
        );
    }

    #[test]
    fn k1_lifecycle_harness_proves_stale_rejection_and_close_cleanup() {
        let pack = create_k1_fixture_pack();
        let mut state = GameAnalysisState::default();

        let run_a = state.start("harness-stale-A".to_string());
        let stale_path = pack.stale_race_a.clone();
        let stale_cancel = run_a.cancel_flag.clone();
        eprintln!("[Kotone][K1Harness] analysis start analysis_id=harness-stale-A");
        let stale_worker =
            thread::spawn(move || analyze_game_path(&stale_path, "harness-stale-A", &stale_cancel));
        thread::sleep(Duration::from_millis(5));

        let run_b = state.start("harness-stale-B".to_string());
        assert_eq!(
            run_a.cancel_reason(),
            Some(AnalysisCancelReason::Superseded)
        );
        assert!(!state.is_current(&run_a));
        assert!(state.is_current(&run_b));
        let report_b = analyze_game_path(
            &pack.stale_race_b,
            "harness-stale-B",
            run_b.cancel_flag.as_ref(),
        )
        .expect("newer stale-race-B analysis should complete");
        assert_eq!(report_b.engine.detected_engine, EngineKind::RpgMaker);
        state.finish(&run_b);

        let stale_result = stale_worker.join().expect("stale worker should not panic");
        assert_eq!(
            run_a.cancel_reason(),
            Some(AnalysisCancelReason::Superseded)
        );
        assert!(
            stale_result
                .as_ref()
                .err()
                .is_some_and(|err| err.code == "ANALYSIS_CANCELED")
                || stale_result.is_ok()
        );
        eprintln!(
            "[Kotone][K1Harness] stale_rejected analysis_id=harness-stale-A reason=superseded kept=harness-stale-B"
        );

        let cleanup_run = state.start("harness-close-cleanup".to_string());
        let cleanup_path = pack.slow_scan_for_cancel.clone();
        let cleanup_cancel = cleanup_run.cancel_flag.clone();
        eprintln!("[Kotone][K1Harness] analysis start analysis_id=harness-close-cleanup");
        let cleanup_worker = thread::spawn(move || {
            analyze_game_path(&cleanup_path, "harness-close-cleanup", &cleanup_cancel)
        });
        thread::sleep(Duration::from_millis(5));
        let cleaned = state.cancel_active_for_cleanup();
        assert_eq!(cleaned.as_deref(), Some("harness-close-cleanup"));
        eprintln!("[Kotone][K1Harness] close_unload_cleanup analysis_id=harness-close-cleanup");
        let cleanup_err = cleanup_worker
            .join()
            .expect("cleanup worker should not panic")
            .expect_err("close cleanup should cancel active analysis");
        assert_eq!(cleanup_err.code, "ANALYSIS_CANCELED");
        assert!(state.current.is_none());
        eprintln!(
            "[Kotone][K1Harness] canceled analysis_id=harness-close-cleanup code={}",
            cleanup_err.code
        );
    }

    #[test]
    fn nonexistent_path_returns_error() {
        let dir = temp_dir("missing");
        let missing = dir.join("missing.exe");
        let err = analyze_game_path(&missing, "analysis-test", &AtomicBool::new(false))
            .expect_err("missing path should fail");
        assert_eq!(err.code, "INVALID_PATH");
        cleanup(&dir);
    }

    #[test]
    fn unsupported_file_returns_error() {
        let dir = temp_dir("unsupported");
        let file = dir.join("readme.txt");
        write_file(&file);
        let err = analyze_game_path(&file, "analysis-test", &AtomicBool::new(false))
            .expect_err("unsupported file should fail");
        assert_eq!(err.code, "UNSUPPORTED_PATH");
        cleanup(&dir);
    }

    #[test]
    fn directory_permission_failure_is_recorded_without_panic() {
        let root = temp_dir("permission");
        let mut scan = DirectoryScan::new(root.clone(), AnalyzerOptions::default());
        scan.record_read_dir_error(
            &root.join("locked"),
            &io::Error::new(io::ErrorKind::PermissionDenied, "denied"),
        );
        assert_eq!(scan.limits.permission_denied, 1);
        assert_eq!(scan.evidence[0].category, "permission_denied");
        cleanup(&root);
    }

    #[test]
    fn bounded_directory_scan_truncates() {
        let root = temp_dir("bounded");
        write_file(&root.join("Game.exe"));
        for index in 0..10 {
            write_file(&root.join(format!("file_{index}.dat")));
        }
        let report = analyze_game_path_with_options(
            &root,
            "analysis-test",
            &AtomicBool::new(false),
            AnalyzerOptions {
                max_files: 3,
                max_depth: DEFAULT_MAX_DEPTH,
                max_hash_bytes: DEFAULT_MAX_HASH_BYTES,
            },
        )
        .expect("bounded scan should complete");
        assert!(report.limits.truncated);
        assert!(report.limits.files_scanned <= 3);
        cleanup(&root);
    }

    #[test]
    fn detects_unity_mono() {
        let root = temp_dir("unity_mono");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("Game_Data/Managed/Assembly-CSharp.dll"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::UnityMono);
        cleanup(&root);
    }

    #[test]
    fn detects_unity_il2cpp() {
        let root = temp_dir("unity_il2cpp");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("GameAssembly.dll"));
        write_file(&root.join("Game_Data/il2cpp_data/Metadata/global-metadata.dat"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::UnityIl2Cpp);
        cleanup(&root);
    }

    #[test]
    fn detects_renpy() {
        let root = temp_dir("renpy");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("renpy/__init__.py"));
        write_file(&root.join("archive.rpa"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::Renpy);
        cleanup(&root);
    }

    #[test]
    fn detects_rpg_maker() {
        let root = temp_dir("rpg_maker");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("www/js/rpg_core.js"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::RpgMaker);
        cleanup(&root);
    }

    #[test]
    fn detects_rpg_maker_games_that_keep_their_files_beside_the_program() {
        for core_script in ["js/rmmz_core.js", "js/rpg_core.js"] {
            let root = temp_dir("rpg_maker_mz");
            write_file(&root.join("Game.exe"));
            write_file(&root.join(core_script));
            let report = analyze_fixture(&root);
            cleanup(&root);
            assert_eq!(
                report.engine.detected_engine,
                EngineKind::RpgMaker,
                "{core_script}"
            );
            assert_eq!(report.engine.confidence, ConfidenceTier::High);
        }
    }

    /// The check runs before the user downloads the AI, so it has to give the answer Start
    /// translation gives afterwards.
    #[test]
    fn the_check_answers_like_start_translation() {
        const MAP: &str = r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Hello there."]}]}]}]}"#;
        /// Relative path and content of a game's files.
        type GameFiles = &'static [(&'static str, &'static str)];
        let cases: [(&str, GameFiles, TranslationSupport); 9] = [
            (
                "rpg_maker_mv",
                &[("www/js/rpg_core.js", ""), ("www/data/Map001.json", MAP)],
                TranslationSupport::Ready,
            ),
            (
                "rpg_maker_mz",
                &[("js/rmmz_core.js", ""), ("data/Map001.json", MAP)],
                TranslationSupport::Ready,
            ),
            (
                "rpg_maker_ace",
                &[("Game.rgss3a", "packed")],
                TranslationSupport::TextNotReadable,
            ),
            (
                "rpg_maker_encrypted",
                &[
                    ("www/js/rpg_core.js", ""),
                    ("www/data/Map001.json", "packed"),
                ],
                TranslationSupport::TextNotReadable,
            ),
            (
                "tyrano",
                &[
                    ("tyrano.js", ""),
                    ("data/scenario/scene1.ks", "Hello there.[p]\n"),
                ],
                TranslationSupport::Ready,
            ),
            (
                "renpy",
                &[
                    ("renpy/__init__.py", ""),
                    ("game/script.rpy", "label start:\n    \"Hello there.\"\n"),
                ],
                TranslationSupport::NeedsThaiFont,
            ),
            (
                "renpy_packed",
                &[("renpy/__init__.py", ""), ("game/archive.rpa", "packed")],
                TranslationSupport::TextNotReadable,
            ),
            (
                "unity",
                &[("Game_Data/Managed/Assembly-CSharp.dll", "")],
                TranslationSupport::EngineNotSupported,
            ),
            (
                "anti_cheat",
                &[
                    ("www/js/rpg_core.js", ""),
                    ("www/data/Map001.json", MAP),
                    ("EasyAntiCheat/EasyAntiCheat_x64.dll", ""),
                ],
                TranslationSupport::UnsafeGame,
            ),
        ];
        for (name, files, expected) in cases {
            let root = temp_dir(name);
            write_file(&root.join("Game.exe"));
            for (path, content) in files {
                write_file(&root.join(path));
                fs::write(root.join(path), content).expect("write fixture text");
            }

            let report = analyze_fixture(&root);
            let profile = crate::translator::cache::TranslationCache::new_in_memory()
                .expect("cache")
                .create_game_profile(crate::profiles::CreateGameProfileRequest {
                    engine: serialized(&report.engine.detected_engine),
                    safety_classification: serialized(&report.safety.classification),
                    ..crate::k4_static_pipeline_status_tests::profile_request(&root)
                })
                .expect("save the game")
                .profile;
            let draft = source_capability::scan_source_capability(&profile)
                .map(|report| crate::translation_project::draft_translation_project(&report));
            cleanup(&root);

            assert_eq!(report.translation_support, expected, "{name}");
            let draft = draft.expect("scan").expect("draft");
            assert_eq!(
                draft.project_creation_allowed && !draft.units.is_empty(),
                expected == TranslationSupport::Ready,
                "{name}: {:?}",
                draft.blockers
            );
        }
    }

    fn serialized(value: &impl Serialize) -> String {
        serde_json::to_value(value)
            .expect("json")
            .as_str()
            .expect("string")
            .to_string()
    }

    #[test]
    fn a_folder_with_helper_programs_picks_the_game_itself() {
        let root = temp_dir("helper_programs");
        for program in [
            "unins000.exe",
            "Config.exe",
            "crashpad_handler.exe",
            "notification_helper.exe",
            "HeavenForDeathTheLongNameEdition.exe",
        ] {
            write_file(&root.join(program));
        }
        let picked = analyze_fixture(&root).executable.expect("program").filename;
        let picked_for_helper = analyze_fixture(&root.join("unins000.exe"))
            .executable
            .expect("program")
            .filename;
        for program in ["HeavenForDeathTheLongNameEdition.exe", "Config.exe"] {
            fs::remove_file(root.join(program)).expect("remove program");
        }
        let helper_only = analyze_fixture(&root).executable.expect("program").filename;
        cleanup(&root);

        assert_eq!(picked, "HeavenForDeathTheLongNameEdition.exe");
        assert_eq!(picked_for_helper, picked);
        assert_eq!(helper_only, "unins000.exe");
    }

    #[test]
    fn helper_programs_are_told_by_whole_words_not_by_how_a_name_starts() {
        for helper in [
            "unins000.exe",
            "uninstall.exe",
            "setup.exe",
            "setup-x64.exe",
            "installer.exe",
            "config.exe",
            "updater.exe",
            "crashpad_handler.exe",
            "unitycrashhandler64.exe",
            "vcredist_x86.exe",
        ] {
            assert!(is_helper_program(helper), "{helper}");
        }
        for game in [
            "crashlands.exe",
            "updated love.exe",
            "installation01.exe",
            "configurable hearts.exe",
        ] {
            assert!(!is_helper_program(game), "{game}");
        }
    }

    #[test]
    fn detects_kirikiri() {
        let root = temp_dir("kirikiri");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("data.xp3"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::Kirikiri);
        cleanup(&root);
    }

    #[test]
    fn detects_kirikiri_z_executable() {
        let root = temp_dir("kirikiri_z");
        write_file(&root.join("krkrz.exe"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::Kirikiri);
        cleanup(&root);
    }

    #[test]
    fn detects_tyranoscript() {
        let root = temp_dir("tyranoscript");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("tyrano.js"));
        write_file(&root.join("data/scenario/scene1.ks"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::TyranoScript);
        cleanup(&root);
    }

    #[test]
    fn detects_nscripter() {
        let root = temp_dir("nscripter");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("nscript.dat"));
        write_file(&root.join("0.txt"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::Nscripter);
        cleanup(&root);
    }

    #[test]
    fn detects_siglus_engine() {
        let root = temp_dir("siglus_engine");
        write_file(&root.join("SiglusEngine.exe"));
        write_file(&root.join("data.sig"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::SiglusEngine);
        cleanup(&root);
    }

    #[test]
    fn detects_artemis_system_nnn() {
        let root = temp_dir("artemis_system_nnn");
        write_file(&root.join("artemis.exe"));
        write_file(&root.join("systemNNN/script.dat"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::ArtemisSystemNnn);
        cleanup(&root);
    }

    #[test]
    fn detects_unreal() {
        let root = temp_dir("unreal");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("Engine/Binaries/Win64/Game-Win64-Shipping.exe"));
        write_file(&root.join("Content/Paks/game.pak"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::Unreal);
        cleanup(&root);
    }

    #[test]
    fn unknown_engine_when_evidence_is_insufficient() {
        let root = temp_dir("unknown");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("readme.dat"));
        let report = analyze_fixture(&root);
        assert_eq!(report.engine.detected_engine, EngineKind::Unknown);
        cleanup(&root);
    }

    #[test]
    fn contradictory_engine_signals_are_reported() {
        let root = temp_dir("contradictory");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("renpy/__init__.py"));
        write_file(&root.join("archive.rpa"));
        write_file(&root.join("data.xp3"));
        let report = analyze_fixture(&root);
        assert!(!report.engine.contradictory_evidence.is_empty());
        cleanup(&root);
    }

    #[test]
    fn steam_api_alone_is_not_blocking() {
        let root = temp_dir("steam");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("renpy/__init__.py"));
        write_file(&root.join("archive.rpa"));
        write_file(&root.join("steam_api64.dll"));
        let report = analyze_fixture(&root);
        assert_ne!(
            report.safety.classification,
            SafetyClass::OnlineOrAntiCheatRisk
        );
        assert!(report
            .safety
            .risk_signals
            .iter()
            .all(|signal| signal.level != RiskSignalLevel::Blocking));
        cleanup(&root);
    }

    #[test]
    fn socket_dll_alone_is_not_blocking() {
        let root = temp_dir("socket");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("renpy/__init__.py"));
        write_file(&root.join("archive.rpa"));
        write_file(&root.join("ws2_32.dll"));
        let report = analyze_fixture(&root);
        assert_ne!(
            report.safety.classification,
            SafetyClass::OnlineOrAntiCheatRisk
        );
        cleanup(&root);
    }

    #[test]
    fn ordinary_game_files_are_not_taken_for_online_or_anti_cheat_parts() {
        let root = temp_dir("ordinary_names");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("www/js/rpg_core.js"));
        for asset in [
            "img/pictures/VanguardKnight.png",
            "img/enemies/Vanguard.png",
            "img/faces/FaceItems.png",
            "img/pictures/MaidService.png",
            "audio/se/BattleYell.ogg",
            "audio/se/RocketLauncher.ogg",
            "audio/se/Unprotected.ogg",
            "img/pictures/EndgameGuard.png",
        ] {
            write_file(&root.join("www").join(asset));
        }
        let report = analyze_fixture(&root);
        cleanup(&root);

        assert_eq!(report.safety.risk_signals, []);
        assert_eq!(report.safety.classification, SafetyClass::SafeOffline);
    }

    #[test]
    fn anti_cheat_systems_are_found_by_their_own_names() {
        for part in [
            "EasyAntiCheat/EasyAntiCheat_EOS.sys",
            "start/EasyAntiCheat_Setup.exe",
            "BattlEye/readme.txt",
            "BEService_x64.exe",
            "bin/BEClient_x64.dll",
            "vgk.sys",
            "vgc.exe",
            "FACEIT/anything.dat",
            "faceit.exe",
            "XIGNCODE/x3.xem",
            "GameGuard/GameMon.des",
            "GameGuard.des",
            "nProtect/readme.txt",
            "npggNT64.des",
        ] {
            assert!(
                blocking_signal_name(&part.to_lowercase()).is_some(),
                "{part}"
            );
        }
        assert_eq!(
            warning_signal_name("gamelauncher.exe", "gamelauncher.exe"),
            Some("Launcher/service component")
        );
    }

    #[test]
    fn anti_cheat_blocks_game_bridge() {
        let root = temp_dir("anticheat");
        write_file(&root.join("Game.exe"));
        write_file(&root.join("Game_Data/Managed/Assembly-CSharp.dll"));
        write_file(&root.join("EasyAntiCheat_EOS.sys"));
        let report = analyze_fixture(&root);
        assert_eq!(
            report.safety.classification,
            SafetyClass::OnlineOrAntiCheatRisk
        );
        assert_eq!(report.capabilities.game_bridge, CapabilityStatus::Blocked);
        assert!(!report.capabilities.game_bridge_supported);
        assert!(report
            .capabilities
            .bridge_blocking_reasons
            .iter()
            .any(|reason| reason.contains("anti-cheat")));
        cleanup(&root);
    }

    #[test]
    fn unity_mono_reports_compatible_bepinex_candidate() {
        let pack = create_k1_fixture_pack();
        let report = analyze_fixture(&pack.unity_mono);
        let candidate = only_bridge_candidate(&report);
        assert_eq!(candidate.kind, BridgeAdapterKind::BepinexHarmony);
        assert_eq!(candidate.injection_method, InjectionMethod::BepinexHarmony);
        assert_eq!(candidate.estimated_complexity, AdapterComplexity::High);
        assert!(candidate.compatible);
        assert!(report.capabilities.game_bridge_supported);
    }

    #[test]
    fn unity_il2cpp_blocks_bepinex_candidate() {
        let pack = create_k1_fixture_pack();
        let report = analyze_fixture(&pack.unity_il2cpp);
        let candidate = only_bridge_candidate(&report);
        assert_eq!(candidate.kind, BridgeAdapterKind::BepinexHarmony);
        assert!(!candidate.compatible);
        assert_eq!(candidate.estimated_complexity, AdapterComplexity::Blocked);
        assert!(candidate
            .blocking_reasons
            .iter()
            .any(|reason| reason.contains("IL2CPP")));
    }

    #[test]
    fn kirikiri_reports_compatible_tvp_plugin_candidate() {
        let pack = create_k1_fixture_pack();
        let report = analyze_fixture(&pack.kirikiri);
        let candidate = only_bridge_candidate(&report);
        assert_eq!(candidate.kind, BridgeAdapterKind::KirikiriTvpPlugin);
        assert_eq!(candidate.injection_method, InjectionMethod::NativePlugin);
        assert_eq!(candidate.estimated_complexity, AdapterComplexity::Low);
        assert!(candidate.compatible);
    }

    #[test]
    fn rpg_maker_mv_reports_rgss_candidate_blocked_as_future_adapter() {
        let pack = create_k1_fixture_pack();
        let report = analyze_fixture(&pack.rpg_maker);
        let candidate = only_bridge_candidate(&report);
        assert_eq!(candidate.kind, BridgeAdapterKind::RgssTextHook);
        assert!(!candidate.compatible);
        assert!(candidate
            .blocking_reasons
            .iter()
            .any(|reason| reason.contains("MV/MZ")));
    }

    #[test]
    fn rpg_maker_rgss_reports_compatible_script_hook_candidate() {
        let pack = create_k1_fixture_pack();
        let report = analyze_fixture(&pack.rpg_maker_rgss);
        let candidate = only_bridge_candidate(&report);
        assert_eq!(candidate.kind, BridgeAdapterKind::RgssTextHook);
        assert_eq!(candidate.injection_method, InjectionMethod::ScriptHook);
        assert_eq!(candidate.estimated_complexity, AdapterComplexity::Medium);
        assert!(candidate.compatible);
    }

    #[test]
    fn tyranoscript_reports_static_path_without_bridge_adapter() {
        let pack = create_k1_fixture_pack();
        let report = analyze_fixture(&pack.tyrano_script);
        let candidate = only_bridge_candidate(&report);
        assert_eq!(
            report.capabilities.static_patch,
            CapabilityStatus::Candidate
        );
        assert_eq!(candidate.kind, BridgeAdapterKind::Unknown);
        assert!(!candidate.compatible);
        assert!(candidate
            .blocking_reasons
            .iter()
            .any(|reason| reason.contains("K4 static .ks")));
    }

    #[test]
    fn cancellation_returns_canceled_error() {
        let root = temp_dir("cancel");
        write_file(&root.join("Game.exe"));
        let cancel = AtomicBool::new(true);
        let err = analyze_game_path(&root, "analysis-test", &cancel)
            .expect_err("canceled analysis should fail");
        assert_eq!(err.code, "ANALYSIS_CANCELED");
        cleanup(&root);
    }

    #[test]
    fn cancellation_during_executable_hash_returns_canceled_error() {
        let root = temp_dir("hash_cancel");
        let executable = root.join("Game.exe");
        write_file(&executable);
        let cancel = AtomicBool::new(true);
        let err = hash_file_if_bounded(&executable, 7, DEFAULT_MAX_HASH_BYTES, &cancel)
            .expect_err("canceled hash should fail");
        assert_eq!(err.code, "ANALYSIS_CANCELED");
        cleanup(&root);
    }

    #[test]
    fn stale_analysis_result_is_rejected_by_state() {
        let mut state = GameAnalysisState::default();
        let run_one = state.start("analysis-one".to_string());
        let run_two = state.start("analysis-two".to_string());
        assert!(!state.is_current(&run_one));
        assert!(run_one.cancel_flag.load(Ordering::SeqCst));
        assert!(state.is_current(&run_two));
    }

    #[test]
    fn malformed_path_returns_error_without_panic() {
        let root = temp_dir("malformed");
        let malformed = PathBuf::from(format!("{}\0bad", root.display()));
        let result = panic::catch_unwind(|| {
            analyze_game_path(&malformed, "analysis-test", &AtomicBool::new(false))
        });
        assert!(result.is_ok());
        assert!(result.unwrap().is_err());
        cleanup(&root);
    }

    #[test]
    fn unknown_directory_does_not_panic() {
        let root = temp_dir("no_panic");
        write_file(&root.join("notes.bin"));
        let result = panic::catch_unwind(|| analyze_fixture(&root));
        assert!(result.is_ok());
        cleanup(&root);
    }
}
