//! Read-only source capability scanner for K2.4 static translation readiness.

use crate::game_analysis::EngineKind;
use crate::{profiles, translation_project};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

const TARGET_LANGUAGE: &str = "th";
const MAX_SCAN_FILES: usize = 20_000;
const MAX_SCAN_DEPTH: usize = 8;
/// Far above any script a person wrote: large RPG Maker games pass 10 MB in CommonEvents.json.
const MAX_SOURCE_DOCUMENT_BYTES: u64 = 64 * 1024 * 1024;
pub const KOTONE_GAME_MARKER_DIR: &str = ".kotone";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub enum TranslationReadinessState {
    ReadyForProject,
    NeedsManualReview,
    NeedsFontPlan,
    NeedsModel,
    NeedsWritePermission,
    OverlayFallbackRecommended,
    BlockedUnsupportedEngine,
    BlockedProtectedArchive,
    BlockedUnsafeGame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceLayoutState {
    RenpyPlainSource,
    RenpySourceWithArchive,
    RenpyArchiveOnly,
    RpgMakerMvJsonSource,
    TyranoScriptScenarioSource,
    NoSupportedSource,
    UnsupportedEngine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveProtectionState {
    NoneDetected,
    ArchivePresent,
    ArchiveOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdapterSupportState {
    ScanSupported,
    ManualReviewRequired,
    Unsupported,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FontStyleReadiness {
    Unresolved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetRootWriteState {
    NotChecked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExistingPatchState {
    NotDetected,
    DetectedManualReview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NonKotoneModConflictState {
    NotDetected,
    ExistingTargetTranslationTree,
    ExistingModDirectory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AiAllowedOperation {
    SummarizeScanRisk,
    TranslateBoundedUnitsAfterProjectCreation,
    RepairValidatedUnitOutputAfterProjectCreation,
}

/// Whether Kotone can translate a game, decided from the files a translation would read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationSupport {
    Ready,
    /// Kotone reads the Ren'Py script but cannot give the game a Thai font yet.
    NeedsThaiFont,
    /// The text is packed, compiled, or stored in a layout Kotone does not read.
    TextNotReadable,
    EngineNotSupported,
    /// Online or anti-cheat parts: Kotone never changes such a game's files.
    UnsafeGame,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationReadinessReport {
    pub game_identity: SourceScanGameIdentity,
    pub installation_path: String,
    pub engine_detected: String,
    pub engine_confidence: String,
    pub safety_classification: String,
    pub source_layout: SourceLayout,
    pub archive_protection_state: ArchiveProtectionState,
    pub adapter_support_state: AdapterSupportState,
    pub translatable_documents: Vec<SourceDocumentReport>,
    pub unsupported_documents: Vec<UnsupportedSourceDocument>,
    pub existing_translation_tree: ExistingTranslationTree,
    pub existing_kotone_patch_state: ExistingKotonePatchState,
    pub existing_non_kotone_mod_conflict_state: ExistingNonKotoneModConflictState,
    pub font_style_readiness: FontStyleReport,
    pub writable_target_roots: Vec<WritableTargetRoot>,
    pub source_fingerprints: Vec<SourceFingerprint>,
    pub allowed_install_strategies: Vec<InstallStrategy>,
    pub blocked_install_strategies: Vec<BlockedInstallStrategy>,
    pub ai_allowed_operations: Vec<AiAllowedOperation>,
    pub manual_decisions_required: Vec<String>,
    pub readiness_state: TranslationReadinessState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceScanGameIdentity {
    pub profile_id: String,
    pub display_name: String,
    pub analysis_id: String,
    pub analysis_fingerprint: String,
    pub executable_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceLayout {
    pub state: SourceLayoutState,
    pub source_root: Option<String>,
    pub source_document_count: usize,
    pub archive_count: usize,
    pub scanned_file_count: usize,
    pub scanned_directory_count: usize,
    pub skipped_file_count: usize,
    pub permission_denied_count: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceDocumentReport {
    pub relative_path: String,
    pub byte_len: u64,
    pub fingerprint_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnsupportedSourceDocument {
    pub relative_path: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExistingTranslationTree {
    pub target_language: String,
    pub languages: Vec<String>,
    pub target_language_present: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExistingKotonePatchState {
    pub state: ExistingPatchState,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExistingNonKotoneModConflictState {
    pub state: NonKotoneModConflictState,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FontStyleReport {
    pub state: FontStyleReadiness,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WritableTargetRoot {
    pub strategy: String,
    pub relative_path: String,
    pub state: TargetRootWriteState,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceFingerprint {
    pub relative_path: String,
    pub sha256: String,
    pub byte_len: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallStrategy {
    pub strategy: String,
    pub relative_target_root: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockedInstallStrategy {
    pub strategy: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceCapabilityError {
    pub code: &'static str,
    pub message: String,
}

impl SourceCapabilityError {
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

#[derive(Debug, Default)]
struct ScanInventory {
    translatable_documents: Vec<SourceDocumentReport>,
    unsupported_documents: Vec<UnsupportedSourceDocument>,
    source_fingerprints: Vec<SourceFingerprint>,
    archives: Vec<String>,
    translation_languages: BTreeSet<String>,
    kotone_patch_markers: Vec<String>,
    non_kotone_mod_markers: Vec<String>,
    files_seen: usize,
    directories_seen: usize,
    files_skipped: usize,
    permission_denied: usize,
    truncated: bool,
}

pub fn scan_source_capability(
    profile: &profiles::GameProfile,
) -> Result<TranslationReadinessReport, SourceCapabilityError> {
    scan_source_capability_for_target_language(profile, TARGET_LANGUAGE)
}

/// Checks a game that is not saved yet the way Start translation does, so the answer given
/// before the user installs the AI is the one the translation gives later.
pub fn translation_support(
    installation_path: &Path,
    engine: &EngineKind,
    is_unsafe: bool,
) -> Result<TranslationSupport, SourceCapabilityError> {
    if is_unsafe {
        return Ok(TranslationSupport::UnsafeGame);
    }
    let is_renpy = *engine == EngineKind::Renpy;
    let is_rpg_maker = *engine == EngineKind::RpgMaker;
    let is_tyrano_script = *engine == EngineKind::TyranoScript;
    if !is_renpy && !is_rpg_maker && !is_tyrano_script {
        return Ok(TranslationSupport::EngineNotSupported);
    }
    let root = canonical_installation_root(&installation_path.to_string_lossy())?;
    let inventory = scan_installation(&root, is_renpy, is_rpg_maker, is_tyrano_script)?;
    let has_text = inventory.translatable_documents.iter().any(|document| {
        fs::read_to_string(root.join(&document.relative_path)).is_ok_and(|content| {
            translation_project::document_has_translatable_line(&document.relative_path, &content)
        })
    });
    Ok(if !has_text {
        TranslationSupport::TextNotReadable
    } else if is_renpy {
        TranslationSupport::NeedsThaiFont
    } else {
        TranslationSupport::Ready
    })
}

pub fn scan_source_capability_for_target_language(
    profile: &profiles::GameProfile,
    target_language: &str,
) -> Result<TranslationReadinessReport, SourceCapabilityError> {
    let target_language = normalize_target_language(target_language);
    let installation_root = canonical_installation_root(&profile.canonical_installation_path)?;
    let is_renpy = profile.engine.eq_ignore_ascii_case("renpy");
    let is_rpg_maker = is_rpg_maker_engine(&profile.engine);
    let is_tyrano_script = is_tyrano_script_engine(&profile.engine);
    let is_unsafe = profile
        .safety_classification
        .eq_ignore_ascii_case("online_or_anti_cheat_risk");
    let inventory =
        scan_installation(&installation_root, is_renpy, is_rpg_maker, is_tyrano_script)?;

    let archive_state = archive_state(&inventory);
    let source_layout_state = source_layout_state(
        is_renpy,
        is_rpg_maker,
        is_tyrano_script,
        &inventory,
        archive_state,
    );
    let existing_translation_tree = existing_translation_tree(&inventory, &target_language);
    let existing_kotone_patch_state = existing_kotone_patch_state(&inventory);
    let existing_non_kotone_mod_conflict_state =
        existing_non_kotone_mod_conflict_state(&inventory, &existing_translation_tree);
    let readiness_state = readiness_state(
        is_unsafe,
        is_renpy,
        is_rpg_maker,
        is_tyrano_script,
        archive_state,
        &inventory,
        &existing_non_kotone_mod_conflict_state,
    );
    let adapter_support_state =
        adapter_support_state(is_renpy, is_rpg_maker, is_tyrano_script, readiness_state);
    let allowed_install_strategies = allowed_install_strategies(
        is_unsafe,
        is_renpy,
        is_rpg_maker,
        is_tyrano_script,
        &inventory,
        archive_state,
        &target_language,
    );
    let blocked_install_strategies = blocked_install_strategies(
        is_unsafe,
        is_renpy,
        is_rpg_maker,
        is_tyrano_script,
        &inventory,
        archive_state,
    );
    let ai_allowed_operations = ai_allowed_operations(
        is_unsafe,
        is_renpy,
        is_rpg_maker,
        is_tyrano_script,
        &inventory,
    );
    let manual_decisions_required = manual_decisions_required(readiness_state, &target_language);
    let rpg_maker_data_root = rpg_maker_data_root(&inventory);

    Ok(TranslationReadinessReport {
        game_identity: SourceScanGameIdentity {
            profile_id: profile.profile_id.clone(),
            display_name: profile.display_name.clone(),
            analysis_id: profile.analysis_id.clone(),
            analysis_fingerprint: profile.analysis_fingerprint.clone(),
            executable_sha256: profile.executable_sha256.clone(),
        },
        installation_path: installation_root.to_string_lossy().to_string(),
        engine_detected: profile.engine.clone(),
        engine_confidence: profile.engine_confidence.clone(),
        safety_classification: profile.safety_classification.clone(),
        source_layout: SourceLayout {
            state: source_layout_state,
            source_root: if is_renpy {
                Some("game".to_string())
            } else if is_rpg_maker {
                Some(rpg_maker_data_root.to_string())
            } else if is_tyrano_script {
                Some("data/scenario".to_string())
            } else {
                None
            },
            source_document_count: inventory.translatable_documents.len(),
            archive_count: inventory.archives.len(),
            scanned_file_count: inventory.files_seen,
            scanned_directory_count: inventory.directories_seen,
            skipped_file_count: inventory.files_skipped,
            permission_denied_count: inventory.permission_denied,
            truncated: inventory.truncated,
        },
        archive_protection_state: archive_state,
        adapter_support_state,
        translatable_documents: inventory.translatable_documents,
        unsupported_documents: inventory.unsupported_documents,
        existing_translation_tree,
        existing_kotone_patch_state,
        existing_non_kotone_mod_conflict_state,
        font_style_readiness: FontStyleReport {
            state: FontStyleReadiness::Unresolved,
            reason: format!(
                "Target language '{target_language}' font/style plan is unresolved in Slice 3, so static project readiness cannot be green."
            ),
        },
        writable_target_roots: writable_target_roots(
            is_renpy,
            is_rpg_maker,
            is_tyrano_script,
            rpg_maker_data_root,
            &target_language,
        ),
        source_fingerprints: inventory.source_fingerprints,
        allowed_install_strategies,
        blocked_install_strategies,
        ai_allowed_operations,
        manual_decisions_required,
        readiness_state,
    })
}

fn normalize_target_language(target_language: &str) -> String {
    let trimmed = target_language.trim();
    if trimmed.is_empty() {
        TARGET_LANGUAGE.to_string()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

fn canonical_installation_root(path: &str) -> Result<PathBuf, SourceCapabilityError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(SourceCapabilityError::new(
            "SOURCE_SCAN_PATH_EMPTY",
            "Profile installation path is empty",
        ));
    }

    let canonical = PathBuf::from(trimmed).canonicalize().map_err(|err| {
        SourceCapabilityError::new(
            "SOURCE_SCAN_PATH_UNREADABLE",
            format!(
                "Profile installation path cannot be read: {}",
                io_kind(&err)
            ),
        )
    })?;
    let metadata = fs::metadata(&canonical).map_err(|err| {
        SourceCapabilityError::new(
            "SOURCE_SCAN_PATH_UNREADABLE",
            format!(
                "Profile installation path metadata cannot be read: {}",
                io_kind(&err)
            ),
        )
    })?;
    if !metadata.is_dir() {
        return Err(SourceCapabilityError::new(
            "SOURCE_SCAN_PATH_NOT_DIRECTORY",
            "Profile installation path is not a directory",
        ));
    }
    Ok(canonical)
}

fn scan_installation(
    root: &Path,
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
) -> Result<ScanInventory, SourceCapabilityError> {
    let mut inventory = ScanInventory::default();
    collect_directory(
        root,
        root,
        0,
        is_renpy,
        is_rpg_maker,
        is_tyrano_script,
        &mut inventory,
    )?;
    sort_inventory(&mut inventory);
    Ok(inventory)
}

fn collect_directory(
    root: &Path,
    dir: &Path,
    depth: usize,
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    inventory: &mut ScanInventory,
) -> Result<(), SourceCapabilityError> {
    if depth > MAX_SCAN_DEPTH || inventory.truncated {
        inventory.truncated = true;
        return Ok(());
    }

    inventory.directories_seen = inventory.directories_seen.saturating_add(1);
    let read_dir = match fs::read_dir(dir) {
        Ok(read_dir) => read_dir,
        Err(err) => {
            record_read_dir_error(root, dir, &err, inventory);
            return Ok(());
        }
    };

    for entry_result in read_dir {
        if inventory.files_seen >= MAX_SCAN_FILES {
            inventory.truncated = true;
            inventory.files_skipped = inventory.files_skipped.saturating_add(1);
            break;
        }

        let entry = match entry_result {
            Ok(entry) => entry,
            Err(err) => {
                record_read_dir_error(root, dir, &err, inventory);
                continue;
            }
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(err) => {
                record_read_dir_error(root, &entry.path(), &err, inventory);
                continue;
            }
        };

        if file_type.is_symlink() {
            inventory.files_skipped = inventory.files_skipped.saturating_add(1);
            continue;
        }

        let canonical = match entry.path().canonicalize() {
            Ok(canonical) => canonical,
            Err(err) => {
                record_read_dir_error(root, &entry.path(), &err, inventory);
                continue;
            }
        };
        if !canonical.starts_with(root) {
            inventory.files_skipped = inventory.files_skipped.saturating_add(1);
            continue;
        }

        let relative_path = relative_path(root, &canonical);
        // The game-folder marker is Kotone's own operation record and outlives a
        // remove, so scanning it would change the readiness fingerprint of every job.
        if file_type.is_dir() && relative_path.eq_ignore_ascii_case(KOTONE_GAME_MARKER_DIR) {
            continue;
        }
        if file_type.is_dir() {
            classify_directory(&relative_path, inventory);
            collect_directory(
                root,
                &canonical,
                depth.saturating_add(1),
                is_renpy,
                is_rpg_maker,
                is_tyrano_script,
                inventory,
            )?;
        } else if file_type.is_file() {
            inventory.files_seen = inventory.files_seen.saturating_add(1);
            classify_file(
                &relative_path,
                &canonical,
                is_renpy,
                is_rpg_maker,
                is_tyrano_script,
                inventory,
            );
        } else {
            inventory.files_skipped = inventory.files_skipped.saturating_add(1);
        }
    }

    Ok(())
}

fn classify_directory(relative_path: &str, inventory: &mut ScanInventory) {
    let parts = path_parts(relative_path);
    if let Some(language) = translation_tree_language(&parts) {
        inventory.translation_languages.insert(language.to_string());
    }

    let lower = relative_path.to_lowercase();
    if lower.contains("/.kotone/") || lower.contains("kotone_patch") {
        inventory
            .kotone_patch_markers
            .push(relative_path.to_string());
    }
    if lower == "game/mods" || lower.starts_with("game/mods/") || lower == "mods" {
        inventory
            .non_kotone_mod_markers
            .push(relative_path.to_string());
    }
}

fn classify_file(
    relative_path: &str,
    path: &Path,
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    inventory: &mut ScanInventory,
) {
    let lower = relative_path.to_lowercase();
    let parts = path_parts(relative_path);

    if lower.ends_with(".rpa") {
        inventory.archives.push(relative_path.to_string());
        return;
    }

    if let Some(language) = translation_tree_language(&parts) {
        inventory.translation_languages.insert(language.to_string());
        return;
    }

    if lower.contains("kotone_patch") || lower.ends_with("kotone_manifest.json") {
        inventory
            .kotone_patch_markers
            .push(relative_path.to_string());
    }

    if is_rpg_maker && is_rpg_maker_data_source_path(relative_path) {
        record_source_document(relative_path, path, inventory);
        return;
    }

    if is_tyrano_script && lower.ends_with(".ks") {
        if is_tyrano_script_scenario_source_path(relative_path) {
            record_source_document(relative_path, path, inventory);
        } else {
            inventory
                .unsupported_documents
                .push(UnsupportedSourceDocument {
                    relative_path: relative_path.to_string(),
                    reason:
                        "TyranoScript source scanning is limited to data/scenario/**/*.ks files"
                            .to_string(),
                });
        }
        return;
    }

    if lower.ends_with(".rpyc") || lower.ends_with(".rpyb") {
        inventory
            .unsupported_documents
            .push(UnsupportedSourceDocument {
                relative_path: relative_path.to_string(),
                reason: "Compiled Ren'Py script is not source-readable in Slice 3".to_string(),
            });
        return;
    }

    if !is_renpy || !lower.ends_with(".rpy") {
        return;
    }

    if !is_renpy_game_source_path(&parts) {
        inventory
            .unsupported_documents
            .push(UnsupportedSourceDocument {
                relative_path: relative_path.to_string(),
                reason: "Ren'Py source scanning is limited to game/*.rpy outside game/tl"
                    .to_string(),
            });
        return;
    }

    record_source_document(relative_path, path, inventory);
}

fn record_source_document(relative_path: &str, path: &Path, inventory: &mut ScanInventory) {
    match source_document_report(relative_path, path) {
        Ok(document) => {
            inventory.source_fingerprints.push(SourceFingerprint {
                relative_path: document.relative_path.clone(),
                sha256: document.fingerprint_sha256.clone(),
                byte_len: document.byte_len,
            });
            inventory.translatable_documents.push(document);
        }
        Err(reason) => inventory
            .unsupported_documents
            .push(UnsupportedSourceDocument {
                relative_path: relative_path.to_string(),
                reason,
            }),
    }
}

fn source_document_report(
    relative_path: &str,
    path: &Path,
) -> Result<SourceDocumentReport, String> {
    let metadata =
        fs::metadata(path).map_err(|err| format!("metadata unavailable: {}", io_kind(&err)))?;
    if metadata.len() > MAX_SOURCE_DOCUMENT_BYTES {
        return Err(format!(
            "document exceeds the size bound of {} bytes",
            MAX_SOURCE_DOCUMENT_BYTES
        ));
    }
    let fingerprint_sha256 =
        hash_file(path).map_err(|err| format!("fingerprint failed: {}", io_kind(&err)))?;
    Ok(SourceDocumentReport {
        relative_path: relative_path.to_string(),
        byte_len: metadata.len(),
        fingerprint_sha256,
    })
}

fn hash_file(path: &Path) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{:02x}", byte))
        .collect())
}

fn record_read_dir_error(root: &Path, path: &Path, err: &io::Error, inventory: &mut ScanInventory) {
    if err.kind() == io::ErrorKind::PermissionDenied {
        inventory.permission_denied = inventory.permission_denied.saturating_add(1);
    } else {
        inventory.files_skipped = inventory.files_skipped.saturating_add(1);
    }
    let relative = relative_path(root, path);
    inventory
        .unsupported_documents
        .push(UnsupportedSourceDocument {
            relative_path: relative,
            reason: format!("path could not be scanned: {}", io_kind(err)),
        });
}

fn sort_inventory(inventory: &mut ScanInventory) {
    inventory
        .translatable_documents
        .sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    inventory
        .unsupported_documents
        .sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    inventory
        .source_fingerprints
        .sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    inventory.archives.sort();
    inventory.kotone_patch_markers.sort();
    inventory.non_kotone_mod_markers.sort();
}

fn archive_state(inventory: &ScanInventory) -> ArchiveProtectionState {
    if inventory.archives.is_empty() {
        ArchiveProtectionState::NoneDetected
    } else if inventory.translatable_documents.is_empty() {
        ArchiveProtectionState::ArchiveOnly
    } else {
        ArchiveProtectionState::ArchivePresent
    }
}

fn source_layout_state(
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    inventory: &ScanInventory,
    archive_state: ArchiveProtectionState,
) -> SourceLayoutState {
    if is_rpg_maker {
        if inventory.translatable_documents.is_empty() {
            SourceLayoutState::NoSupportedSource
        } else {
            SourceLayoutState::RpgMakerMvJsonSource
        }
    } else if is_tyrano_script {
        if inventory.translatable_documents.is_empty() {
            SourceLayoutState::NoSupportedSource
        } else {
            SourceLayoutState::TyranoScriptScenarioSource
        }
    } else if !is_renpy && !is_rpg_maker && !is_tyrano_script {
        SourceLayoutState::UnsupportedEngine
    } else if archive_state == ArchiveProtectionState::ArchiveOnly {
        SourceLayoutState::RenpyArchiveOnly
    } else if !inventory.translatable_documents.is_empty()
        && archive_state == ArchiveProtectionState::ArchivePresent
    {
        SourceLayoutState::RenpySourceWithArchive
    } else if !inventory.translatable_documents.is_empty() {
        SourceLayoutState::RenpyPlainSource
    } else {
        SourceLayoutState::NoSupportedSource
    }
}

fn readiness_state(
    is_unsafe: bool,
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    archive_state: ArchiveProtectionState,
    inventory: &ScanInventory,
    conflict_state: &ExistingNonKotoneModConflictState,
) -> TranslationReadinessState {
    if is_unsafe {
        TranslationReadinessState::BlockedUnsafeGame
    } else if !is_renpy && !is_rpg_maker && !is_tyrano_script {
        TranslationReadinessState::BlockedUnsupportedEngine
    } else if is_renpy && archive_state == ArchiveProtectionState::ArchiveOnly {
        TranslationReadinessState::BlockedProtectedArchive
    } else if inventory.translatable_documents.is_empty() {
        TranslationReadinessState::OverlayFallbackRecommended
    } else if is_renpy && conflict_state.state != NonKotoneModConflictState::NotDetected {
        TranslationReadinessState::NeedsManualReview
    } else if is_rpg_maker || is_tyrano_script {
        TranslationReadinessState::ReadyForProject
    } else {
        TranslationReadinessState::NeedsFontPlan
    }
}

fn adapter_support_state(
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    readiness: TranslationReadinessState,
) -> AdapterSupportState {
    match readiness {
        TranslationReadinessState::BlockedUnsafeGame
        | TranslationReadinessState::BlockedProtectedArchive => AdapterSupportState::Blocked,
        TranslationReadinessState::BlockedUnsupportedEngine
            if !is_renpy && !is_rpg_maker && !is_tyrano_script =>
        {
            AdapterSupportState::Unsupported
        }
        TranslationReadinessState::NeedsManualReview
        | TranslationReadinessState::OverlayFallbackRecommended => {
            AdapterSupportState::ManualReviewRequired
        }
        _ => AdapterSupportState::ScanSupported,
    }
}

fn existing_translation_tree(
    inventory: &ScanInventory,
    target_language: &str,
) -> ExistingTranslationTree {
    let languages: Vec<String> = inventory.translation_languages.iter().cloned().collect();
    ExistingTranslationTree {
        target_language: target_language.to_string(),
        target_language_present: languages.iter().any(|language| language == target_language),
        languages,
    }
}

fn existing_kotone_patch_state(inventory: &ScanInventory) -> ExistingKotonePatchState {
    if inventory.kotone_patch_markers.is_empty() {
        ExistingKotonePatchState {
            state: ExistingPatchState::NotDetected,
            evidence: Vec::new(),
        }
    } else {
        ExistingKotonePatchState {
            state: ExistingPatchState::DetectedManualReview,
            evidence: inventory.kotone_patch_markers.clone(),
        }
    }
}

fn existing_non_kotone_mod_conflict_state(
    inventory: &ScanInventory,
    tree: &ExistingTranslationTree,
) -> ExistingNonKotoneModConflictState {
    if tree.target_language_present {
        ExistingNonKotoneModConflictState {
            state: NonKotoneModConflictState::ExistingTargetTranslationTree,
            evidence: vec![format!("game/tl/{}", tree.target_language)],
        }
    } else if !inventory.non_kotone_mod_markers.is_empty() {
        ExistingNonKotoneModConflictState {
            state: NonKotoneModConflictState::ExistingModDirectory,
            evidence: inventory.non_kotone_mod_markers.clone(),
        }
    } else {
        ExistingNonKotoneModConflictState {
            state: NonKotoneModConflictState::NotDetected,
            evidence: Vec::new(),
        }
    }
}

fn allowed_install_strategies(
    is_unsafe: bool,
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    inventory: &ScanInventory,
    archive_state: ArchiveProtectionState,
    target_language: &str,
) -> Vec<InstallStrategy> {
    if is_unsafe
        || (!is_renpy && !is_rpg_maker && !is_tyrano_script)
        || (is_renpy && archive_state == ArchiveProtectionState::ArchiveOnly)
        || inventory.translatable_documents.is_empty()
    {
        return Vec::new();
    }

    if is_rpg_maker {
        vec![InstallStrategy {
            strategy: "rpg_maker_mv_json_replacement".to_string(),
            relative_target_root: rpg_maker_data_root(inventory).to_string(),
            description:
                "Use K4 manifest-backed RPG Maker MV JSON replacement with backup and restore"
                    .to_string(),
        }]
    } else if is_tyrano_script {
        vec![InstallStrategy {
            strategy: "tyranoscript_scenario_patch".to_string(),
            relative_target_root: "data/scenario".to_string(),
            description:
                "Build Kotone-owned TyranoScript scenario patch files in staging from data/scenario/*.ks without writing into the game during the read-only stage"
                    .to_string(),
        }]
    } else {
        vec![InstallStrategy {
            strategy: "renpy_translation_tree".to_string(),
            relative_target_root: format!("game/tl/{target_language}"),
            description: "Use Ren'Py native translation tree without overwriting source scripts"
                .to_string(),
        }]
    }
}

fn blocked_install_strategies(
    is_unsafe: bool,
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    inventory: &ScanInventory,
    archive_state: ArchiveProtectionState,
) -> Vec<BlockedInstallStrategy> {
    let mut blocked = Vec::new();
    if is_renpy {
        blocked.push(BlockedInstallStrategy {
            strategy: "original_file_replacement".to_string(),
            reason: "Original script replacement is out of scope for Ren'Py; K4 uses the native translation tree"
                .to_string(),
        });
    }
    if is_tyrano_script {
        blocked.push(BlockedInstallStrategy {
            strategy: "original_file_replacement".to_string(),
            reason: "TyranoScript original file replacement is out of scope for the read-only K4 path; Kotone only builds staging artifacts in this slice."
                .to_string(),
        });
    }

    if is_unsafe {
        blocked.push(BlockedInstallStrategy {
            strategy: "static_translation_project".to_string(),
            reason: "Profile safety classification is online_or_anti_cheat_risk".to_string(),
        });
    }
    if !is_renpy && !is_rpg_maker && !is_tyrano_script {
        blocked.push(BlockedInstallStrategy {
            strategy: "renpy_translation_tree".to_string(),
            reason: "Detected engine does not have a Slice 3 source adapter".to_string(),
        });
    }
    if archive_state == ArchiveProtectionState::ArchiveOnly {
        blocked.push(BlockedInstallStrategy {
            strategy: "protected_archive_extraction".to_string(),
            reason: "Archive-only Ren'Py source is not extracted or bypassed by Slice 3"
                .to_string(),
        });
    }
    if is_renpy && inventory.translatable_documents.is_empty() {
        blocked.push(BlockedInstallStrategy {
            strategy: "renpy_translation_tree".to_string(),
            reason: "No accessible game/*.rpy source documents were found".to_string(),
        });
    }
    if is_rpg_maker && inventory.translatable_documents.is_empty() {
        blocked.push(BlockedInstallStrategy {
            strategy: "rpg_maker_mv_json_replacement".to_string(),
            reason: "No accessible RPG Maker MV/MZ data JSON documents were found".to_string(),
        });
    }
    if is_tyrano_script && inventory.translatable_documents.is_empty() {
        blocked.push(BlockedInstallStrategy {
            strategy: "tyranoscript_scenario_patch".to_string(),
            reason: "No accessible TyranoScript data/scenario/*.ks source documents were found"
                .to_string(),
        });
    }

    blocked
}

fn ai_allowed_operations(
    is_unsafe: bool,
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    inventory: &ScanInventory,
) -> Vec<AiAllowedOperation> {
    if is_unsafe {
        return Vec::new();
    }

    let mut operations = vec![AiAllowedOperation::SummarizeScanRisk];
    if (is_renpy || is_rpg_maker || is_tyrano_script)
        && !inventory.translatable_documents.is_empty()
    {
        operations.push(AiAllowedOperation::TranslateBoundedUnitsAfterProjectCreation);
        operations.push(AiAllowedOperation::RepairValidatedUnitOutputAfterProjectCreation);
    }
    operations
}

fn manual_decisions_required(
    readiness: TranslationReadinessState,
    target_language: &str,
) -> Vec<String> {
    match readiness {
        TranslationReadinessState::NeedsFontPlan => {
            vec![format!("Choose and validate a target-language font/style plan for '{target_language}' before creating a static translation project.")]
        }
        TranslationReadinessState::NeedsManualReview => {
            vec![
                "Review existing translation/mod files before Kotone creates owned artifacts."
                    .to_string(),
            ]
        }
        TranslationReadinessState::OverlayFallbackRecommended => {
            vec![
                "Kotone cannot read this game's text files yet; provide accessible source files for static translation."
                    .to_string(),
            ]
        }
        TranslationReadinessState::BlockedUnsupportedEngine => {
            vec![
                "A verified source adapter is required for this engine before static translation."
                    .to_string(),
            ]
        }
        TranslationReadinessState::BlockedProtectedArchive => {
            vec!["Archive-only or protected source requires manual review; Slice 3 will not extract or bypass it."
                .to_string()]
        }
        TranslationReadinessState::BlockedUnsafeGame => {
            vec!["Safety classification blocks static translation until the installation is reviewed."
                .to_string()]
        }
        _ => Vec::new(),
    }
}

fn writable_target_roots(
    is_renpy: bool,
    is_rpg_maker: bool,
    is_tyrano_script: bool,
    rpg_maker_data_root: &str,
    target_language: &str,
) -> Vec<WritableTargetRoot> {
    if is_rpg_maker {
        return vec![WritableTargetRoot {
            strategy: "rpg_maker_mv_json_replacement".to_string(),
            relative_path: rpg_maker_data_root.to_string(),
            state: TargetRootWriteState::NotChecked,
            reason: "K4 write operations are gated by manifest hash checks and backup/restore."
                .to_string(),
        }];
    }

    if is_renpy {
        return vec![WritableTargetRoot {
            strategy: "renpy_translation_tree".to_string(),
            relative_path: format!("game/tl/{target_language}"),
            state: TargetRootWriteState::NotChecked,
            reason: "Slice 3 is read-only and does not probe-write into user game directories."
                .to_string(),
        }];
    }

    if is_tyrano_script {
        return vec![WritableTargetRoot {
            strategy: "tyranoscript_scenario_patch".to_string(),
            relative_path: "data/scenario".to_string(),
            state: TargetRootWriteState::NotChecked,
            reason: "K4 read-only staging builds do not probe-write into user game directories."
                .to_string(),
        }];
    }

    Vec::new()
}

fn is_renpy_game_source_path(parts: &[&str]) -> bool {
    parts.len() >= 2 && parts[0].eq_ignore_ascii_case("game") && !is_under_translation_tree(parts)
}

fn is_rpg_maker_engine(engine: &str) -> bool {
    let compact: String = engine
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace() && *ch != '_' && *ch != '-')
        .flat_map(char::to_lowercase)
        .collect();
    compact.contains("rpgmaker")
}

fn is_tyrano_script_engine(engine: &str) -> bool {
    let compact: String = engine
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace() && *ch != '_' && *ch != '-')
        .flat_map(char::to_lowercase)
        .collect();
    compact == "tyrano" || compact.contains("tyranoscript")
}

/// The folder the game's readable data files are in; `www/data` when none was found.
fn rpg_maker_data_root(inventory: &ScanInventory) -> &'static str {
    let in_data_folder = inventory
        .translatable_documents
        .first()
        .is_some_and(|document| {
            !document
                .relative_path
                .to_ascii_lowercase()
                .starts_with("www/")
        });
    if in_data_folder {
        "data"
    } else {
        "www/data"
    }
}

/// Map, common event and battle event files of an RPG Maker game. MV keeps them in `www/data`,
/// MZ (and MV deployed without `www`) in `data`.
pub(crate) fn is_rpg_maker_data_source_path(relative_path: &str) -> bool {
    let file = match path_parts(relative_path).as_slice() {
        [www, data, file]
            if www.eq_ignore_ascii_case("www") && data.eq_ignore_ascii_case("data") =>
        {
            file.to_ascii_lowercase()
        }
        [data, file] if data.eq_ignore_ascii_case("data") => file.to_ascii_lowercase(),
        _ => return false,
    };
    (file.starts_with("map") && file.ends_with(".json"))
        || file == "commonevents.json"
        || file == "troops.json"
}

pub(crate) fn is_tyrano_script_scenario_source_path(relative_path: &str) -> bool {
    matches!(
        path_parts(relative_path).as_slice(),
        [data, scenario, .., file]
            if data.eq_ignore_ascii_case("data")
                && scenario.eq_ignore_ascii_case("scenario")
                && file.to_ascii_lowercase().ends_with(".ks")
    )
}

fn translation_tree_language<'a>(parts: &'a [&str]) -> Option<&'a str> {
    if parts.len() >= 3 && is_under_translation_tree(parts) {
        Some(parts[2])
    } else {
        None
    }
}

fn is_under_translation_tree(parts: &[&str]) -> bool {
    parts.len() >= 2 && parts[0].eq_ignore_ascii_case("game") && parts[1].eq_ignore_ascii_case("tl")
}

fn path_parts(path: &str) -> Vec<&str> {
    path.split('/').filter(|part| !part.is_empty()).collect()
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn io_kind(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::NotFound => "not found",
        io::ErrorKind::PermissionDenied => "permission denied",
        io::ErrorKind::InvalidInput => "invalid input",
        io::ErrorKind::InvalidData => "invalid data",
        io::ErrorKind::TimedOut => "timed out",
        io::ErrorKind::Interrupted => "interrupted",
        _ => "I/O error",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{InstallationStatus, PreferredDeliveryMode};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "kotone_source_capability_{}_{}_{}",
            std::process::id(),
            id,
            name
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp root");
        root
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, content).expect("write fixture");
    }

    fn profile(root: &Path, engine: &str, safety: &str) -> profiles::GameProfile {
        profiles::GameProfile {
            profile_id: "gp_test".to_string(),
            display_name: "Fixture VN".to_string(),
            canonical_installation_path: root.to_string_lossy().to_string(),
            canonical_executable_path: None,
            executable_filename: None,
            engine: engine.to_string(),
            engine_confidence: "high".to_string(),
            safety_classification: safety.to_string(),
            capability_static_patch: "candidate".to_string(),
            capability_game_bridge: "manual_review".to_string(),
            capability_overlay: "available".to_string(),
            executable_architecture: None,
            executable_file_size: None,
            executable_last_modified_unix_secs: None,
            executable_sha256: None,
            analysis_id: "analysis-test".to_string(),
            analysis_fingerprint: "analysis-fingerprint".to_string(),
            preferred_delivery_mode: PreferredDeliveryMode::Auto,
            source_language_override: None,
            installation_status: InstallationStatus::Available,
            user_notes: None,
            created_at: "2026-06-22T00:00:00Z".to_string(),
            updated_at: "2026-06-22T00:00:00Z".to_string(),
            last_seen_at: None,
            revision: 1,
            warnings: Vec::new(),
        }
    }

    fn scan(root: &Path) -> TranslationReadinessReport {
        let report = scan_source_capability(&profile(root, "renpy", "safe_offline"))
            .expect("scan source capability");
        let _ = fs::remove_dir_all(root);
        report
    }

    #[test]
    fn renpy_plain_source_reports_documents_and_translation_tree_strategy() {
        let root = temp_root("plain");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"こんにちは\"\n",
        );

        let report = scan(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::NeedsFontPlan
        );
        assert_eq!(
            report.source_layout.state,
            SourceLayoutState::RenpyPlainSource
        );
        assert_eq!(report.translatable_documents.len(), 1);
        assert_eq!(
            report.translatable_documents[0].relative_path,
            "game/script.rpy"
        );
        assert!(report
            .allowed_install_strategies
            .iter()
            .any(|strategy| strategy.strategy == "renpy_translation_tree"
                && strategy.relative_target_root == "game/tl/th"));
        assert!(report
            .blocked_install_strategies
            .iter()
            .any(|strategy| { strategy.strategy == "original_file_replacement" }));
    }

    #[test]
    fn renpy_existing_translation_tree_is_detected_and_not_source() {
        let root = temp_root("existing_tl");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"こんにちは\"\n",
        );
        write_file(
            &root.join("game/tl/th/script.rpy"),
            "translate th start:\n    \"สวัสดี\"\n",
        );

        let report = scan(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::NeedsManualReview
        );
        assert!(report.existing_translation_tree.target_language_present);
        assert_eq!(report.existing_translation_tree.languages, vec!["th"]);
        assert_eq!(report.translatable_documents.len(), 1);
        assert!(report
            .translatable_documents
            .iter()
            .all(|document| !document.relative_path.starts_with("game/tl/")));
    }

    #[test]
    fn renpy_target_language_changes_translation_tree_paths() {
        let root = temp_root("target_language_en");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"Hello\"\n",
        );
        write_file(
            &root.join("game/tl/en/script.rpy"),
            "translate en start:\n    \"Hello\"\n",
        );

        let report = scan_source_capability_for_target_language(
            &profile(&root, "renpy", "safe_offline"),
            "en",
        )
        .expect("target-aware scan");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(report.existing_translation_tree.target_language, "en");
        assert!(report.existing_translation_tree.target_language_present);
        assert_eq!(
            report.existing_non_kotone_mod_conflict_state.evidence,
            vec!["game/tl/en"]
        );
        assert!(report
            .allowed_install_strategies
            .iter()
            .any(|strategy| strategy.relative_target_root == "game/tl/en"));
        assert!(report
            .writable_target_roots
            .iter()
            .any(|root| root.relative_path == "game/tl/en"));
    }

    #[test]
    fn renpy_archive_only_is_blocked_not_ready() {
        let root = temp_root("archive_only");
        write_file(&root.join("game/archive.rpa"), "archive bytes");

        let report = scan(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::BlockedProtectedArchive
        );
        assert_eq!(
            report.archive_protection_state,
            ArchiveProtectionState::ArchiveOnly
        );
        assert!(report.allowed_install_strategies.is_empty());
    }

    #[test]
    fn renpy_without_readable_source_recommends_overlay_fallback() {
        let root = temp_root("no_source");
        write_file(&root.join("game/images/bg.png"), "not script source");

        let report = scan(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::OverlayFallbackRecommended
        );
        assert_eq!(
            report.source_layout.state,
            SourceLayoutState::NoSupportedSource
        );
        assert!(report.allowed_install_strategies.is_empty());
    }

    #[test]
    fn unsupported_engine_is_not_static_ready() {
        let root = temp_root("unsupported");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"こんにちは\"\n",
        );
        let report = scan_source_capability(&profile(&root, "unknown", "safe_offline"))
            .expect("scan source capability");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::BlockedUnsupportedEngine
        );
        assert!(report.allowed_install_strategies.is_empty());
    }

    #[test]
    fn rpg_maker_mv_json_source_is_ready_for_project() {
        let root = temp_root("rpg_maker_mv");
        write_file(
            &root.join("www/data/Map002.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Please talk to the angel on the left."]}]}]}]}"#,
        );
        write_file(
            &root.join("www/data/System.json"),
            r#"{"gameTitle":"Fixture"}"#,
        );

        let report = scan_source_capability(&profile(&root, "RPG Maker", "safe_offline"))
            .expect("scan source capability");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::ReadyForProject
        );
        assert_eq!(
            report.source_layout.state,
            SourceLayoutState::RpgMakerMvJsonSource
        );
        assert_eq!(
            report.source_layout.source_root.as_deref(),
            Some("www/data")
        );
        assert_eq!(report.translatable_documents.len(), 1);
        assert_eq!(
            report.translatable_documents[0].relative_path,
            "www/data/Map002.json"
        );
        assert!(report
            .allowed_install_strategies
            .iter()
            .any(
                |strategy| strategy.strategy == "rpg_maker_mv_json_replacement"
                    && strategy.relative_target_root == "www/data"
            ));
        assert!(report
            .ai_allowed_operations
            .iter()
            .any(|operation| matches!(
                operation,
                AiAllowedOperation::TranslateBoundedUnitsAfterProjectCreation
            )));
    }

    #[test]
    fn tyranoscript_scenario_source_is_ready_for_project() {
        let root = temp_root("tyranoscript");
        write_file(
            &root.join("data/scenario/scene1.ks"),
            "; comment\n*start\n#ミナ\nこんにちは[r]\n",
        );
        write_file(&root.join("data/others/system.ks"), "@ignore\n");

        let report = scan_source_capability(&profile(&root, "TyranoScript", "safe_offline"))
            .expect("scan source capability");
        let before = fs::read_to_string(root.join("data/scenario/scene1.ks")).expect("read before");
        let after = fs::read_to_string(root.join("data/scenario/scene1.ks")).expect("read after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::ReadyForProject
        );
        assert_eq!(
            report.source_layout.state,
            SourceLayoutState::TyranoScriptScenarioSource
        );
        assert_eq!(
            report.source_layout.source_root.as_deref(),
            Some("data/scenario")
        );
        assert_eq!(report.translatable_documents.len(), 1);
        assert_eq!(
            report.translatable_documents[0].relative_path,
            "data/scenario/scene1.ks"
        );
        assert!(report
            .allowed_install_strategies
            .iter()
            .any(
                |strategy| strategy.strategy == "tyranoscript_scenario_patch"
                    && strategy.relative_target_root == "data/scenario"
            ));
        assert!(report
            .blocked_install_strategies
            .iter()
            .any(|strategy| strategy.strategy == "original_file_replacement"));
        assert!(report
            .ai_allowed_operations
            .iter()
            .any(|operation| matches!(
                operation,
                AiAllowedOperation::TranslateBoundedUnitsAfterProjectCreation
            )));
        assert_eq!(report.writable_target_roots.len(), 1);
        assert_eq!(
            report.writable_target_roots[0].strategy,
            "tyranoscript_scenario_patch"
        );
        assert_eq!(before, after);
    }

    #[test]
    fn tyranoscript_without_scenario_source_recommends_overlay_fallback() {
        let root = temp_root("tyranoscript_no_source");
        write_file(&root.join("tyrano.js"), "runtime marker");

        let report = scan_source_capability(&profile(&root, "tyranoscript", "safe_offline"))
            .expect("scan source capability");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::OverlayFallbackRecommended
        );
        assert_eq!(
            report.source_layout.state,
            SourceLayoutState::NoSupportedSource
        );
        assert!(report.allowed_install_strategies.is_empty());
        assert!(report
            .blocked_install_strategies
            .iter()
            .any(|strategy| strategy.strategy == "tyranoscript_scenario_patch"));
    }

    #[test]
    fn unsafe_profile_is_blocked() {
        let root = temp_root("unsafe");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"こんにちは\"\n",
        );
        let report = scan_source_capability(&profile(&root, "renpy", "online_or_anti_cheat_risk"))
            .expect("scan source capability");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::BlockedUnsafeGame
        );
        assert!(report.allowed_install_strategies.is_empty());
        assert!(report.ai_allowed_operations.is_empty());
    }

    #[test]
    fn scanner_does_not_modify_source_files() {
        let root = temp_root("read_only");
        let source = root.join("game/script.rpy");
        let content = "label start:\n    \"こんにちは\"\n";
        write_file(&source, content);
        let before = fs::read_to_string(&source).expect("read before");

        let report = scan_source_capability(&profile(&root, "renpy", "safe_offline"))
            .expect("scan source capability");
        let after = fs::read_to_string(&source).expect("read after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(before, after);
        assert_eq!(report.translatable_documents.len(), 1);
    }

    #[test]
    fn source_fingerprints_are_stable_and_change_with_content() {
        let root = temp_root("fingerprint");
        let source = root.join("game/script.rpy");
        write_file(&source, "label start:\n    \"こんにちは\"\n");

        let first =
            scan_source_capability(&profile(&root, "renpy", "safe_offline")).expect("first scan");
        let second =
            scan_source_capability(&profile(&root, "renpy", "safe_offline")).expect("second scan");
        write_file(&source, "label start:\n    \"こんばんは\"\n");
        let third =
            scan_source_capability(&profile(&root, "renpy", "safe_offline")).expect("third scan");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(first.source_fingerprints, second.source_fingerprints);
        assert_ne!(first.source_fingerprints, third.source_fingerprints);
    }

    #[test]
    fn kotone_game_marker_directory_does_not_change_the_readiness_report() {
        let root = temp_root("game_marker_dir");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"こんにちは\"\n",
        );

        let before = scan_source_capability(&profile(&root, "renpy", "safe_offline"))
            .expect("scan before marker");
        write_file(
            &root
                .join(KOTONE_GAME_MARKER_DIR)
                .join("translation_manifest.json"),
            "{}\n",
        );
        let after = scan_source_capability(&profile(&root, "renpy", "safe_offline"))
            .expect("scan after marker");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            serde_json::to_string(&before).expect("serialize report before marker"),
            serde_json::to_string(&after).expect("serialize report after marker")
        );
    }
}
