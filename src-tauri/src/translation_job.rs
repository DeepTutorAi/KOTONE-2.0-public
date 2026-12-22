//! Persistent translation job snapshots for K2.4 Slice 6.

use crate::source_capability::{
    is_rpg_maker_data_source_path, is_tyrano_script_scenario_source_path,
    NonKotoneModConflictState, SourceLayoutState, TranslationReadinessReport,
    TranslationReadinessState, KOTONE_GAME_MARKER_DIR,
};
use crate::token_validation;
use crate::translation_project::{
    self, TranslationProjectDraft, TranslationUnitKind, RPG_MAKER_SPEAKER_NAME_PARAMETER,
    TRANSLATION_UNIT_RULES_VERSION,
};
use rusqlite::{params, types::Type, Connection, ErrorCode, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const STATIC_ARTIFACT_OWNER_MARKER: &str = "kotone_static_patch_artifact";
const STATIC_ARTIFACT_OWNER_VERSION: &str = "k4-slice-9-v1";
const STATIC_ARTIFACT_MANIFEST_FILENAME: &str = "kotone_static_artifact_manifest.json";
const STATIC_ARTIFACT_BUILD_TIMESTAMP: &str = "deterministic_static_artifact_build_v1";
/// Where versions before 0.1.6 kept the original game files, inside the staged artifact.
const STATIC_ARTIFACT_BACKUP_DIR: &str = ".kotone-backup";
const STATIC_GAME_MARKER_DIR: &str = KOTONE_GAME_MARKER_DIR;
/// The original game files, kept beside the marker that describes them: Remove still works
/// after Kotone's own data was deleted, and moving the game moves them too.
const STATIC_GAME_BACKUP_DIR: &str = "backup";
const STATIC_GAME_MARKER_FILENAME: &str = "translation_manifest.json";
const STATIC_GAME_MARKER_OWNER_MARKER: &str = "kotone_static_patch_game_marker";
const STATIC_GAME_MARKER_OWNER_VERSION: &str = "k4-static-patch-marker-v1";
const DEFAULT_STATIC_TARGET_LANGUAGE: &str = "th";
const RENAME_RETRY_PAUSES_MS: [u64; 3] = [50, 150, 300];
const RENPY_SCRIPT_EXTENSION: &str = ".rpy";
const RENPY_COMPILED_SCRIPT_EXTENSION: &str = ".rpyc";
/// Apply failed while writing and put back every game file it changed.
pub(crate) const APPLY_FAILED_RESTORED_BLOCKER: &str = "apply_failed_restored";
/// Apply failed while writing and could not put back every game file it changed.
pub(crate) const APPLY_FAILED_NOT_RESTORED_BLOCKER: &str = "apply_failed_not_restored";
/// Remove stopped partway; the marker still records the patch, so Remove can run again.
pub(crate) const REMOVE_FAILED_PARTWAY_BLOCKER: &str = "remove_failed_partway";
/// Remove put back every file it could, but the original of some translated file is lost. Only
/// the game's own installer or store can bring it back.
pub(crate) const REMOVE_BACKUP_MISSING_BLOCKER: &str = "remove_backup_missing";
const GAME_MARKER_WRITE_FAILED_BLOCKER: &str = "game_marker_write_failed";

fn default_static_target_language() -> String {
    DEFAULT_STATIC_TARGET_LANGUAGE.to_string()
}

fn default_true() -> bool {
    true
}

pub fn static_artifact_manifest_path(artifact_root: &Path) -> PathBuf {
    artifact_root.join(STATIC_ARTIFACT_MANIFEST_FILENAME)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationJobState {
    Created,
    ReadyForTranslation,
    BlockedNeedsFontPlan,
    BlockedManualReview,
    StaleSourceChanged,
    Interrupted,
    CompletedPlaceholder,
}

impl TranslationJobState {
    fn as_db(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::ReadyForTranslation => "ready_for_translation",
            Self::BlockedNeedsFontPlan => "blocked_needs_font_plan",
            Self::BlockedManualReview => "blocked_manual_review",
            Self::StaleSourceChanged => "stale_source_changed",
            Self::Interrupted => "interrupted",
            Self::CompletedPlaceholder => "completed_placeholder",
        }
    }

    fn from_db(value: &str) -> rusqlite::Result<Self> {
        match value {
            "created" => Ok(Self::Created),
            "ready_for_translation" => Ok(Self::ReadyForTranslation),
            "blocked_needs_font_plan" => Ok(Self::BlockedNeedsFontPlan),
            "blocked_manual_review" => Ok(Self::BlockedManualReview),
            "stale_source_changed" => Ok(Self::StaleSourceChanged),
            "interrupted" => Ok(Self::Interrupted),
            "completed_placeholder" => Ok(Self::CompletedPlaceholder),
            other => Err(invalid_db_value(other)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchBuildState {
    NotStarted,
}

impl PatchBuildState {
    fn as_db(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
        }
    }

    fn from_db(value: &str) -> rusqlite::Result<Self> {
        match value {
            "not_started" => Ok(Self::NotStarted),
            other => Err(invalid_db_value(other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJob {
    pub job_id: String,
    pub profile_id: String,
    pub draft_id: String,
    pub readiness_state: String,
    pub readiness_report_fingerprint: String,
    pub source_fingerprints: Vec<TranslationJobSourceFingerprint>,
    pub unit_ids: Vec<String>,
    pub frozen_units: Vec<TranslationJobFrozenUnit>,
    pub job_state: TranslationJobState,
    pub patch_build_state: PatchBuildState,
    pub provider_identity: Option<String>,
    pub model_identity: Option<String>,
    pub prompt_identity: Option<String>,
    pub blockers: Vec<TranslationJobBlocker>,
    pub resume_blockers: Vec<TranslationJobBlocker>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobSourceFingerprint {
    pub relative_path: String,
    pub sha256: String,
    pub byte_len: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobFrozenUnit {
    pub unit_id: String,
    pub source_file: String,
    pub line_number: usize,
    pub source_fingerprint_sha256: String,
    pub original_text: String,
    pub frozen_text: String,
    pub token_shape_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobBlocker {
    pub code: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationJobResumeCheck {
    pub job: TranslationJob,
    pub can_resume: bool,
    pub blockers: Vec<TranslationJobBlocker>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobUnitTranslationResult {
    pub unit_id: String,
    pub state: TranslationUnitTranslationState,
    pub provider_trace_id: Option<String>,
    pub accepted_text: Option<String>,
    pub validation: Option<token_validation::TranslationOutputValidationResult>,
    pub failure: Option<TranslationJobProviderFailure>,
    pub repair_attempt_count: usize,
    pub attempts: Vec<TranslationJobUnitAttemptResult>,
    /// Model and prompt version that produced this result; `None` for results saved
    /// before they were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_version: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobUnitAttemptResult {
    pub attempt_number: usize,
    pub state: TranslationUnitTranslationState,
    pub provider_trace_id: Option<String>,
    pub validation: Option<token_validation::TranslationOutputValidationResult>,
    pub failure: Option<TranslationJobProviderFailure>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationUnitTranslationState {
    Accepted,
    NeedsRepair,
    RepairedAccepted,
    RepairFailed,
    ProviderFailed,
    FrozenSnapshotInvalid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobProviderFailure {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationJobStaticArtifactBuildOptions {
    pub output_root: PathBuf,
    pub artifact_relative_path: Option<PathBuf>,
    pub target_language: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationJobStaticArtifactBuildResult {
    pub job: TranslationJob,
    pub can_build: bool,
    pub blockers: Vec<TranslationJobBlocker>,
    pub artifact: Option<TranslationJobStaticArtifact>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationJobStaticArtifact {
    pub output_root: PathBuf,
    pub artifact_path: PathBuf,
    pub manifest_path: PathBuf,
    pub manifest: TranslationJobStaticArtifactManifest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobStaticArtifactManifest {
    pub ownership_marker: String,
    pub ownership_version: String,
    pub artifact_id: String,
    pub job_id: String,
    pub profile_id: String,
    #[serde(default = "default_static_target_language")]
    pub target_language: String,
    pub readiness_report_fingerprint: String,
    pub source_fingerprints: Vec<TranslationJobSourceFingerprint>,
    pub generated_files: Vec<TranslationJobGeneratedArtifactFile>,
    pub build_timestamp: String,
    /// Fingerprint of the accepted results the artifact was built from; absent in
    /// manifests written by earlier versions.
    #[serde(default)]
    pub accepted_results_fingerprint: Option<String>,
}

/// Identifies the accepted text of every unit, so a staged artifact can tell when the
/// translation changed after it was built.
pub fn accepted_results_fingerprint(
    unit_results: &[TranslationJobUnitTranslationResult],
) -> String {
    let mut accepted = unit_results
        .iter()
        .filter(|result| {
            matches!(
                result.state,
                TranslationUnitTranslationState::Accepted
                    | TranslationUnitTranslationState::RepairedAccepted
            )
        })
        .filter_map(|result| Some((result.unit_id.as_str(), result.accepted_text.as_deref()?)))
        .collect::<Vec<_>>();
    accepted.sort_unstable();
    let parts = accepted
        .iter()
        .flat_map(|(unit_id, accepted_text)| [*unit_id, *accepted_text])
        .collect::<Vec<_>>();
    hash_to_id("accepted_results", &parts)
}

pub fn static_artifact_manifest_is_kotone_owned(
    manifest: &TranslationJobStaticArtifactManifest,
) -> bool {
    manifest.ownership_marker == STATIC_ARTIFACT_OWNER_MARKER
        && manifest.ownership_version == STATIC_ARTIFACT_OWNER_VERSION
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobGeneratedArtifactFile {
    pub relative_path: String,
    pub sha256: String,
    pub byte_len: u64,
    #[serde(default = "default_true")]
    pub kotone_owned: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationJobStaticPatchOperation {
    DryRun,
    Apply,
    Verify,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationJobStaticPatchOperationStatus {
    Ready,
    Applied,
    Verified,
    Removed,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationJobStaticPatchPathAction {
    Write,
    Verify,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationJobStaticPatchHashTarget {
    StagedArtifact,
    Destination,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationJobStaticPatchOperationOptions {
    pub artifact_root: PathBuf,
    pub game_root: PathBuf,
    pub game_executable_path: Option<PathBuf>,
    pub target_language: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationJobStaticPatchOperationResult {
    pub job: TranslationJob,
    pub operation: TranslationJobStaticPatchOperation,
    pub status: TranslationJobStaticPatchOperationStatus,
    pub blockers: Vec<TranslationJobBlocker>,
    pub planned_paths: Vec<TranslationJobStaticPatchPlannedPath>,
    pub hashes_checked: Vec<TranslationJobStaticPatchHashCheck>,
    pub manifest: Option<TranslationJobStaticArtifactManifest>,
    pub game_marker: Option<TranslationJobStaticPatchGameMarker>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationJobStaticPatchGameMarker {
    pub ownership_marker: String,
    pub ownership_version: String,
    pub kotone_version: String,
    pub profile_id: String,
    pub job_id: String,
    pub target_language: String,
    pub operation_status: TranslationJobStaticPatchOperationStatus,
    pub artifact_id: String,
    pub readiness_report_fingerprint: String,
    pub source_fingerprints: Vec<TranslationJobSourceFingerprint>,
    pub game_root: PathBuf,
    pub executable_path: Option<PathBuf>,
    pub executable_sha256: Option<String>,
    pub manifest_sha256: String,
    pub generated_file_count: usize,
    pub generated_files: Vec<TranslationJobGeneratedArtifactFile>,
    pub backup_paths: Vec<PathBuf>,
    pub updated_at_unix_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationJobStaticPatchPlannedPath {
    pub relative_path: String,
    pub artifact_path: Option<PathBuf>,
    pub destination_path: PathBuf,
    pub action: TranslationJobStaticPatchPathAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationJobStaticPatchHashCheck {
    pub relative_path: String,
    pub target: TranslationJobStaticPatchHashTarget,
    pub expected_sha256: String,
    pub actual_sha256: Option<String>,
    pub matched: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum TranslationJobError {
    DuplicateJob,
    DuplicateUnitId,
    InvalidInput,
    NotFound,
    DatabaseBusy,
    Database(String),
    Filesystem(String),
    Serialization(String),
}

impl TranslationJobError {
    pub fn to_client_message(&self) -> String {
        match self {
            Self::DuplicateJob => {
                "Translation job already exists for this project snapshot [TRANSLATION_JOB_DUPLICATE]"
                    .to_string()
            }
            Self::DuplicateUnitId => {
                "Translation job contains duplicate unit IDs [TRANSLATION_JOB_DUPLICATE_UNIT]"
                    .to_string()
            }
            Self::InvalidInput => {
                "Translation job input is invalid [TRANSLATION_JOB_INPUT_INVALID]".to_string()
            }
            Self::NotFound => {
                "Translation job was not found [TRANSLATION_JOB_NOT_FOUND]".to_string()
            }
            Self::DatabaseBusy => {
                "Translation job database is temporarily busy; please retry [TRANSLATION_JOB_DB_BUSY]"
                    .to_string()
            }
            Self::Database(message) => {
                format!("Translation job database error: {message} [TRANSLATION_JOB_DB]")
            }
            Self::Filesystem(message) => {
                format!("Translation job filesystem error: {message} [TRANSLATION_JOB_FS]")
            }
            Self::Serialization(message) => {
                format!("Translation job serialization error: {message} [TRANSLATION_JOB_SERDE]")
            }
        }
    }
}

pub fn migrate_v4(conn: &Connection) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS translation_jobs (
            job_id TEXT PRIMARY KEY,
            profile_id TEXT NOT NULL,
            draft_id TEXT NOT NULL,
            readiness_state TEXT NOT NULL,
            readiness_report_fingerprint TEXT NOT NULL,
            source_fingerprints_json TEXT NOT NULL,
            unit_ids_json TEXT NOT NULL,
            frozen_units_json TEXT NOT NULL,
            job_state TEXT NOT NULL CHECK(job_state IN (
                'created',
                'ready_for_translation',
                'blocked_needs_font_plan',
                'blocked_manual_review',
                'stale_source_changed',
                'interrupted',
                'completed_placeholder'
            )),
            patch_build_state TEXT NOT NULL CHECK(patch_build_state = 'not_started'),
            provider_identity TEXT,
            model_identity TEXT,
            prompt_identity TEXT,
            blockers_json TEXT NOT NULL DEFAULT '[]',
            resume_blockers_json TEXT NOT NULL DEFAULT '[]',
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE(profile_id, readiness_report_fingerprint)
        );

        CREATE INDEX IF NOT EXISTS idx_translation_jobs_profile
            ON translation_jobs(profile_id);
        CREATE INDEX IF NOT EXISTS idx_translation_jobs_state
            ON translation_jobs(job_state);
        ",
    )?;
    tx.execute(
        "INSERT INTO schema_version (version)
         SELECT 4
         WHERE NOT EXISTS (SELECT 1 FROM schema_version WHERE version = 4)",
        [],
    )?;
    tx.commit()
}

pub fn migrate_v7_unit_results(conn: &Connection) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS translation_job_unit_results (
            job_id TEXT NOT NULL,
            unit_id TEXT NOT NULL,
            result_state TEXT NOT NULL,
            accepted INTEGER NOT NULL DEFAULT 0,
            result_json TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (job_id, unit_id),
            FOREIGN KEY(job_id) REFERENCES translation_jobs(job_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_translation_job_unit_results_job
            ON translation_job_unit_results(job_id, accepted);
        ",
    )?;
    tx.execute(
        "INSERT INTO schema_version (version)
         SELECT 7
         WHERE NOT EXISTS (SELECT 1 FROM schema_version WHERE version = 7)",
        [],
    )?;
    tx.commit()
}

pub struct TranslationJobRepository<'conn> {
    conn: &'conn Connection,
}

impl<'conn> TranslationJobRepository<'conn> {
    pub fn new(conn: &'conn Connection) -> Self {
        Self { conn }
    }

    pub fn create_job_from_project(
        &self,
        report: &TranslationReadinessReport,
        draft: &TranslationProjectDraft,
    ) -> Result<TranslationJob, TranslationJobError> {
        validate_project_pair(report, draft)?;
        reject_duplicate_unit_ids(&draft.units)?;

        let source_fingerprints = source_fingerprints_from_report(report);
        let unit_ids = draft
            .units
            .iter()
            .map(|unit| unit.unit_id.clone())
            .collect::<Vec<_>>();
        let frozen_units = draft
            .units
            .iter()
            .map(|unit| {
                let frozen = token_validation::freeze_translation_unit(unit);
                TranslationJobFrozenUnit {
                    unit_id: unit.unit_id.clone(),
                    source_file: unit.source_file.clone(),
                    line_number: unit.line_number,
                    source_fingerprint_sha256: unit.source_fingerprint_sha256.clone(),
                    original_text: unit.original_text.clone(),
                    frozen_text: frozen.frozen_text,
                    token_shape_hash: frozen.token_shape_hash,
                }
            })
            .collect::<Vec<_>>();
        let readiness_report_fingerprint = stable_readiness_report_fingerprint(report)?;
        let job_id = job_id_for_project(report, draft)?;
        let job_state = initial_job_state(report.readiness_state)?;
        let blockers = job_blockers(report, draft);

        self.conn
            .execute(
                "INSERT INTO translation_jobs (
                    job_id, profile_id, draft_id, readiness_state,
                    readiness_report_fingerprint, source_fingerprints_json, unit_ids_json,
                    frozen_units_json, job_state, patch_build_state, provider_identity,
                    model_identity, prompt_identity, blockers_json, resume_blockers_json
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, NULL, NULL, NULL, ?11, '[]')",
                params![
                    job_id,
                    draft.profile_id,
                    draft.draft_id,
                    readiness_state_label(report.readiness_state),
                    readiness_report_fingerprint,
                    to_json(&source_fingerprints)?,
                    to_json(&unit_ids)?,
                    to_json(&frozen_units)?,
                    job_state.as_db(),
                    PatchBuildState::NotStarted.as_db(),
                    to_json(&blockers)?,
                ],
            )
            .map_err(map_db_error)?;

        self.mark_other_jobs_stale(&draft.profile_id, &job_id)?;
        self.get_job(&job_id)?.ok_or(TranslationJobError::NotFound)
    }

    /// The game's files can match only one of its jobs. Starting or reviving one marks the
    /// others; going back to the files of another revives that one.
    fn mark_other_jobs_stale(
        &self,
        profile_id: &str,
        job_id: &str,
    ) -> Result<(), TranslationJobError> {
        let blockers = [TranslationJobBlocker {
            code: "source_fingerprint_changed".to_string(),
            reason: "Other files of this game were translated since.".to_string(),
        }];
        self.conn
            .execute(
                "UPDATE translation_jobs
                 SET job_state = ?1, resume_blockers_json = ?2
                 WHERE profile_id = ?3 AND job_id <> ?4 AND job_state <> ?1",
                params![
                    TranslationJobState::StaleSourceChanged.as_db(),
                    to_json(&blockers)?,
                    profile_id,
                    job_id
                ],
            )
            .map_err(map_db_error)?;
        Ok(())
    }

    /// The jobs of one game, or of all of them: first the one that fits the game's files, then
    /// the stale ones, each newest first.
    pub fn list_jobs(
        &self,
        profile_id: Option<&str>,
    ) -> Result<Vec<TranslationJob>, TranslationJobError> {
        let mut jobs = Vec::new();
        if let Some(profile_id) = profile_id.and_then(empty_to_none) {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT
                        job_id, profile_id, draft_id, readiness_state,
                        readiness_report_fingerprint, source_fingerprints_json, unit_ids_json,
                        frozen_units_json, job_state, patch_build_state, provider_identity,
                        model_identity, prompt_identity, blockers_json, resume_blockers_json,
                        created_at, updated_at
                     FROM translation_jobs
                     WHERE profile_id = ?1
                     ORDER BY job_state = 'stale_source_changed', created_at DESC, job_id",
                )
                .map_err(map_db_error)?;
            let rows = stmt
                .query_map([profile_id], row_to_job)
                .map_err(map_db_error)?;
            for row in rows {
                jobs.push(row.map_err(map_db_error)?);
            }
        } else {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT
                        job_id, profile_id, draft_id, readiness_state,
                        readiness_report_fingerprint, source_fingerprints_json, unit_ids_json,
                        frozen_units_json, job_state, patch_build_state, provider_identity,
                        model_identity, prompt_identity, blockers_json, resume_blockers_json,
                        created_at, updated_at
                     FROM translation_jobs
                     ORDER BY job_state = 'stale_source_changed', created_at DESC, job_id",
                )
                .map_err(map_db_error)?;
            let rows = stmt.query_map([], row_to_job).map_err(map_db_error)?;
            for row in rows {
                jobs.push(row.map_err(map_db_error)?);
            }
        }
        Ok(jobs)
    }

    pub fn get_job(&self, job_id: &str) -> Result<Option<TranslationJob>, TranslationJobError> {
        let trimmed = empty_to_none(job_id).ok_or(TranslationJobError::InvalidInput)?;
        self.conn
            .query_row(
                "SELECT
                    job_id, profile_id, draft_id, readiness_state,
                    readiness_report_fingerprint, source_fingerprints_json, unit_ids_json,
                    frozen_units_json, job_state, patch_build_state, provider_identity,
                    model_identity, prompt_identity, blockers_json, resume_blockers_json,
                    created_at, updated_at
                 FROM translation_jobs
                 WHERE job_id = ?1",
                [trimmed],
                row_to_job,
            )
            .optional()
            .map_err(map_db_error)
    }

    pub fn upsert_unit_results(
        &self,
        job_id: &str,
        unit_results: &[TranslationJobUnitTranslationResult],
    ) -> Result<(), TranslationJobError> {
        let trimmed_job_id = empty_to_none(job_id).ok_or(TranslationJobError::InvalidInput)?;
        if unit_results.is_empty() {
            return Ok(());
        }
        self.get_job(trimmed_job_id)?
            .ok_or(TranslationJobError::NotFound)?;

        let tx = self.conn.unchecked_transaction().map_err(map_db_error)?;
        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO translation_job_unit_results (
                        job_id, unit_id, result_state, accepted, result_json, model_id,
                        prompt_version, updated_at
                     )
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, datetime('now'))
                     ON CONFLICT(job_id, unit_id) DO UPDATE SET
                        result_state = excluded.result_state,
                        accepted = excluded.accepted,
                        result_json = excluded.result_json,
                        model_id = excluded.model_id,
                        prompt_version = excluded.prompt_version,
                        updated_at = datetime('now')",
                )
                .map_err(map_db_error)?;

            for result in unit_results {
                let trimmed_unit_id =
                    empty_to_none(&result.unit_id).ok_or(TranslationJobError::InvalidInput)?;
                let accepted = matches!(
                    result.state,
                    TranslationUnitTranslationState::Accepted
                        | TranslationUnitTranslationState::RepairedAccepted
                );
                stmt.execute(params![
                    trimmed_job_id,
                    trimmed_unit_id,
                    translation_unit_state_label(result.state),
                    if accepted { 1 } else { 0 },
                    to_json(result)?,
                    result.model_id.as_deref(),
                    result.prompt_version,
                ])
                .map_err(map_db_error)?;
            }
        }
        tx.commit().map_err(map_db_error)
    }

    pub fn list_unit_results(
        &self,
        job_id: &str,
    ) -> Result<Vec<TranslationJobUnitTranslationResult>, TranslationJobError> {
        let trimmed_job_id = empty_to_none(job_id).ok_or(TranslationJobError::InvalidInput)?;
        self.get_job(trimmed_job_id)?
            .ok_or(TranslationJobError::NotFound)?;

        let mut stmt = self
            .conn
            .prepare(
                "SELECT result_json, model_id, prompt_version
                 FROM translation_job_unit_results
                 WHERE job_id = ?1
                 ORDER BY rowid",
            )
            .map_err(map_db_error)?;
        let rows = stmt
            .query_map([trimmed_job_id], |row| {
                let result_json: String = row.get(0)?;
                let mut result: TranslationJobUnitTranslationResult = from_json(0, &result_json)?;
                result.model_id = row.get(1)?;
                result.prompt_version = row.get(2)?;
                Ok(result)
            })
            .map_err(map_db_error)?;
        let mut results = Vec::new();
        for row in rows {
            results.push(row.map_err(map_db_error)?);
        }
        Ok(results)
    }

    pub fn check_resume(
        &self,
        job_id: &str,
        current_report: &TranslationReadinessReport,
    ) -> Result<TranslationJobResumeCheck, TranslationJobError> {
        let job = self.get_job(job_id)?.ok_or(TranslationJobError::NotFound)?;
        if job.profile_id != current_report.game_identity.profile_id {
            return Err(TranslationJobError::InvalidInput);
        }

        // Compared piece by piece rather than by identity, so a job planned by an earlier
        // version of Kotone stays usable while the game itself has not changed.
        let source_fingerprint_changed = source_fingerprint_signature(&job.source_fingerprints)
            != source_fingerprint_signature(&source_fingerprints_from_report(current_report));
        let blockers = if source_fingerprint_changed {
            vec![TranslationJobBlocker {
                code: "source_fingerprint_changed".to_string(),
                reason: "Source fingerprints changed since this translation job was created."
                    .to_string(),
            }]
        } else if job.readiness_state != readiness_state_label(current_report.readiness_state) {
            vec![TranslationJobBlocker {
                code: "readiness_report_changed".to_string(),
                reason: "Translation readiness changed since this translation job was created."
                    .to_string(),
            }]
        } else {
            Vec::new()
        };

        if !blockers.is_empty() {
            let stale_job = self.mark_stale_source_changed(&job.job_id, &blockers)?;
            return Ok(TranslationJobResumeCheck {
                can_resume: false,
                blockers,
                job: stale_job,
            });
        }
        // The game holds the files this job was planned from again.
        let job = if job.job_state == TranslationJobState::StaleSourceChanged {
            self.mark_other_jobs_stale(&job.profile_id, &job.job_id)?;
            self.set_job_state(
                &job.job_id,
                initial_job_state(current_report.readiness_state)?,
                &[],
            )?
        } else {
            job
        };
        Ok(TranslationJobResumeCheck {
            can_resume: is_resumable_state(job.job_state),
            blockers: Vec::new(),
            job,
        })
    }

    pub fn build_static_patch_artifact(
        &self,
        job_id: &str,
        current_report: &TranslationReadinessReport,
        unit_results: &[TranslationJobUnitTranslationResult],
        options: &TranslationJobStaticArtifactBuildOptions,
    ) -> Result<TranslationJobStaticArtifactBuildResult, TranslationJobError> {
        let resume = self.check_resume(job_id, current_report)?;
        build_static_patch_artifact_for_resume(resume, current_report, unit_results, options)
    }

    pub fn run_static_patch_artifact_operation(
        &self,
        job_id: &str,
        current_report: &TranslationReadinessReport,
        operation: TranslationJobStaticPatchOperation,
        options: &TranslationJobStaticPatchOperationOptions,
    ) -> Result<TranslationJobStaticPatchOperationResult, TranslationJobError> {
        let job = self.get_job(job_id)?.ok_or(TranslationJobError::NotFound)?;
        run_static_patch_artifact_operation_for_job(job, current_report, operation, options)
    }

    /// Records that the game's files no longer match the job, so the next run plans a new one.
    pub fn mark_stale_source_changed(
        &self,
        job_id: &str,
        blockers: &[TranslationJobBlocker],
    ) -> Result<TranslationJob, TranslationJobError> {
        self.set_job_state(job_id, TranslationJobState::StaleSourceChanged, blockers)
    }

    fn set_job_state(
        &self,
        job_id: &str,
        state: TranslationJobState,
        resume_blockers: &[TranslationJobBlocker],
    ) -> Result<TranslationJob, TranslationJobError> {
        self.conn
            .execute(
                "UPDATE translation_jobs
                 SET job_state = ?1,
                     resume_blockers_json = ?2,
                     updated_at = datetime('now')
                 WHERE job_id = ?3",
                params![state.as_db(), to_json(resume_blockers)?, job_id],
            )
            .map_err(map_db_error)?;
        self.get_job(job_id)?.ok_or(TranslationJobError::NotFound)
    }
}

/// Builds the staged patch of a job whose resume check already ran. It reads the game files
/// and writes the staged patch without the database, so callers release it first.
pub fn build_static_patch_artifact_for_resume(
    resume: TranslationJobResumeCheck,
    current_report: &TranslationReadinessReport,
    unit_results: &[TranslationJobUnitTranslationResult],
    options: &TranslationJobStaticArtifactBuildOptions,
) -> Result<TranslationJobStaticArtifactBuildResult, TranslationJobError> {
    let output_root = validate_static_artifact_output_root(&options.output_root, current_report)?;
    let target_language = validate_static_target_language(&options.target_language)?;
    let manifest_relative_path =
        validate_relative_path(Path::new(STATIC_ARTIFACT_MANIFEST_FILENAME))?;

    if !resume.can_resume {
        let blockers = if resume.blockers.is_empty() {
            vec![TranslationJobBlocker {
                code: "job_state_not_resumable".to_string(),
                reason: "Translation job state is not resumable for Slice 9 artifact build."
                    .to_string(),
            }]
        } else {
            resume.blockers.clone()
        };
        return Ok(TranslationJobStaticArtifactBuildResult {
            job: resume.job,
            can_build: false,
            blockers,
            artifact: None,
        });
    }

    if !is_translatable_state(resume.job.job_state) {
        let blockers = vec![TranslationJobBlocker {
            code: "job_state_not_translatable".to_string(),
            reason: "Translation job state is not ready for Slice 9 artifact build.".to_string(),
        }];
        return Ok(TranslationJobStaticArtifactBuildResult {
            job: resume.job,
            can_build: false,
            blockers,
            artifact: None,
        });
    }

    let accepted_units = accepted_static_artifact_units(&resume.job, unit_results)?;
    let rendered = render_static_artifact_files(
        &resume.job,
        current_report,
        &accepted_units,
        &output_root,
        &target_language,
        options.artifact_relative_path.as_deref(),
    )?;
    let artifact_id = static_artifact_id(&resume.job, &target_language, &rendered.generated_files);
    let manifest = TranslationJobStaticArtifactManifest {
        ownership_marker: STATIC_ARTIFACT_OWNER_MARKER.to_string(),
        ownership_version: STATIC_ARTIFACT_OWNER_VERSION.to_string(),
        artifact_id,
        job_id: resume.job.job_id.clone(),
        profile_id: resume.job.profile_id.clone(),
        target_language,
        readiness_report_fingerprint: resume.job.readiness_report_fingerprint.clone(),
        source_fingerprints: resume.job.source_fingerprints.clone(),
        generated_files: rendered.generated_files,
        build_timestamp: STATIC_ARTIFACT_BUILD_TIMESTAMP.to_string(),
        accepted_results_fingerprint: Some(accepted_results_fingerprint(unit_results)),
    };
    let manifest_json = format!("{}\n", to_pretty_json(&manifest)?);

    let manifest_path = safe_join_output_path(&output_root, &manifest_relative_path)?;
    write_staging_file(&manifest_path, manifest_json.as_bytes())?;

    Ok(TranslationJobStaticArtifactBuildResult {
        job: resume.job,
        can_build: true,
        blockers: Vec::new(),
        artifact: Some(TranslationJobStaticArtifact {
            output_root,
            artifact_path: rendered.primary_artifact_path,
            manifest_path,
            manifest,
        }),
    })
}

/// Runs one patch operation of `job` on the game folder. It needs no database, so callers
/// read the job and release the database before the file work.
pub fn run_static_patch_artifact_operation_for_job(
    job: TranslationJob,
    current_report: &TranslationReadinessReport,
    operation: TranslationJobStaticPatchOperation,
    options: &TranslationJobStaticPatchOperationOptions,
) -> Result<TranslationJobStaticPatchOperationResult, TranslationJobError> {
    let artifact_root =
        validate_static_artifact_output_root(&options.artifact_root, current_report)?;
    let game_root = validate_static_patch_game_root(&options.game_root, current_report)?;
    let target_language = validate_static_target_language(&options.target_language)?;
    let game_executable_path = options
        .game_executable_path
        .as_deref()
        .map(normalize_absolute_path)
        .transpose()?;

    if job.profile_id != current_report.game_identity.profile_id {
        return Err(TranslationJobError::InvalidInput);
    }
    // Verify and Remove act on a patch that is already in the game folder, so
    // a job that later turned stale must still be able to check or undo it.
    let requires_ready_job = matches!(
        operation,
        TranslationJobStaticPatchOperation::DryRun | TranslationJobStaticPatchOperation::Apply
    );
    if requires_ready_job && !is_resumable_state(job.job_state) {
        return Ok(static_patch_operation_result(
            job,
            operation,
            TranslationJobStaticPatchOperationStatus::Blocked,
            vec![static_patch_blocker(
                "job_state_not_resumable",
                "Translation job state is not resumable for Slice 10 patch operation.",
            )],
            Vec::new(),
            Vec::new(),
            None,
        ));
    }
    if requires_ready_job && !is_translatable_state(job.job_state) {
        return Ok(static_patch_operation_result(
            job,
            operation,
            TranslationJobStaticPatchOperationStatus::Blocked,
            vec![static_patch_blocker(
                "job_state_not_translatable",
                "Translation job state is not ready for Slice 10 patch operation.",
            )],
            Vec::new(),
            Vec::new(),
            None,
        ));
    }

    let manifest_path = safe_join_output_path(&artifact_root, STATIC_ARTIFACT_MANIFEST_FILENAME)?;
    let manifest = read_static_artifact_manifest(&manifest_path)?;
    let (planned_files, mut blockers) = static_patch_operation_files(
        &manifest,
        &job,
        current_report,
        &artifact_root,
        &game_root,
        &target_language,
    )?;
    let planned_paths = planned_files
        .iter()
        .map(|file| file.planned_path(static_patch_action_for_operation(operation)))
        .collect::<Vec<_>>();
    if !blockers.is_empty() {
        return Ok(static_patch_operation_result(
            job,
            operation,
            TranslationJobStaticPatchOperationStatus::Blocked,
            blockers,
            planned_paths,
            Vec::new(),
            Some(manifest),
        ));
    }
    let existing_marker = static_patch_game_marker_preflight(&game_root, &mut blockers)?;
    // Applying over another job's patch would back up patched files as if they
    // were the originals, and Remove could then never restore the real originals.
    // Removing this job's files would overwrite the other job's record.
    if operation != TranslationJobStaticPatchOperation::Verify
        && existing_marker.as_ref().is_some_and(|marker| {
            marker.job_id != job.job_id && static_patch_marker_holds_applied_patch(marker)
        })
    {
        blockers.push(static_patch_blocker(
            "existing_patch_from_other_job",
            "Another Kotone translation patch is still applied to this game folder. Remove it before applying a different patch.",
        ));
    }
    let marker_context = StaticPatchGameMarkerContext {
        game_root: &game_root,
        job: &job,
        manifest: &manifest,
        executable_path: game_executable_path,
        executable_sha256: current_report.game_identity.executable_sha256.clone(),
        manifest_sha256: read_file_hash(&manifest_path)?
            .map(|(sha256, _)| sha256)
            .ok_or(TranslationJobError::InvalidInput)?,
        backup_paths: planned_files
            .iter()
            .flat_map(StaticPatchOperationFile::backup_paths_to_record)
            .collect(),
    };
    let source_state_blockers =
        static_patch_source_state_blockers(&manifest, current_report, &game_root, &planned_files)?;

    let mut hashes_checked = Vec::new();
    match operation {
        TranslationJobStaticPatchOperation::DryRun => {
            blockers.extend(check_staged_artifact_hashes(
                &planned_files,
                &mut hashes_checked,
            )?);
            blockers.extend(check_destination_conflicts(
                &planned_files,
                &mut hashes_checked,
            )?);
            blockers.extend(source_state_blockers);
            let status = if blockers.is_empty() {
                TranslationJobStaticPatchOperationStatus::Ready
            } else {
                TranslationJobStaticPatchOperationStatus::Blocked
            };
            Ok(static_patch_operation_result(
                job,
                operation,
                status,
                blockers,
                planned_paths,
                hashes_checked,
                Some(manifest),
            ))
        }
        TranslationJobStaticPatchOperation::Apply => {
            blockers.extend(check_staged_artifact_hashes(
                &planned_files,
                &mut hashes_checked,
            )?);
            blockers.extend(check_destination_conflicts(
                &planned_files,
                &mut hashes_checked,
            )?);
            blockers.extend(source_state_blockers);
            if blockers.is_empty() {
                let (status, game_marker) = apply_static_patch_with_marker(
                    &planned_files,
                    &marker_context,
                    existing_marker,
                    &mut blockers,
                );
                let mut result = static_patch_operation_result(
                    job,
                    operation,
                    status,
                    blockers,
                    planned_paths,
                    hashes_checked,
                    Some(manifest),
                );
                result.game_marker = game_marker;
                Ok(result)
            } else {
                Ok(static_patch_operation_result(
                    job,
                    operation,
                    TranslationJobStaticPatchOperationStatus::Blocked,
                    blockers,
                    planned_paths,
                    hashes_checked,
                    Some(manifest),
                ))
            }
        }
        TranslationJobStaticPatchOperation::Verify => {
            blockers.extend(verify_static_patch_destinations(
                &planned_files,
                &mut hashes_checked,
            )?);
            blockers.extend(source_state_blockers);
            let status = if blockers.is_empty() {
                TranslationJobStaticPatchOperationStatus::Verified
            } else {
                TranslationJobStaticPatchOperationStatus::Blocked
            };
            let game_marker = if status == TranslationJobStaticPatchOperationStatus::Verified {
                write_static_patch_game_marker(
                    &game_root,
                    marker_context.marker(status),
                    &mut blockers,
                )
            } else {
                // Only blockers found in the game folder downgrade the marker; the
                // manifest early return describes Kotone's own records.
                existing_marker
                    .filter(|marker| {
                        marker.job_id == job.job_id
                            && matches!(
                                marker.operation_status,
                                TranslationJobStaticPatchOperationStatus::Applied
                                    | TranslationJobStaticPatchOperationStatus::Verified
                            )
                    })
                    .and_then(|mut marker| {
                        marker.operation_status = status;
                        marker.updated_at_unix_secs = unix_timestamp_secs();
                        write_static_patch_game_marker(&game_root, marker, &mut blockers)
                    })
            };
            let mut result = static_patch_operation_result(
                job,
                operation,
                status,
                blockers,
                planned_paths,
                hashes_checked,
                Some(manifest),
            );
            result.game_marker = game_marker;
            Ok(result)
        }
        TranslationJobStaticPatchOperation::Remove => {
            // A game that changed around the patch, for example by an update, can still have
            // the patch taken out, so the source state does not matter here.
            let patch_in_game = planned_files_hold_patch(&planned_files, &mut hashes_checked)?;
            // With every file already original, only this job's record of an applied
            // patch makes Remove meaningful: it finishes an earlier Remove.
            let marker_records_this_patch = existing_marker.as_ref().is_some_and(|marker| {
                marker.job_id == job.job_id && static_patch_marker_holds_applied_patch(marker)
            });
            if !patch_in_game && !marker_records_this_patch {
                blockers.push(static_patch_blocker(
                    "patch_not_applied",
                    "No file of this Kotone patch is in the game folder.",
                ));
            }
            let (status, game_marker) = if blockers.is_empty() {
                remove_static_patch_with_marker(
                    &game_root,
                    &planned_files,
                    marker_context.marker(TranslationJobStaticPatchOperationStatus::Removed),
                    &mut blockers,
                )
            } else {
                (TranslationJobStaticPatchOperationStatus::Blocked, None)
            };
            let mut result = static_patch_operation_result(
                job,
                operation,
                status,
                blockers,
                planned_paths,
                hashes_checked,
                Some(manifest),
            );
            result.game_marker = game_marker;
            Ok(result)
        }
    }
}

/// Takes the patch `marker` records out of the game folder. Everything it needs is in that
/// folder, so it works for a patch Kotone has no other record of.
pub fn remove_static_patch_recorded_by(
    game_root: &Path,
    marker: &TranslationJobStaticPatchGameMarker,
) -> Result<TranslationJobStaticPatchRemoval, TranslationJobError> {
    let game_root = normalize_absolute_path(game_root)?;
    let files = planned_files_from_marker(&game_root, marker)?;
    let mut blockers = Vec::new();
    let removed_marker = TranslationJobStaticPatchGameMarker {
        operation_status: TranslationJobStaticPatchOperationStatus::Removed,
        updated_at_unix_secs: unix_timestamp_secs(),
        ..marker.clone()
    };
    let (status, _) =
        remove_static_patch_with_marker(&game_root, &files, removed_marker, &mut blockers);
    Ok(TranslationJobStaticPatchRemoval { status, blockers })
}

/// True while a file of the patch `marker` records is still in the game folder, whole or cut
/// short. A game whose files were all replaced since, by an update or a reinstall, holds none.
pub(crate) fn static_patch_marker_files_remain(
    game_root: &Path,
    marker: &TranslationJobStaticPatchGameMarker,
) -> Result<bool, TranslationJobError> {
    let game_root = normalize_absolute_path(game_root)?;
    planned_files_hold_patch(
        &planned_files_from_marker(&game_root, marker)?,
        &mut Vec::new(),
    )
}

/// True when `job` was made from the source files the game will have once the patch `marker`
/// records is taken out.
pub(crate) fn job_fits_game_without_patch(
    job: &TranslationJob,
    marker: &TranslationJobStaticPatchGameMarker,
    current_report: &TranslationReadinessReport,
) -> Result<bool, TranslationJobError> {
    let game_root = normalize_absolute_path(Path::new(&current_report.installation_path))?;
    let mut sources = source_fingerprints_from_report(current_report)
        .into_iter()
        .map(|fingerprint| (fingerprint.relative_path.clone(), fingerprint))
        .collect::<BTreeMap<_, _>>();
    for file in planned_files_from_marker(&game_root, marker)? {
        let restored = matches!(
            file.content()?,
            GameFileContent::Patched | GameFileContent::CutShort | GameFileContent::Missing
        );
        if let (true, Some(sha256), Some(byte_len)) =
            (restored, file.original_sha256, file.original_byte_len)
        {
            sources.insert(
                file.relative_path.clone(),
                TranslationJobSourceFingerprint {
                    relative_path: file.relative_path,
                    sha256,
                    byte_len,
                },
            );
        }
    }
    Ok(
        source_fingerprint_signature(&sources.into_values().collect::<Vec<_>>())
            == source_fingerprint_signature(&job.source_fingerprints),
    )
}

fn planned_files_from_marker(
    game_root: &Path,
    marker: &TranslationJobStaticPatchGameMarker,
) -> Result<Vec<StaticPatchOperationFile>, TranslationJobError> {
    marker
        .generated_files
        .iter()
        .map(|generated_file| {
            let relative_path = validate_relative_path(Path::new(&generated_file.relative_path))?;
            let original = marker
                .source_fingerprints
                .iter()
                .find(|fingerprint| fingerprint.relative_path == relative_path);
            let backup_paths = match original {
                Some(_) => {
                    let in_game = static_patch_game_backup_path(game_root, &relative_path)?;
                    let elsewhere = marker
                        .backup_paths
                        .iter()
                        .filter(|path| path.ends_with(&relative_path) && **path != in_game)
                        .cloned();
                    std::iter::once(in_game.clone()).chain(elsewhere).collect()
                }
                None => Vec::new(),
            };
            Ok(StaticPatchOperationFile {
                artifact_path: marker
                    .backup_paths
                    .iter()
                    .find_map(|path| staged_copy_beside_backup(path, &relative_path))
                    .unwrap_or_default(),
                destination_path: safe_join_output_path(game_root, &relative_path)?,
                expected_sha256: generated_file.sha256.clone(),
                byte_len: generated_file.byte_len,
                original_sha256: original.map(|fingerprint| fingerprint.sha256.clone()),
                original_byte_len: original.map(|fingerprint| fingerprint.byte_len),
                backup_paths,
                relative_path,
            })
        })
        .collect()
}

/// The staged translation of a file whose backup an earlier Kotone version kept beside it. Those
/// versions did not write game files in one step, and only the staged copy tells a file whose
/// writing was cut off from one the game changed.
fn staged_copy_beside_backup(backup_path: &Path, relative_path: &str) -> Option<PathBuf> {
    let backup_dir = backup_path
        .ancestors()
        .nth(relative_path.split('/').count())?;
    (backup_path.ends_with(relative_path) && backup_dir.ends_with(STATIC_ARTIFACT_BACKUP_DIR))
        .then(|| backup_dir.parent().map(|root| root.join(relative_path)))?
}

/// Result of taking a patch out of the game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationJobStaticPatchRemoval {
    pub status: TranslationJobStaticPatchOperationStatus,
    pub blockers: Vec<TranslationJobBlocker>,
}

pub fn translation_result_from_model_output(
    unit: &TranslationJobFrozenUnit,
    translated_output: String,
    provider_trace_id: Option<String>,
) -> TranslationJobUnitTranslationResult {
    let validation_frozen_unit = frozen_unit_for_validation(unit);
    if validation_frozen_unit.frozen_text != unit.frozen_text
        || validation_frozen_unit.token_shape_hash != unit.token_shape_hash
    {
        return TranslationJobUnitTranslationResult {
            unit_id: unit.unit_id.clone(),
            state: TranslationUnitTranslationState::FrozenSnapshotInvalid,
            provider_trace_id: None,
            accepted_text: None,
            validation: None,
            failure: Some(TranslationJobProviderFailure {
                code: "frozen_unit_snapshot_changed".to_string(),
                message: "Persisted frozen unit no longer matches token validation output."
                    .to_string(),
            }),
            repair_attempt_count: 0,
            attempts: Vec::new(),
            model_id: None,
            prompt_version: None,
        };
    }

    let validation =
        token_validation::validate_translation_output(&validation_frozen_unit, &translated_output);
    let state = if validation.usable_for_patch_build {
        TranslationUnitTranslationState::Accepted
    } else {
        TranslationUnitTranslationState::NeedsRepair
    };

    TranslationJobUnitTranslationResult {
        unit_id: unit.unit_id.clone(),
        state,
        provider_trace_id: provider_trace_id.clone(),
        accepted_text: validation.unfrozen_text.clone(),
        validation: Some(validation.clone()),
        failure: None,
        repair_attempt_count: 0,
        attempts: vec![translation_attempt(
            1,
            state,
            provider_trace_id,
            Some(validation),
            None,
        )],
        model_id: None,
        prompt_version: None,
    }
}

/// A translation written with the unit's original markup (for example a user
/// correction), frozen with the unit's placeholder tokens like model output.
pub fn freeze_text_with_unit_tokens(unit: &TranslationJobFrozenUnit, text: &str) -> String {
    token_validation::freeze_text_with_token_map(text, &frozen_unit_for_validation(unit).token_map)
}

pub fn translation_result_from_provider_failure(
    unit: &TranslationJobFrozenUnit,
    code: impl Into<String>,
    message: impl Into<String>,
) -> TranslationJobUnitTranslationResult {
    let failure = TranslationJobProviderFailure {
        code: code.into(),
        message: message.into(),
    };
    TranslationJobUnitTranslationResult {
        unit_id: unit.unit_id.clone(),
        state: TranslationUnitTranslationState::ProviderFailed,
        provider_trace_id: None,
        accepted_text: None,
        validation: None,
        failure: Some(failure.clone()),
        repair_attempt_count: 0,
        attempts: vec![translation_attempt(
            1,
            TranslationUnitTranslationState::ProviderFailed,
            None,
            None,
            Some(failure),
        )],
        model_id: None,
        prompt_version: None,
    }
}

fn translation_attempt(
    attempt_number: usize,
    state: TranslationUnitTranslationState,
    provider_trace_id: Option<String>,
    validation: Option<token_validation::TranslationOutputValidationResult>,
    failure: Option<TranslationJobProviderFailure>,
) -> TranslationJobUnitAttemptResult {
    TranslationJobUnitAttemptResult {
        attempt_number,
        state,
        provider_trace_id,
        validation,
        failure,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StaticArtifactUnit {
    unit_id: String,
    source_file: String,
    line_number: usize,
    original_text: String,
    translated_text: String,
}

fn accepted_static_artifact_units(
    job: &TranslationJob,
    unit_results: &[TranslationJobUnitTranslationResult],
) -> Result<Vec<StaticArtifactUnit>, TranslationJobError> {
    if job.frozen_units.is_empty() || unit_results.is_empty() {
        return Err(TranslationJobError::InvalidInput);
    }

    let job_unit_ids = job.unit_ids.iter().cloned().collect::<BTreeSet<_>>();
    let mut results_by_unit = BTreeMap::new();
    for result in unit_results {
        if !job_unit_ids.contains(&result.unit_id) {
            return Err(TranslationJobError::InvalidInput);
        }
        if results_by_unit
            .insert(result.unit_id.clone(), result)
            .is_some()
        {
            return Err(TranslationJobError::InvalidInput);
        }
    }

    let mut artifact_units = Vec::with_capacity(job.frozen_units.len());
    for frozen_unit in &job.frozen_units {
        let Some(result) = results_by_unit.get(&frozen_unit.unit_id) else {
            continue;
        };
        // Frozen by the placeholder rules of an earlier version: its saved result no longer
        // fits, so the game keeps its own text for this line.
        if frozen_unit_for_validation(frozen_unit).frozen_text != frozen_unit.frozen_text {
            continue;
        }
        if !matches!(
            result.state,
            TranslationUnitTranslationState::Accepted
                | TranslationUnitTranslationState::RepairedAccepted
        ) {
            return Err(TranslationJobError::InvalidInput);
        }

        let validation = result
            .validation
            .as_ref()
            .ok_or(TranslationJobError::InvalidInput)?;
        let accepted_text = result
            .accepted_text
            .as_deref()
            .ok_or(TranslationJobError::InvalidInput)?;
        let revalidation = token_validation::validate_translation_output(
            &frozen_unit_for_validation(frozen_unit),
            &validation.translated_output,
        );
        if !revalidation.usable_for_patch_build
            || revalidation.unit_id != frozen_unit.unit_id
            || revalidation.unfrozen_text.as_deref() != Some(accepted_text)
        {
            return Err(TranslationJobError::InvalidInput);
        }

        artifact_units.push(StaticArtifactUnit {
            unit_id: frozen_unit.unit_id.clone(),
            source_file: frozen_unit.source_file.clone(),
            line_number: frozen_unit.line_number,
            original_text: frozen_unit.original_text.clone(),
            translated_text: accepted_text.to_string(),
        });
    }

    if artifact_units.is_empty() {
        return Err(TranslationJobError::InvalidInput);
    }

    Ok(artifact_units)
}

fn render_renpy_static_artifact(job: &TranslationJob, units: &[StaticArtifactUnit]) -> String {
    let mut output = String::new();
    output.push_str("# Generated by Kotone static artifact builder.\n");
    output.push_str("# Do not edit in-place; rebuild from the Kotone manifest.\n");
    output.push_str(&format!("# job_id: {}\n\n", job.job_id));
    output.push_str("translate th strings:\n");
    for unit in units {
        output.push_str(&format!(
            "    # unit_id={} source={} line={}\n",
            unit.unit_id,
            escape_renpy_comment(&unit.source_file),
            unit.line_number
        ));
        output.push_str(&format!(
            "    old \"{}\"\n",
            escape_renpy_string(&unit.original_text)
        ));
        output.push_str(&format!(
            "    new \"{}\"\n",
            escape_renpy_string(&unit.translated_text)
        ));
    }
    output
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StaticArtifactLayout {
    RenpyTranslationTree,
    RpgMakerMvJsonReplacement,
    TyranoScriptScenarioPatch,
}

#[derive(Debug, Clone)]
struct RenderedStaticArtifactFiles {
    primary_artifact_path: PathBuf,
    generated_files: Vec<TranslationJobGeneratedArtifactFile>,
}

fn render_static_artifact_files(
    job: &TranslationJob,
    current_report: &TranslationReadinessReport,
    accepted_units: &[StaticArtifactUnit],
    output_root: &Path,
    target_language: &str,
    requested_artifact_relative_path: Option<&Path>,
) -> Result<RenderedStaticArtifactFiles, TranslationJobError> {
    match static_artifact_layout(current_report)? {
        StaticArtifactLayout::RenpyTranslationTree => render_renpy_static_artifact_file(
            job,
            accepted_units,
            output_root,
            target_language,
            requested_artifact_relative_path,
        ),
        StaticArtifactLayout::RpgMakerMvJsonReplacement => {
            if requested_artifact_relative_path.is_some() {
                return Err(TranslationJobError::InvalidInput);
            }
            render_rpg_maker_static_artifact_files(current_report, accepted_units, output_root)
        }
        StaticArtifactLayout::TyranoScriptScenarioPatch => {
            if requested_artifact_relative_path.is_some() {
                return Err(TranslationJobError::InvalidInput);
            }
            render_tyrano_script_static_artifact_files(current_report, accepted_units, output_root)
        }
    }
}

fn render_renpy_static_artifact_file(
    job: &TranslationJob,
    accepted_units: &[StaticArtifactUnit],
    output_root: &Path,
    target_language: &str,
    requested_artifact_relative_path: Option<&Path>,
) -> Result<RenderedStaticArtifactFiles, TranslationJobError> {
    let default_relative_path;
    let artifact_relative_source = if let Some(path) = requested_artifact_relative_path {
        path
    } else {
        default_relative_path = default_static_artifact_relative_path(&job.job_id, target_language);
        default_relative_path.as_path()
    };
    let artifact_relative_path =
        validate_renpy_static_artifact_relative_path(artifact_relative_source, target_language)?;
    let artifact_content = render_renpy_static_artifact(job, accepted_units);
    let artifact_hash = sha256_bytes(artifact_content.as_bytes());
    let artifact_path = safe_join_output_path(output_root, &artifact_relative_path)?;
    write_staging_file(&artifact_path, artifact_content.as_bytes())?;
    Ok(RenderedStaticArtifactFiles {
        primary_artifact_path: artifact_path,
        generated_files: vec![TranslationJobGeneratedArtifactFile {
            relative_path: artifact_relative_path,
            sha256: artifact_hash,
            byte_len: artifact_content.len() as u64,
            kotone_owned: true,
        }],
    })
}

fn render_rpg_maker_static_artifact_files(
    current_report: &TranslationReadinessReport,
    accepted_units: &[StaticArtifactUnit],
    output_root: &Path,
) -> Result<RenderedStaticArtifactFiles, TranslationJobError> {
    let installation_root = normalize_absolute_path(Path::new(&current_report.installation_path))?;
    let mut units_by_source: BTreeMap<String, Vec<StaticArtifactUnit>> = BTreeMap::new();
    for unit in accepted_units {
        if !is_rpg_maker_data_source_path(&unit.source_file) {
            return Err(TranslationJobError::InvalidInput);
        }
        units_by_source
            .entry(unit.source_file.clone())
            .or_default()
            .push(unit.clone());
    }

    let mut primary_artifact_path = None;
    let mut generated_files = Vec::new();
    for (relative_path, units) in units_by_source {
        if !report_has_source_fingerprint(current_report, &relative_path) {
            return Err(TranslationJobError::InvalidInput);
        }
        let source_path = safe_join_output_path(&installation_root, &relative_path)?;
        let source_content = fs::read_to_string(&source_path).map_err(map_fs_error)?;
        let patched = patch_rpg_maker_json_document(&source_content, &units)?;
        let artifact_path = safe_join_output_path(output_root, &relative_path)?;
        write_staging_file(&artifact_path, &patched)?;
        let generated_file = TranslationJobGeneratedArtifactFile {
            relative_path,
            sha256: sha256_bytes(&patched),
            byte_len: patched.len() as u64,
            kotone_owned: true,
        };
        if primary_artifact_path.is_none() {
            primary_artifact_path = Some(artifact_path);
        }
        generated_files.push(generated_file);
    }

    let primary_artifact_path = primary_artifact_path.ok_or(TranslationJobError::InvalidInput)?;
    Ok(RenderedStaticArtifactFiles {
        primary_artifact_path,
        generated_files,
    })
}

fn patch_rpg_maker_json_document(
    source_content: &str,
    units: &[StaticArtifactUnit],
) -> Result<Vec<u8>, TranslationJobError> {
    let had_utf8_bom = source_content.starts_with('\u{feff}');
    let mut value: Value = serde_json::from_str(strip_utf8_bom(source_content))
        .map_err(|err| TranslationJobError::Serialization(err.to_string()))?;
    let mut units_by_sequence = units
        .iter()
        .map(|unit| (unit.line_number, unit))
        .collect::<BTreeMap<_, _>>();
    let mut sequence = 0usize;
    patch_rpg_maker_json_value(&mut value, &mut sequence, &mut units_by_sequence)?;
    if !units_by_sequence.is_empty() {
        return Err(TranslationJobError::InvalidInput);
    }
    let bytes = serde_json::to_vec(&value)
        .map_err(|err| TranslationJobError::Serialization(err.to_string()))?;
    if had_utf8_bom {
        let mut prefixed = Vec::with_capacity(3 + bytes.len());
        prefixed.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        prefixed.extend_from_slice(&bytes);
        Ok(prefixed)
    } else {
        Ok(bytes)
    }
}

fn render_tyrano_script_static_artifact_files(
    current_report: &TranslationReadinessReport,
    accepted_units: &[StaticArtifactUnit],
    output_root: &Path,
) -> Result<RenderedStaticArtifactFiles, TranslationJobError> {
    let installation_root = normalize_absolute_path(Path::new(&current_report.installation_path))?;
    let mut units_by_source: BTreeMap<String, Vec<StaticArtifactUnit>> = BTreeMap::new();
    for unit in accepted_units {
        if !is_tyrano_script_scenario_source_path(&unit.source_file) {
            return Err(TranslationJobError::InvalidInput);
        }
        units_by_source
            .entry(unit.source_file.clone())
            .or_default()
            .push(unit.clone());
    }

    let mut primary_artifact_path = None;
    let mut generated_files = Vec::new();
    for (relative_path, units) in units_by_source {
        if !report_has_source_fingerprint(current_report, &relative_path) {
            return Err(TranslationJobError::InvalidInput);
        }
        let source_path = safe_join_output_path(&installation_root, &relative_path)?;
        let source_content = fs::read_to_string(&source_path).map_err(map_fs_error)?;
        let patched = patch_tyrano_script_document(&source_content, &units)?;
        let artifact_path = safe_join_output_path(output_root, &relative_path)?;
        write_staging_file(&artifact_path, &patched)?;
        let generated_file = TranslationJobGeneratedArtifactFile {
            relative_path,
            sha256: sha256_bytes(&patched),
            byte_len: patched.len() as u64,
            kotone_owned: true,
        };
        if primary_artifact_path.is_none() {
            primary_artifact_path = Some(artifact_path);
        }
        generated_files.push(generated_file);
    }

    let primary_artifact_path = primary_artifact_path.ok_or(TranslationJobError::InvalidInput)?;
    Ok(RenderedStaticArtifactFiles {
        primary_artifact_path,
        generated_files,
    })
}

fn patch_tyrano_script_document(
    source_content: &str,
    units: &[StaticArtifactUnit],
) -> Result<Vec<u8>, TranslationJobError> {
    let had_utf8_bom = source_content.starts_with('\u{feff}');
    let source_body = strip_utf8_bom(source_content);
    // Earlier versions also planned lines of script and markup blocks; those stay as they are.
    let text_lines = translation_project::tyrano_script_text_lines(source_content);
    let mut units_by_line = BTreeMap::new();
    for unit in units
        .iter()
        .filter(|unit| text_lines.contains(&unit.line_number))
    {
        if units_by_line.insert(unit.line_number, unit).is_some() {
            return Err(TranslationJobError::InvalidInput);
        }
    }

    let mut patched = String::new();
    if had_utf8_bom {
        patched.push('\u{feff}');
    }
    for (index, segment) in source_body.split_inclusive('\n').enumerate() {
        let line_number = index + 1;
        let (line_body, line_ending) = split_line_ending(segment);
        if let Some(unit) = units_by_line.remove(&line_number) {
            let line_body =
                replace_trimmed_line_text(line_body, &unit.original_text, &unit.translated_text)
                    .ok_or(TranslationJobError::InvalidInput)?;
            patched.push_str(&line_body);
        } else {
            patched.push_str(line_body);
        }
        patched.push_str(line_ending);
    }

    if !units_by_line.is_empty() {
        return Err(TranslationJobError::InvalidInput);
    }
    Ok(patched.into_bytes())
}

fn split_line_ending(segment: &str) -> (&str, &str) {
    if let Some(body) = segment.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = segment.strip_suffix('\n') {
        (body, "\n")
    } else {
        (segment, "")
    }
}

fn replace_trimmed_line_text(
    line: &str,
    expected_text: &str,
    replacement_text: &str,
) -> Option<String> {
    let start = line.find(|ch: char| !ch.is_whitespace())?;
    let end = line.trim_end().len();
    if line.get(start..end)? != expected_text {
        return None;
    }
    let mut patched = String::with_capacity(line.len() + replacement_text.len());
    patched.push_str(&line[..start]);
    patched.push_str(replacement_text);
    patched.push_str(&line[end..]);
    Some(patched)
}

fn strip_utf8_bom(content: &str) -> &str {
    content.strip_prefix('\u{feff}').unwrap_or(content)
}

fn patch_rpg_maker_json_value<'a>(
    value: &mut Value,
    sequence: &mut usize,
    units_by_sequence: &mut BTreeMap<usize, &'a StaticArtifactUnit>,
) -> Result<(), TranslationJobError> {
    match value {
        Value::Array(values) => {
            for item in values {
                patch_rpg_maker_json_value(item, sequence, units_by_sequence)?;
            }
        }
        Value::Object(map) => {
            patch_rpg_maker_command(map, sequence, units_by_sequence)?;
            for item in map.values_mut() {
                patch_rpg_maker_json_value(item, sequence, units_by_sequence)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn patch_rpg_maker_command<'a>(
    map: &mut serde_json::Map<String, Value>,
    sequence: &mut usize,
    units_by_sequence: &mut BTreeMap<usize, &'a StaticArtifactUnit>,
) -> Result<(), TranslationJobError> {
    let Some(code) = map.get("code").and_then(Value::as_i64) else {
        return Ok(());
    };
    match code {
        101 => patch_rpg_maker_parameter_text(
            map,
            sequence,
            units_by_sequence,
            RPG_MAKER_SPEAKER_NAME_PARAMETER,
        ),
        401 | 405 => patch_rpg_maker_parameter_text(map, sequence, units_by_sequence, 0),
        102 => patch_rpg_maker_choice_texts(map, sequence, units_by_sequence),
        _ => Ok(()),
    }
}

fn patch_rpg_maker_parameter_text<'a>(
    map: &mut serde_json::Map<String, Value>,
    sequence: &mut usize,
    units_by_sequence: &mut BTreeMap<usize, &'a StaticArtifactUnit>,
    index: usize,
) -> Result<(), TranslationJobError> {
    let Some(parameters) = map.get_mut("parameters").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let Some(Value::String(text)) = parameters.get_mut(index) else {
        return Ok(());
    };
    patch_rpg_maker_text_slot(text, sequence, units_by_sequence)
}

fn patch_rpg_maker_choice_texts<'a>(
    map: &mut serde_json::Map<String, Value>,
    sequence: &mut usize,
    units_by_sequence: &mut BTreeMap<usize, &'a StaticArtifactUnit>,
) -> Result<(), TranslationJobError> {
    let Some(parameters) = map.get_mut("parameters").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    let Some(Value::Array(choices)) = parameters.first_mut() else {
        return Ok(());
    };
    for choice in choices {
        if let Value::String(text) = choice {
            patch_rpg_maker_text_slot(text, sequence, units_by_sequence)?;
        }
    }
    Ok(())
}

fn patch_rpg_maker_text_slot<'a>(
    text: &mut String,
    sequence: &mut usize,
    units_by_sequence: &mut BTreeMap<usize, &'a StaticArtifactUnit>,
) -> Result<(), TranslationJobError> {
    let normalized = text.trim();
    if normalized.is_empty() || normalized.len() > 8 * 1024 {
        return Ok(());
    }
    *sequence += 1;
    if let Some(unit) = units_by_sequence.remove(sequence) {
        if unit.original_text != normalized {
            return Err(TranslationJobError::InvalidInput);
        }
        *text = unit.translated_text.clone();
    }
    Ok(())
}

fn static_artifact_layout(
    current_report: &TranslationReadinessReport,
) -> Result<StaticArtifactLayout, TranslationJobError> {
    match current_report.source_layout.state {
        SourceLayoutState::RenpyPlainSource | SourceLayoutState::RenpySourceWithArchive => {
            Ok(StaticArtifactLayout::RenpyTranslationTree)
        }
        SourceLayoutState::RpgMakerMvJsonSource => {
            Ok(StaticArtifactLayout::RpgMakerMvJsonReplacement)
        }
        SourceLayoutState::TyranoScriptScenarioSource => {
            Ok(StaticArtifactLayout::TyranoScriptScenarioPatch)
        }
        _ => Err(TranslationJobError::InvalidInput),
    }
}

fn default_static_artifact_relative_path(job_id: &str, target_language: &str) -> PathBuf {
    PathBuf::from("game")
        .join("tl")
        .join(target_language)
        .join(format!("kotone_static_patch_{job_id}.rpy"))
}

fn validate_static_artifact_output_root(
    output_root: &Path,
    current_report: &TranslationReadinessReport,
) -> Result<PathBuf, TranslationJobError> {
    if output_root.as_os_str().is_empty()
        || !output_root.is_absolute()
        || has_parent_component(output_root)
    {
        return Err(TranslationJobError::InvalidInput);
    }

    let output_root = normalize_absolute_path(output_root)?;
    let installation_path = Path::new(&current_report.installation_path);
    if installation_path.is_absolute() && !has_parent_component(installation_path) {
        let installation_root = normalize_absolute_path(installation_path)?;
        let production_game_root = installation_root.join("game");
        if same_path_key(&output_root, &installation_root)
            || path_is_same_or_child(&output_root, &production_game_root)
        {
            return Err(TranslationJobError::InvalidInput);
        }
    }

    Ok(output_root)
}

fn validate_static_target_language(target_language: &str) -> Result<String, TranslationJobError> {
    let value = target_language.trim();
    if value.is_empty()
        || value.len() > 32
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        return Err(TranslationJobError::InvalidInput);
    }
    Ok(value.to_string())
}

fn validate_renpy_static_artifact_relative_path(
    path: &Path,
    target_language: &str,
) -> Result<String, TranslationJobError> {
    let relative_path = validate_relative_path(path)?;
    let parts = relative_path.split('/').collect::<Vec<_>>();
    if parts.len() < 4
        || parts[0] != "game"
        || parts[1] != "tl"
        || parts[2] != target_language
        || !parts.last().is_some_and(|name| name.ends_with(".rpy"))
    {
        return Err(TranslationJobError::InvalidInput);
    }
    Ok(relative_path)
}

fn report_has_source_fingerprint(report: &TranslationReadinessReport, relative_path: &str) -> bool {
    report
        .source_fingerprints
        .iter()
        .any(|fingerprint| fingerprint.relative_path == relative_path)
}

fn validate_relative_path(path: &Path) -> Result<String, TranslationJobError> {
    if path.as_os_str().is_empty() || path.is_absolute() {
        return Err(TranslationJobError::InvalidInput);
    }

    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_string_lossy();
                if part.is_empty() {
                    return Err(TranslationJobError::InvalidInput);
                }
                parts.push(part.to_string());
            }
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => return Err(TranslationJobError::InvalidInput),
        }
    }

    if parts.is_empty() {
        return Err(TranslationJobError::InvalidInput);
    }
    Ok(parts.join("/"))
}

fn safe_join_output_path(
    output_root: &Path,
    relative_path: &str,
) -> Result<PathBuf, TranslationJobError> {
    let checked_relative = validate_relative_path(Path::new(relative_path))?;
    let mut joined = output_root.to_path_buf();
    for part in checked_relative.split('/') {
        joined.push(part);
    }
    Ok(joined)
}

#[derive(Debug, Clone)]
struct StaticPatchOperationFile {
    relative_path: String,
    artifact_path: PathBuf,
    destination_path: PathBuf,
    expected_sha256: String,
    byte_len: u64,
    original_sha256: Option<String>,
    original_byte_len: Option<u64>,
    /// Places a backup of the replaced original may be; Apply writes the first one. Empty for a
    /// file the patch adds to the game.
    backup_paths: Vec<PathBuf>,
}

/// What a file the patch writes holds now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GameFileContent {
    Patched,
    Original,
    /// The start of the translated or the original file, or only zeros: writing it was cut off
    /// by a crash or a power loss.
    CutShort,
    Missing,
    /// Anything else, such as a newer version of the file from a game update.
    Changed,
}

impl StaticPatchOperationFile {
    fn content(&self) -> Result<GameFileContent, TranslationJobError> {
        let bytes = match fs::read(&self.destination_path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(GameFileContent::Missing),
            Err(err) => return Err(map_fs_error(err)),
        };
        let (sha256, byte_len) = (sha256_bytes(&bytes), bytes.len() as u64);
        if sha256 == self.expected_sha256 && byte_len == self.byte_len {
            return Ok(GameFileContent::Patched);
        }
        if holds_original_bytes(self, &sha256, byte_len) {
            return Ok(GameFileContent::Original);
        }
        let starts = |whole: Option<Vec<u8>>| whole.is_some_and(|whole| whole.starts_with(&bytes));
        let cut_short = bytes.iter().all(|byte| *byte == 0)
            || starts(fs::read(&self.artifact_path).ok())
            || starts(self.original_bytes());
        Ok(if cut_short {
            GameFileContent::CutShort
        } else {
            GameFileContent::Changed
        })
    }

    /// Where Remove has to look for the original later: every backup there is now, which an
    /// earlier version may have put elsewhere, or else the place Apply writes it to.
    fn backup_paths_to_record(&self) -> Vec<PathBuf> {
        let existing = self
            .backup_paths
            .iter()
            .filter(|path| path.is_file())
            .cloned()
            .collect::<Vec<_>>();
        if existing.is_empty() {
            self.backup_paths.first().cloned().into_iter().collect()
        } else {
            existing
        }
    }

    /// The replaced original from the first backup that still matches its fingerprint.
    fn original_bytes(&self) -> Option<Vec<u8>> {
        self.backup_paths.iter().find_map(|path| {
            fs::read(path).ok().filter(|bytes| {
                holds_original_bytes(self, &sha256_bytes(bytes), bytes.len() as u64)
            })
        })
    }

    fn planned_path(
        &self,
        action: TranslationJobStaticPatchPathAction,
    ) -> TranslationJobStaticPatchPlannedPath {
        TranslationJobStaticPatchPlannedPath {
            relative_path: self.relative_path.clone(),
            artifact_path: Some(self.artifact_path.clone()),
            destination_path: self.destination_path.clone(),
            action,
        }
    }
}

fn static_patch_operation_result(
    job: TranslationJob,
    operation: TranslationJobStaticPatchOperation,
    status: TranslationJobStaticPatchOperationStatus,
    blockers: Vec<TranslationJobBlocker>,
    planned_paths: Vec<TranslationJobStaticPatchPlannedPath>,
    hashes_checked: Vec<TranslationJobStaticPatchHashCheck>,
    manifest: Option<TranslationJobStaticArtifactManifest>,
) -> TranslationJobStaticPatchOperationResult {
    TranslationJobStaticPatchOperationResult {
        job,
        operation,
        status,
        blockers,
        planned_paths,
        hashes_checked,
        manifest,
        game_marker: None,
    }
}

pub(crate) fn static_patch_blocker(code: &str, reason: &str) -> TranslationJobBlocker {
    TranslationJobBlocker {
        code: code.to_string(),
        reason: reason.to_string(),
    }
}

pub fn static_patch_game_marker_path(game_root: &Path) -> PathBuf {
    game_root
        .join(STATIC_GAME_MARKER_DIR)
        .join(STATIC_GAME_MARKER_FILENAME)
}

fn static_patch_game_backup_path(
    game_root: &Path,
    relative_path: &str,
) -> Result<PathBuf, TranslationJobError> {
    safe_join_output_path(
        &game_root
            .join(STATIC_GAME_MARKER_DIR)
            .join(STATIC_GAME_BACKUP_DIR),
        relative_path,
    )
}

pub fn read_static_patch_game_marker(
    game_root: &Path,
) -> Result<Option<TranslationJobStaticPatchGameMarker>, TranslationJobError> {
    let marker_path = static_patch_game_marker_path(game_root);
    let content = match fs::read(marker_path) {
        Ok(content) => content,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(map_fs_error(err)),
    };
    let marker = serde_json::from_slice::<TranslationJobStaticPatchGameMarker>(&content)
        .map_err(|err| TranslationJobError::Serialization(err.to_string()))?;
    if marker.ownership_marker != STATIC_GAME_MARKER_OWNER_MARKER
        || marker.ownership_version != STATIC_GAME_MARKER_OWNER_VERSION
    {
        return Err(TranslationJobError::InvalidInput);
    }
    Ok(Some(marker))
}

/// True while the game files may hold patched content that Remove must restore. Only a
/// failed Verify of this marker's applied patch records Blocked, so its files may be patched.
pub(crate) fn static_patch_marker_holds_applied_patch(
    marker: &TranslationJobStaticPatchGameMarker,
) -> bool {
    matches!(
        marker.operation_status,
        TranslationJobStaticPatchOperationStatus::Applied
            | TranslationJobStaticPatchOperationStatus::Verified
            | TranslationJobStaticPatchOperationStatus::Blocked
    )
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn temp_file_path_for_atomic_write(path: &Path) -> Result<PathBuf, TranslationJobError> {
    let parent = path.parent().ok_or(TranslationJobError::InvalidInput)?;
    let file_name = path
        .file_name()
        .ok_or(TranslationJobError::InvalidInput)?
        .to_string_lossy();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    Ok(parent.join(format!(".{file_name}.tmp-{}-{nanos}", std::process::id())))
}

fn write_pretty_json_atomic<T: Serialize + ?Sized>(
    path: &Path,
    value: &T,
) -> Result<(), TranslationJobError> {
    write_file_atomic(path, format!("{}\n", to_pretty_json(value)?).as_bytes())
}

/// Writes `content` beside `path` and moves it into place once it is on disk, so a crash leaves
/// either the earlier file or the whole new one.
fn write_file_atomic(path: &Path, content: &[u8]) -> Result<(), TranslationJobError> {
    let parent = path.parent().ok_or(TranslationJobError::InvalidInput)?;
    fs::create_dir_all(parent).map_err(map_fs_error)?;
    let temp_path = temp_file_path_for_atomic_write(path)?;

    let mut temp = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp_path)
        .map_err(map_fs_error)?;
    let written = temp.write_all(content).and_then(|()| temp.sync_all());
    drop(temp);
    if let Err(err) = written.and_then(|()| rename_over(&temp_path, path)) {
        let _ = fs::remove_file(&temp_path);
        return Err(map_fs_error(err));
    }
    Ok(())
}

/// Renames again after a short pause while it is refused, because a virus scanner briefly
/// holds new and changed files open.
fn rename_over(from: &Path, to: &Path) -> std::io::Result<()> {
    for pause_ms in RENAME_RETRY_PAUSES_MS {
        match fs::rename(from, to) {
            Err(err) if err.kind() == ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(pause_ms));
            }
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// Everything a game-folder marker needs, computed before any game file is mutated.
struct StaticPatchGameMarkerContext<'a> {
    game_root: &'a Path,
    job: &'a TranslationJob,
    manifest: &'a TranslationJobStaticArtifactManifest,
    executable_path: Option<PathBuf>,
    executable_sha256: Option<String>,
    manifest_sha256: String,
    backup_paths: Vec<PathBuf>,
}

impl StaticPatchGameMarkerContext<'_> {
    fn marker(
        &self,
        status: TranslationJobStaticPatchOperationStatus,
    ) -> TranslationJobStaticPatchGameMarker {
        TranslationJobStaticPatchGameMarker {
            ownership_marker: STATIC_GAME_MARKER_OWNER_MARKER.to_string(),
            ownership_version: STATIC_GAME_MARKER_OWNER_VERSION.to_string(),
            kotone_version: env!("CARGO_PKG_VERSION").to_string(),
            profile_id: self.job.profile_id.clone(),
            job_id: self.job.job_id.clone(),
            target_language: self.manifest.target_language.clone(),
            operation_status: status,
            artifact_id: self.manifest.artifact_id.clone(),
            readiness_report_fingerprint: self.manifest.readiness_report_fingerprint.clone(),
            source_fingerprints: self.manifest.source_fingerprints.clone(),
            game_root: self.game_root.to_path_buf(),
            executable_path: self.executable_path.clone(),
            executable_sha256: self.executable_sha256.clone(),
            manifest_sha256: self.manifest_sha256.clone(),
            generated_file_count: self.manifest.generated_files.len(),
            generated_files: self.manifest.generated_files.clone(),
            backup_paths: self.backup_paths.clone(),
            updated_at_unix_secs: unix_timestamp_secs(),
        }
    }
}

/// Blocks before any mutation when the marker location is unusable or holds a
/// marker Kotone cannot own, and returns the current Kotone-owned marker if any.
fn static_patch_game_marker_preflight(
    game_root: &Path,
    blockers: &mut Vec<TranslationJobBlocker>,
) -> Result<Option<TranslationJobStaticPatchGameMarker>, TranslationJobError> {
    let marker_dir = game_root.join(STATIC_GAME_MARKER_DIR);
    let marker_path = static_patch_game_marker_path(game_root);
    for (path, expect_dir) in [(&marker_dir, true), (&marker_path, false)] {
        match fs::symlink_metadata(path) {
            Ok(metadata) if expect_dir && !metadata.is_dir() => {
                blockers.push(static_patch_blocker(
                    "game_marker_path_blocked",
                    "The game-folder .kotone entry exists but is not a directory.",
                ));
                return Ok(None);
            }
            Ok(metadata) if !expect_dir && !metadata.is_file() => {
                blockers.push(static_patch_blocker(
                    "game_marker_path_blocked",
                    "The game-folder Kotone marker path exists but is not a regular file.",
                ));
                return Ok(None);
            }
            Ok(_) => {}
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(map_fs_error(err)),
        }
    }
    match read_static_patch_game_marker(game_root) {
        Ok(marker) => Ok(marker),
        Err(TranslationJobError::InvalidInput | TranslationJobError::Serialization(_)) => {
            blockers.push(static_patch_blocker(
                "game_marker_ownership_invalid",
                "The game-folder marker file is not a readable Kotone marker; Kotone will not overwrite it.",
            ));
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

/// Writes the marker and reports a failure as a blocker, so a file operation that already
/// finished is not hidden behind an error.
fn write_static_patch_game_marker(
    game_root: &Path,
    marker: TranslationJobStaticPatchGameMarker,
    blockers: &mut Vec<TranslationJobBlocker>,
) -> Option<TranslationJobStaticPatchGameMarker> {
    match write_pretty_json_atomic(&static_patch_game_marker_path(game_root), &marker) {
        Ok(()) => Some(marker),
        Err(err) => {
            blockers.push(static_patch_blocker(
                GAME_MARKER_WRITE_FAILED_BLOCKER,
                &format!(
                    "The game-folder Kotone marker could not be written: {}",
                    err.to_client_message()
                ),
            ));
            None
        }
    }
}

pub fn static_patch_game_marker_file_blockers(
    game_root: &Path,
    marker: &TranslationJobStaticPatchGameMarker,
) -> Result<Vec<TranslationJobBlocker>, TranslationJobError> {
    let mut blockers = Vec::new();
    for generated_file in &marker.generated_files {
        let relative_path = match validate_relative_path(Path::new(&generated_file.relative_path)) {
            Ok(relative_path) if relative_path == generated_file.relative_path => relative_path,
            _ => {
                blockers.push(static_patch_blocker(
                    "marker_generated_path_invalid",
                    "The game-folder Kotone marker lists a patched path that is not a safe normalized relative path.",
                ));
                continue;
            }
        };
        let destination_path = safe_join_output_path(game_root, &relative_path)?;
        match read_file_hash(&destination_path)? {
            None => blockers.push(static_patch_blocker(
                "patched_file_missing",
                "A patched game file recorded by the Kotone marker is missing.",
            )),
            Some((sha256, byte_len))
                if sha256 != generated_file.sha256 || byte_len != generated_file.byte_len =>
            {
                blockers.push(static_patch_blocker(
                    "patched_file_changed",
                    "A patched game file no longer matches the Kotone marker.",
                ))
            }
            Some(_) => {}
        }
    }
    Ok(blockers)
}

fn static_patch_action_for_operation(
    operation: TranslationJobStaticPatchOperation,
) -> TranslationJobStaticPatchPathAction {
    match operation {
        TranslationJobStaticPatchOperation::DryRun | TranslationJobStaticPatchOperation::Apply => {
            TranslationJobStaticPatchPathAction::Write
        }
        TranslationJobStaticPatchOperation::Verify => TranslationJobStaticPatchPathAction::Verify,
        TranslationJobStaticPatchOperation::Remove => TranslationJobStaticPatchPathAction::Delete,
    }
}

fn validate_static_patch_game_root(
    game_root: &Path,
    current_report: &TranslationReadinessReport,
) -> Result<PathBuf, TranslationJobError> {
    if game_root.as_os_str().is_empty()
        || !game_root.is_absolute()
        || has_parent_component(game_root)
    {
        return Err(TranslationJobError::InvalidInput);
    }

    let game_root = normalize_absolute_path(game_root)?;
    let installation_path = Path::new(&current_report.installation_path);
    if !installation_path.is_absolute() || has_parent_component(installation_path) {
        return Err(TranslationJobError::InvalidInput);
    }
    let installation_root = normalize_absolute_path(installation_path)?;
    if !same_path_key(&game_root, &installation_root) {
        return Err(TranslationJobError::InvalidInput);
    }
    Ok(game_root)
}

pub fn read_static_artifact_manifest(
    manifest_path: &Path,
) -> Result<TranslationJobStaticArtifactManifest, TranslationJobError> {
    let manifest_json = fs::read_to_string(manifest_path).map_err(map_fs_error)?;
    serde_json::from_str(&manifest_json)
        .map_err(|err| TranslationJobError::Serialization(err.to_string()))
}

/// Manifest-level checks shared by patch operations and the artifact status command.
fn static_artifact_manifest_blockers(
    manifest: &TranslationJobStaticArtifactManifest,
    job: &TranslationJob,
    target_language: &str,
) -> Vec<TranslationJobBlocker> {
    let mut blockers = Vec::new();
    if !static_artifact_manifest_is_kotone_owned(manifest) {
        blockers.push(static_patch_blocker(
            "manifest_ownership_invalid",
            "Static artifact manifest is not owned by this Kotone artifact builder.",
        ));
    }
    if manifest.job_id != job.job_id || manifest.profile_id != job.profile_id {
        blockers.push(static_patch_blocker(
            "manifest_job_mismatch",
            "Static artifact manifest does not match the requested translation job.",
        ));
    }
    match validate_static_target_language(&manifest.target_language) {
        Ok(manifest_target_language) if manifest_target_language == target_language => {}
        Ok(_) => blockers.push(static_patch_blocker(
            "manifest_target_language_mismatch",
            "Static artifact manifest target language does not match the requested patch target language.",
        )),
        Err(_) => blockers.push(static_patch_blocker(
            "manifest_target_language_invalid",
            "Static artifact manifest target language is not valid.",
        )),
    }
    if manifest.readiness_report_fingerprint != job.readiness_report_fingerprint {
        blockers.push(static_patch_blocker(
            "manifest_readiness_mismatch",
            "Static artifact manifest readiness fingerprint does not match the requested job.",
        ));
    }

    if source_fingerprint_signature(&manifest.source_fingerprints)
        != source_fingerprint_signature(&job.source_fingerprints)
    {
        blockers.push(static_patch_blocker(
            "manifest_source_fingerprint_mismatch",
            "Static artifact manifest source fingerprints do not match the requested job.",
        ));
    }
    if manifest.generated_files.is_empty() {
        blockers.push(static_patch_blocker(
            "manifest_generated_files_missing",
            "Static artifact manifest does not list generated files.",
        ));
    }
    blockers
}

struct StaticArtifactGeneratedPath<'a> {
    relative_path: String,
    generated_file: &'a TranslationJobGeneratedArtifactFile,
    source_fingerprint: Option<&'a TranslationJobSourceFingerprint>,
    /// The patched copy of a tracked source file (RPG Maker JSON or TyranoScript scenario),
    /// written over the original after the original is backed up.
    is_replacement: bool,
}

/// Returns the generated files that pass the root-independent checks, recording a
/// blocker for every invalid or duplicate entry.
fn validated_static_artifact_generated_paths<'a>(
    manifest: &'a TranslationJobStaticArtifactManifest,
    blockers: &mut Vec<TranslationJobBlocker>,
) -> Vec<StaticArtifactGeneratedPath<'a>> {
    let mut seen_paths = BTreeSet::new();
    let mut paths = Vec::new();
    for generated_file in &manifest.generated_files {
        match validate_static_artifact_generated_path(generated_file, manifest) {
            Ok(path) if seen_paths.insert(path.relative_path.clone()) => paths.push(path),
            Ok(_) => blockers.push(static_patch_blocker(
                "manifest_generated_path_duplicate",
                "Static artifact manifest lists the same generated path more than once.",
            )),
            Err(blocker) => blockers.push(blocker),
        }
    }
    paths
}

fn static_patch_operation_files(
    manifest: &TranslationJobStaticArtifactManifest,
    job: &TranslationJob,
    current_report: &TranslationReadinessReport,
    artifact_root: &Path,
    game_root: &Path,
    target_language: &str,
) -> Result<(Vec<StaticPatchOperationFile>, Vec<TranslationJobBlocker>), TranslationJobError> {
    let mut blockers = static_artifact_manifest_blockers(manifest, job, target_language);
    if manifest.profile_id != current_report.game_identity.profile_id {
        blockers.push(static_patch_blocker(
            "manifest_profile_mismatch",
            "Static artifact manifest does not match the current game profile.",
        ));
    }

    let mut files = Vec::new();
    for path in validated_static_artifact_generated_paths(manifest, &mut blockers) {
        match static_patch_operation_file(path, artifact_root, game_root) {
            Ok(file) => files.push(file),
            Err(blocker) => blockers.push(blocker),
        }
    }
    Ok((files, blockers))
}

/// Artifact readiness for the status command: the same manifest and generated-file
/// checks as a patch operation plus the staged-file hash checks, without a game root.
pub fn static_artifact_status_blockers(
    artifact_root: &Path,
    manifest: &TranslationJobStaticArtifactManifest,
    job: &TranslationJob,
    target_language: &str,
) -> Result<Vec<TranslationJobBlocker>, TranslationJobError> {
    let mut blockers = static_artifact_manifest_blockers(manifest, job, target_language);
    for path in validated_static_artifact_generated_paths(manifest, &mut blockers) {
        let artifact_path = safe_join_output_path(artifact_root, &path.relative_path)?;
        staged_artifact_file_blockers(
            &artifact_path,
            &path.generated_file.sha256,
            path.generated_file.byte_len,
            &mut blockers,
        )?;
    }
    Ok(blockers)
}

fn validate_static_artifact_generated_path<'a>(
    generated_file: &'a TranslationJobGeneratedArtifactFile,
    manifest: &'a TranslationJobStaticArtifactManifest,
) -> Result<StaticArtifactGeneratedPath<'a>, TranslationJobBlocker> {
    if !generated_file.kotone_owned {
        return Err(static_patch_blocker(
            "manifest_generated_file_not_owned",
            "Static artifact manifest includes a generated file that is not marked as Kotone-owned.",
        ));
    }
    let relative_path = validate_relative_path(Path::new(&generated_file.relative_path)).map_err(
        |_| {
            static_patch_blocker(
                "manifest_generated_path_invalid",
                "Static artifact manifest contains a generated path that is not safe relative output.",
            )
        },
    )?;
    if relative_path != generated_file.relative_path {
        return Err(static_patch_blocker(
            "manifest_generated_path_invalid",
            "Static artifact manifest generated path is not normalized.",
        ));
    }
    let source_fingerprint = manifest
        .source_fingerprints
        .iter()
        .find(|fingerprint| fingerprint.relative_path == relative_path);
    let is_renpy_generated = validate_renpy_static_artifact_relative_path(
        Path::new(&relative_path),
        &manifest.target_language,
    )
    .is_ok();
    let is_replacement = source_fingerprint.is_some()
        && (is_rpg_maker_data_source_path(&relative_path)
            || is_tyrano_script_scenario_source_path(&relative_path));
    if !is_renpy_generated && !is_replacement {
        return Err(static_patch_blocker(
            "manifest_generated_path_invalid",
            "Static artifact manifest generated path is neither an owned Ren'Py translation file nor a tracked RPG Maker JSON or TyranoScript scenario source.",
        ));
    }
    if !is_sha256_hex(&generated_file.sha256) {
        return Err(static_patch_blocker(
            "manifest_generated_hash_invalid",
            "Static artifact manifest generated hash is not a SHA-256 hex digest.",
        ));
    }
    Ok(StaticArtifactGeneratedPath {
        relative_path,
        generated_file,
        source_fingerprint,
        is_replacement,
    })
}

fn static_patch_operation_file(
    path: StaticArtifactGeneratedPath<'_>,
    artifact_root: &Path,
    game_root: &Path,
) -> Result<StaticPatchOperationFile, TranslationJobBlocker> {
    let StaticArtifactGeneratedPath {
        relative_path,
        generated_file,
        source_fingerprint,
        is_replacement,
    } = path;
    let artifact_path = safe_join_output_path(artifact_root, &relative_path).map_err(|_| {
        static_patch_blocker(
            "manifest_generated_path_invalid",
            "Static artifact manifest generated path cannot be resolved under artifact root.",
        )
    })?;
    let destination_path = safe_join_output_path(game_root, &relative_path).map_err(|_| {
        static_patch_blocker(
            "manifest_generated_path_invalid",
            "Static artifact manifest generated path cannot be resolved under game root.",
        )
    })?;

    let backup_paths = if is_replacement {
        [
            static_patch_game_backup_path(game_root, &relative_path),
            safe_join_output_path(
                artifact_root,
                &format!("{STATIC_ARTIFACT_BACKUP_DIR}/{relative_path}"),
            ),
        ]
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| {
            static_patch_blocker(
                "manifest_generated_path_invalid",
                "Static artifact backup path cannot be resolved.",
            )
        })?
    } else {
        Vec::new()
    };

    Ok(StaticPatchOperationFile {
        backup_paths,
        original_sha256: source_fingerprint.map(|fingerprint| fingerprint.sha256.clone()),
        original_byte_len: source_fingerprint.map(|fingerprint| fingerprint.byte_len),
        relative_path,
        artifact_path,
        destination_path,
        expected_sha256: generated_file.sha256.clone(),
        byte_len: generated_file.byte_len,
    })
}

fn static_patch_source_state_blockers(
    manifest: &TranslationJobStaticArtifactManifest,
    current_report: &TranslationReadinessReport,
    game_root: &Path,
    planned_files: &[StaticPatchOperationFile],
) -> Result<Vec<TranslationJobBlocker>, TranslationJobError> {
    let generated_by_path = manifest
        .generated_files
        .iter()
        .map(|file| (file.relative_path.as_str(), file))
        .collect::<BTreeMap<_, _>>();
    let original_by_path = manifest
        .source_fingerprints
        .iter()
        .map(|fingerprint| (fingerprint.relative_path.as_str(), fingerprint))
        .collect::<BTreeMap<_, _>>();
    let current_by_path = current_report
        .source_fingerprints
        .iter()
        .map(|fingerprint| (fingerprint.relative_path.as_str(), fingerprint))
        .collect::<BTreeMap<_, _>>();

    let mut cut_short_paths = BTreeSet::new();
    for file in planned_files {
        if is_recoverable_cut_short_file(file)? {
            cut_short_paths.insert(file.relative_path.as_str());
        }
    }

    let mut blockers = Vec::new();
    for (relative_path, original) in &original_by_path {
        if cut_short_paths.contains(relative_path) {
            continue;
        }
        let Some(current) = current_by_path.get(relative_path) else {
            blockers.push(static_patch_blocker(
                "source_fingerprint_changed",
                "A source document tracked by the static artifact manifest is no longer present.",
            ));
            continue;
        };
        let matches_original =
            current.sha256 == original.sha256 && current.byte_len == original.byte_len;
        let matches_generated = generated_by_path
            .get(relative_path)
            .is_some_and(|generated| {
                current.sha256 == generated.sha256 && current.byte_len == generated.byte_len
            });
        if !matches_original && !matches_generated {
            blockers.push(static_patch_blocker(
                "source_fingerprint_changed",
                "A source document changed outside the current Kotone static artifact.",
            ));
        }
    }

    for relative_path in current_by_path.keys() {
        if !original_by_path.contains_key(relative_path) {
            blockers.push(static_patch_blocker(
                "source_fingerprint_changed",
                "The current source document set has changed since the static artifact was built.",
            ));
        }
    }
    if !static_patch_conflict_holds_only_planned_files(current_report, game_root, planned_files)? {
        blockers.push(static_patch_blocker(
            "readiness_report_changed",
            "A non-Kotone translation/mod tree appeared after the static artifact was built.",
        ));
    }

    Ok(blockers)
}

/// The scanner reports Kotone's own applied Ren'Py file as an existing target
/// translation tree, so a conflict only counts when its paths hold any other file. The
/// `.rpyc` Ren'Py compiles from that file when the game runs belongs to it.
fn static_patch_conflict_holds_only_planned_files(
    current_report: &TranslationReadinessReport,
    game_root: &Path,
    planned_files: &[StaticPatchOperationFile],
) -> Result<bool, TranslationJobError> {
    let conflict = &current_report.existing_non_kotone_mod_conflict_state;
    if conflict.state == NonKotoneModConflictState::NotDetected {
        return Ok(true);
    }
    let planned_keys = planned_files
        .iter()
        .flat_map(|file| {
            std::iter::once(file.destination_path.clone())
                .chain(renpy_compiled_script_path(&file.destination_path))
        })
        .map(|path| comparable_path_key(&path))
        .collect::<BTreeSet<_>>();
    let mut pending = conflict
        .evidence
        .iter()
        .map(|relative_path| safe_join_output_path(game_root, relative_path))
        .collect::<Result<Vec<_>, _>>()?;
    while let Some(path) = pending.pop() {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
            Err(err) => return Err(map_fs_error(err)),
        };
        if metadata.is_dir() {
            for entry in fs::read_dir(&path).map_err(map_fs_error)? {
                pending.push(entry.map_err(map_fs_error)?.path());
            }
        } else if !metadata.is_file() || !planned_keys.contains(&comparable_path_key(&path)) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}
fn read_file_hash(path: &Path) -> Result<Option<(String, u64)>, TranslationJobError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some((sha256_bytes(&bytes), bytes.len() as u64))),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(map_fs_error(err)),
    }
}

fn static_patch_hash_check(
    relative_path: &str,
    target: TranslationJobStaticPatchHashTarget,
    expected_sha256: &str,
    actual_sha256: Option<String>,
) -> TranslationJobStaticPatchHashCheck {
    let matched = actual_sha256.as_deref() == Some(expected_sha256);
    TranslationJobStaticPatchHashCheck {
        relative_path: relative_path.to_string(),
        target,
        expected_sha256: expected_sha256.to_string(),
        actual_sha256,
        matched,
    }
}

fn check_staged_artifact_hashes(
    files: &[StaticPatchOperationFile],
    hashes_checked: &mut Vec<TranslationJobStaticPatchHashCheck>,
) -> Result<Vec<TranslationJobBlocker>, TranslationJobError> {
    let mut blockers = Vec::new();
    for file in files {
        let actual_sha256 = staged_artifact_file_blockers(
            &file.artifact_path,
            &file.expected_sha256,
            file.byte_len,
            &mut blockers,
        )?;
        hashes_checked.push(static_patch_hash_check(
            &file.relative_path,
            TranslationJobStaticPatchHashTarget::StagedArtifact,
            &file.expected_sha256,
            actual_sha256,
        ));
    }
    Ok(blockers)
}

/// Checks one staged artifact file against its manifest entry and returns its actual hash.
fn staged_artifact_file_blockers(
    artifact_path: &Path,
    expected_sha256: &str,
    expected_byte_len: u64,
    blockers: &mut Vec<TranslationJobBlocker>,
) -> Result<Option<String>, TranslationJobError> {
    let Some((actual_sha256, byte_len)) = read_file_hash(artifact_path)? else {
        blockers.push(static_patch_blocker(
            "artifact_missing",
            "Staged artifact listed by the manifest is missing.",
        ));
        return Ok(None);
    };
    if actual_sha256 != expected_sha256 {
        blockers.push(static_patch_blocker(
            "artifact_hash_mismatch",
            "Staged artifact hash does not match the manifest.",
        ));
    }
    if byte_len != expected_byte_len {
        blockers.push(static_patch_blocker(
            "artifact_byte_len_mismatch",
            "Staged artifact byte length does not match the manifest.",
        ));
    }
    Ok(Some(actual_sha256))
}

/// A replaced game file whose last write was cut off and whose original is backed up: Apply
/// writes it again and Remove puts the original back.
fn is_recoverable_cut_short_file(
    file: &StaticPatchOperationFile,
) -> Result<bool, TranslationJobError> {
    Ok(file.content()? == GameFileContent::CutShort && file.original_bytes().is_some())
}

fn check_destination_conflicts(
    files: &[StaticPatchOperationFile],
    hashes_checked: &mut Vec<TranslationJobStaticPatchHashCheck>,
) -> Result<Vec<TranslationJobBlocker>, TranslationJobError> {
    let mut blockers = Vec::new();
    for file in files {
        if is_recoverable_cut_short_file(file)? {
            continue;
        }
        match read_file_hash(&file.destination_path)? {
            Some((actual_sha256, byte_len)) => {
                let generated_matches = actual_sha256 == file.expected_sha256
                    && byte_len == file.byte_len;
                let original_matches = file
                    .original_sha256
                    .as_ref()
                    .zip(file.original_byte_len)
                    .is_some_and(|(original_sha256, original_byte_len)| {
                        actual_sha256 == *original_sha256 && byte_len == original_byte_len
                    });
                let expected_for_check = if generated_matches || file.original_sha256.is_none() {
                    &file.expected_sha256
                } else {
                    file.original_sha256.as_ref().unwrap_or(&file.expected_sha256)
                };
                hashes_checked.push(static_patch_hash_check(
                    &file.relative_path,
                    TranslationJobStaticPatchHashTarget::Destination,
                    expected_for_check,
                    Some(actual_sha256.clone()),
                ));
                if !generated_matches && !original_matches {
                    blockers.push(static_patch_blocker(
                        "destination_conflict_unowned",
                        "Destination already contains a non-Kotone, stale, or non-original file.",
                    ));
                }
            }
            None if file.original_sha256.is_some() => blockers.push(static_patch_blocker(
                "destination_original_missing",
                "The original game file to replace is missing; replacement cannot be applied safely.",
            )),
            None => {}
        }
    }
    Ok(blockers)
}

fn verify_static_patch_destinations(
    files: &[StaticPatchOperationFile],
    hashes_checked: &mut Vec<TranslationJobStaticPatchHashCheck>,
) -> Result<Vec<TranslationJobBlocker>, TranslationJobError> {
    let mut blockers = Vec::new();
    for file in files {
        match read_file_hash(&file.destination_path)? {
            Some((actual_sha256, byte_len)) => {
                hashes_checked.push(static_patch_hash_check(
                    &file.relative_path,
                    TranslationJobStaticPatchHashTarget::Destination,
                    &file.expected_sha256,
                    Some(actual_sha256.clone()),
                ));
                if actual_sha256 != file.expected_sha256 {
                    blockers.push(static_patch_blocker(
                        "destination_hash_mismatch",
                        "Destination Kotone artifact hash does not match the manifest.",
                    ));
                }
                if byte_len != file.byte_len {
                    blockers.push(static_patch_blocker(
                        "destination_byte_len_mismatch",
                        "Destination Kotone artifact byte length does not match the manifest.",
                    ));
                }
            }
            None => {
                hashes_checked.push(static_patch_hash_check(
                    &file.relative_path,
                    TranslationJobStaticPatchHashTarget::Destination,
                    &file.expected_sha256,
                    None,
                ));
                blockers.push(static_patch_blocker(
                    "destination_missing",
                    "Destination Kotone artifact file is missing.",
                ));
            }
        }
    }
    Ok(blockers)
}

/// Apply could not write the patch. `restored` is false when some game file it changed
/// could not be put back.
struct StaticPatchApplyFailure {
    error: TranslationJobError,
    restored: bool,
}

/// One planned file Apply could not write; `changed` is true once the game file itself
/// may have been modified.
struct StaticPatchFileWriteFailure {
    error: TranslationJobError,
    changed: bool,
}

impl StaticPatchFileWriteFailure {
    fn before_change(error: TranslationJobError) -> Self {
        Self {
            error,
            changed: false,
        }
    }

    fn after_change(error: TranslationJobError) -> Self {
        Self {
            error,
            changed: true,
        }
    }
}

/// Writes every planned file. When one cannot be written, the game files this call
/// changed are put back (new files deleted, replaced files restored from their
/// backups), so a failed Apply leaves the game folder as it was before the call.
fn apply_static_patch_files(
    game_root: &Path,
    files: &[StaticPatchOperationFile],
) -> Result<(), StaticPatchApplyFailure> {
    let mut changed_files = Vec::new();
    for file in files {
        let written = if file.original_sha256.is_some() {
            apply_static_patch_replacement_file(file)
        } else {
            apply_static_patch_new_file(file)
        };
        match written {
            Ok(true) => changed_files.push(file),
            Ok(false) => {}
            Err(failure) => {
                if failure.changed {
                    changed_files.push(file);
                } else if file.original_sha256.is_none() {
                    remove_empty_parent_dirs(game_root, &file.destination_path);
                }
                // Every changed file is undone, even after one cannot be.
                let mut restored = true;
                for file in changed_files.iter().rev() {
                    restored &= undo_static_patch_file(game_root, file).is_ok();
                }
                return Err(StaticPatchApplyFailure {
                    error: failure.error,
                    restored,
                });
            }
        }
    }
    Ok(())
}

/// Records the patch as applied before the first game file changes, so a run that stops at
/// any point leaves a marker that keeps a new translation from scanning patched files and
/// lets Apply or Remove finish the job. When that marker cannot be written, nothing changes.
fn apply_static_patch_with_marker(
    planned_files: &[StaticPatchOperationFile],
    marker_context: &StaticPatchGameMarkerContext<'_>,
    previous_marker: Option<TranslationJobStaticPatchGameMarker>,
    blockers: &mut Vec<TranslationJobBlocker>,
) -> (
    TranslationJobStaticPatchOperationStatus,
    Option<TranslationJobStaticPatchGameMarker>,
) {
    let game_root = marker_context.game_root;
    let Some(applied_marker) = write_static_patch_game_marker(
        game_root,
        marker_context.marker(TranslationJobStaticPatchOperationStatus::Applied),
        blockers,
    ) else {
        return (TranslationJobStaticPatchOperationStatus::Blocked, None);
    };
    match apply_static_patch_files(game_root, planned_files) {
        Ok(()) => (
            TranslationJobStaticPatchOperationStatus::Applied,
            Some(applied_marker),
        ),
        Err(failure) => (
            TranslationJobStaticPatchOperationStatus::Blocked,
            record_static_patch_apply_failure(
                &failure,
                game_root,
                applied_marker,
                previous_marker,
                blockers,
            ),
        ),
    }
}

/// Reports a failed Apply as a blocker. When every changed file was put back, the marker
/// that was there before Apply is restored. Otherwise patched files may remain, so the
/// marker keeps recording the patch as applied.
fn record_static_patch_apply_failure(
    failure: &StaticPatchApplyFailure,
    game_root: &Path,
    applied_marker: TranslationJobStaticPatchGameMarker,
    previous_marker: Option<TranslationJobStaticPatchGameMarker>,
    blockers: &mut Vec<TranslationJobBlocker>,
) -> Option<TranslationJobStaticPatchGameMarker> {
    if failure.restored {
        blockers.push(static_patch_blocker(
            APPLY_FAILED_RESTORED_BLOCKER,
            &format!(
                "Writing the patch failed, so every game file it changed was put back: {}",
                failure.error.to_client_message()
            ),
        ));
        return restore_previous_game_marker(game_root, previous_marker, blockers);
    }
    blockers.push(static_patch_blocker(
        APPLY_FAILED_NOT_RESTORED_BLOCKER,
        &format!(
            "Writing the patch failed and some changed game files could not be put back: {}",
            failure.error.to_client_message()
        ),
    ));
    Some(applied_marker)
}

/// Puts back the marker that was in the game folder before Apply recorded its patch, or
/// deletes Apply's marker when there was none.
fn restore_previous_game_marker(
    game_root: &Path,
    previous_marker: Option<TranslationJobStaticPatchGameMarker>,
    blockers: &mut Vec<TranslationJobBlocker>,
) -> Option<TranslationJobStaticPatchGameMarker> {
    if let Some(marker) = previous_marker {
        return write_static_patch_game_marker(game_root, marker, blockers);
    }
    let marker_path = static_patch_game_marker_path(game_root);
    match remove_file_if_present(&marker_path) {
        Ok(()) => {
            // Cleanup only: fs::remove_dir never deletes a folder that still has content.
            if let Some(marker_dir) = marker_path.parent() {
                let _ = fs::remove_dir(marker_dir);
            }
        }
        Err(err) => blockers.push(static_patch_blocker(
            GAME_MARKER_WRITE_FAILED_BLOCKER,
            &format!(
                "The game-folder Kotone marker could not be removed: {}",
                err.to_client_message()
            ),
        )),
    }
    None
}

/// True when a replaced game file holds its original bytes.
fn holds_original_bytes(file: &StaticPatchOperationFile, sha256: &str, byte_len: u64) -> bool {
    file.original_sha256.as_deref() == Some(sha256) && file.original_byte_len == Some(byte_len)
}

fn remove_file_if_present(path: &Path) -> Result<(), TranslationJobError> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(map_fs_error(err)),
        _ => Ok(()),
    }
}

/// Puts back one game file a failed Apply changed.
fn undo_static_patch_file(
    game_root: &Path,
    file: &StaticPatchOperationFile,
) -> Result<(), TranslationJobError> {
    if file.original_sha256.is_some() {
        // A write that failed before it changed anything leaves the original in place.
        let original_in_place = read_file_hash(&file.destination_path)?
            .is_some_and(|(sha256, byte_len)| holds_original_bytes(file, &sha256, byte_len));
        if original_in_place {
            return Ok(());
        }
        return put_back_original_file(file);
    }
    remove_file_if_present(&file.destination_path)?;
    remove_empty_parent_dirs(game_root, &file.destination_path);
    Ok(())
}

/// Returns true when this call created the file.
fn apply_static_patch_new_file(
    file: &StaticPatchOperationFile,
) -> Result<bool, StaticPatchFileWriteFailure> {
    if read_file_hash(&file.destination_path)
        .map_err(StaticPatchFileWriteFailure::before_change)?
        .is_some()
    {
        return Ok(false);
    }
    let content = fs::read(&file.artifact_path)
        .map_err(|err| StaticPatchFileWriteFailure::before_change(map_fs_error(err)))?;
    if let Some(parent) = file.destination_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| StaticPatchFileWriteFailure::before_change(map_fs_error(err)))?;
    }
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file.destination_path)
    {
        Ok(mut destination) => {
            destination
                .write_all(&content)
                .map_err(|err| StaticPatchFileWriteFailure::after_change(map_fs_error(err)))?;
            Ok(true)
        }
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {
            let Some((actual_sha256, byte_len)) = read_file_hash(&file.destination_path)
                .map_err(StaticPatchFileWriteFailure::before_change)?
            else {
                return Err(StaticPatchFileWriteFailure::before_change(
                    TranslationJobError::InvalidInput,
                ));
            };
            if actual_sha256 != file.expected_sha256 || byte_len != file.byte_len {
                return Err(StaticPatchFileWriteFailure::before_change(
                    TranslationJobError::InvalidInput,
                ));
            }
            Ok(false)
        }
        Err(err) => Err(StaticPatchFileWriteFailure::before_change(map_fs_error(
            err,
        ))),
    }
}

/// Returns true when this call replaced the file. The original is on disk as a backup before the
/// game file changes, and the game file is replaced in one step.
fn apply_static_patch_replacement_file(
    file: &StaticPatchOperationFile,
) -> Result<bool, StaticPatchFileWriteFailure> {
    use StaticPatchFileWriteFailure as Failure;
    match file.content().map_err(Failure::before_change)? {
        GameFileContent::Patched => return Ok(false),
        GameFileContent::Original => {
            let original = fs::read(&file.destination_path)
                .map_err(|err| Failure::before_change(map_fs_error(err)))?;
            back_up_original_file(file, &original).map_err(Failure::before_change)?;
        }
        GameFileContent::CutShort if file.original_bytes().is_some() => {}
        GameFileContent::CutShort | GameFileContent::Missing | GameFileContent::Changed => {
            return Err(Failure::before_change(TranslationJobError::InvalidInput))
        }
    }
    let translated =
        fs::read(&file.artifact_path).map_err(|err| Failure::before_change(map_fs_error(err)))?;
    write_file_atomic(&file.destination_path, &translated).map_err(Failure::before_change)?;
    if file.content().map_err(Failure::after_change)? != GameFileContent::Patched {
        return Err(Failure::after_change(TranslationJobError::InvalidInput));
    }
    Ok(true)
}

/// A backup that does not hold the original any more is written again.
fn back_up_original_file(
    file: &StaticPatchOperationFile,
    original: &[u8],
) -> Result<(), TranslationJobError> {
    let backup_path = file
        .backup_paths
        .first()
        .ok_or(TranslationJobError::InvalidInput)?;
    let is_whole = || fs::read(backup_path).is_ok_and(|bytes| bytes == original);
    if !is_whole() {
        write_file_atomic(backup_path, original)?;
    }
    if is_whole() {
        Ok(())
    } else {
        Err(TranslationJobError::InvalidInput)
    }
}

/// Records the hash of every planned file and tells whether any of them still holds the patch.
fn planned_files_hold_patch(
    files: &[StaticPatchOperationFile],
    hashes_checked: &mut Vec<TranslationJobStaticPatchHashCheck>,
) -> Result<bool, TranslationJobError> {
    let mut patch_in_game = false;
    for file in files {
        let content = file.content()?;
        let expected_for_check = match &file.original_sha256 {
            Some(original_sha256) if content == GameFileContent::Original => original_sha256,
            _ => &file.expected_sha256,
        };
        hashes_checked.push(static_patch_hash_check(
            &file.relative_path,
            TranslationJobStaticPatchHashTarget::Destination,
            expected_for_check,
            read_file_hash(&file.destination_path)?.map(|(sha256, _)| sha256),
        ));
        // A file the patch added is Kotone's even after someone edited it; a replaced file that
        // changed is the game's again.
        patch_in_game |= match content {
            GameFileContent::Patched | GameFileContent::CutShort => true,
            GameFileContent::Changed => file.original_sha256.is_none(),
            GameFileContent::Original | GameFileContent::Missing => false,
        };
    }
    Ok(patch_in_game)
}

/// Puts every original file back, deletes every added file together with the `.rpyc` Ren'Py
/// compiled from it, and records the patch as removed. A replaced file that changed since, for
/// example in a game update, is left as it is. When something cannot be put back, the rest
/// still is, and the marker keeps recording the patch so Remove can finish later.
fn remove_static_patch_with_marker(
    game_root: &Path,
    files: &[StaticPatchOperationFile],
    removed_marker: TranslationJobStaticPatchGameMarker,
    blockers: &mut Vec<TranslationJobBlocker>,
) -> (
    TranslationJobStaticPatchOperationStatus,
    Option<TranslationJobStaticPatchGameMarker>,
) {
    let mut failures = Vec::new();
    let mut lost_originals = Vec::new();
    let mut edited_files = Vec::new();
    for file in files {
        match remove_static_patch_file(game_root, file) {
            Ok(FileRemoval::Done) => {}
            Ok(FileRemoval::OriginalLost) => lost_originals.push(file.relative_path.as_str()),
            Ok(FileRemoval::EditedAddedFile) => edited_files.push(file.relative_path.as_str()),
            Err(error) => failures.push(format!(
                "{}: {}",
                file.relative_path,
                error.to_client_message()
            )),
        }
    }
    if !edited_files.is_empty() {
        blockers.push(static_patch_blocker(
            "destination_hash_mismatch",
            &format!(
                "Translation files that Kotone added were edited and are kept: {}",
                edited_files.join(", ")
            ),
        ));
    }
    if !failures.is_empty() {
        blockers.push(static_patch_blocker(
            REMOVE_FAILED_PARTWAY_BLOCKER,
            &format!(
                "Removing the patch stopped partway; running Remove again finishes it: {}",
                failures.join("; ")
            ),
        ));
    }
    if !lost_originals.is_empty() {
        blockers.push(static_patch_blocker(
            REMOVE_BACKUP_MISSING_BLOCKER,
            &format!(
                "The saved original of these game files is missing or damaged: {}",
                lost_originals.join(", ")
            ),
        ));
    }
    if !blockers.is_empty() {
        return (TranslationJobStaticPatchOperationStatus::Blocked, None);
    }
    let game_marker = write_static_patch_game_marker(game_root, removed_marker, blockers);
    if game_marker.is_some() {
        // Every original is back in its place, so the copies are not needed any more.
        let _ = fs::remove_dir_all(
            game_root
                .join(STATIC_GAME_MARKER_DIR)
                .join(STATIC_GAME_BACKUP_DIR),
        );
    }
    (
        TranslationJobStaticPatchOperationStatus::Removed,
        game_marker,
    )
}

enum FileRemoval {
    /// The file holds its original, is gone, or was changed by the game and left alone.
    Done,
    OriginalLost,
    EditedAddedFile,
}

fn remove_static_patch_file(
    game_root: &Path,
    file: &StaticPatchOperationFile,
) -> Result<FileRemoval, TranslationJobError> {
    let content = file.content()?;
    if file.original_sha256.is_some() {
        return match content {
            GameFileContent::Original | GameFileContent::Changed => Ok(FileRemoval::Done),
            GameFileContent::Patched | GameFileContent::CutShort | GameFileContent::Missing => {
                if file.original_bytes().is_some() {
                    put_back_original_file(file).map(|()| FileRemoval::Done)
                } else {
                    Ok(FileRemoval::OriginalLost)
                }
            }
        };
    }
    if content == GameFileContent::Changed {
        return Ok(FileRemoval::EditedAddedFile);
    }
    remove_file_if_present(&file.destination_path)?;
    if let Some(compiled_path) = renpy_compiled_script_path(&file.destination_path) {
        remove_file_if_present(&compiled_path)?;
    }
    remove_empty_parent_dirs(game_root, &file.destination_path);
    Ok(FileRemoval::Done)
}

/// The `.rpyc` Ren'Py compiles beside a `.rpy` script the first time the game runs.
fn renpy_compiled_script_path(script_path: &Path) -> Option<PathBuf> {
    let file_name = script_path.file_name()?.to_str()?;
    let stem_len = file_name.len().checked_sub(RENPY_SCRIPT_EXTENSION.len())?;
    file_name
        .to_ascii_lowercase()
        .ends_with(RENPY_SCRIPT_EXTENSION)
        .then(|| {
            script_path.with_file_name(format!(
                "{}{RENPY_COMPILED_SCRIPT_EXTENSION}",
                &file_name[..stem_len]
            ))
        })
}

/// Undoes the directories Apply created for a new file so a later scan matches the
/// pre-apply report. fs::remove_dir never deletes content, so cleanup is best-effort
/// and stops at the first directory that is not empty or cannot be removed.
fn remove_empty_parent_dirs(game_root: &Path, path: &Path) {
    let mut current = path.parent();
    while let Some(dir) = current.filter(|dir| *dir != game_root && dir.starts_with(game_root)) {
        if fs::remove_dir(dir).is_err() {
            break;
        }
        current = dir.parent();
    }
}

/// Writes the backed-up original over the game file and checks that the game file is the
/// original again.
fn put_back_original_file(file: &StaticPatchOperationFile) -> Result<(), TranslationJobError> {
    let original = file
        .original_bytes()
        .ok_or(TranslationJobError::InvalidInput)?;
    write_file_atomic(&file.destination_path, &original)?;
    if file.content()? == GameFileContent::Original {
        Ok(())
    } else {
        Err(TranslationJobError::InvalidInput)
    }
}

fn normalize_absolute_path(path: &Path) -> Result<PathBuf, TranslationJobError> {
    if !path.is_absolute() || has_parent_component(path) {
        return Err(TranslationJobError::InvalidInput);
    }

    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::Normal(part) => normalized.push(part),
            Component::CurDir => {}
            Component::ParentDir => return Err(TranslationJobError::InvalidInput),
        }
    }
    Ok(normalized)
}

fn has_parent_component(path: &Path) -> bool {
    path.components()
        .any(|component| matches!(component, Component::ParentDir))
}

fn same_path_key(left: &Path, right: &Path) -> bool {
    comparable_path_key(left) == comparable_path_key(right)
}

fn path_is_same_or_child(child: &Path, parent: &Path) -> bool {
    let child_key = comparable_path_key(child);
    let parent_key = comparable_path_key(parent);
    child_key == parent_key || child_key.starts_with(&format!("{parent_key}/"))
}

pub(crate) fn comparable_path_key(path: &Path) -> String {
    let mut value = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if let Some(stripped) = value.strip_prefix("//?/") {
        value = stripped.to_string();
    }
    while value.ends_with('/') && value.len() > 1 {
        value.pop();
    }
    value
}

fn static_artifact_id(
    job: &TranslationJob,
    target_language: &str,
    generated_files: &[TranslationJobGeneratedArtifactFile],
) -> String {
    let mut parts = vec![
        job.job_id.as_str(),
        target_language,
        job.readiness_report_fingerprint.as_str(),
    ];
    let mut file_parts = generated_files
        .iter()
        .flat_map(|file| [file.relative_path.as_str(), file.sha256.as_str()])
        .collect::<Vec<_>>();
    parts.append(&mut file_parts);
    hash_to_id("artifact", &parts)
}

fn write_staging_file(path: &Path, content: &[u8]) -> Result<(), TranslationJobError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(map_fs_error)?;
    }
    fs::write(path, content).map_err(map_fs_error)
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn escape_renpy_string(value: &str) -> String {
    value
        .chars()
        .flat_map(|ch| match ch {
            '\\' => "\\\\".chars().collect::<Vec<_>>(),
            '"' => "\\\"".chars().collect::<Vec<_>>(),
            '\n' => "\\n".chars().collect::<Vec<_>>(),
            '\r' => "\\r".chars().collect::<Vec<_>>(),
            '\t' => "\\t".chars().collect::<Vec<_>>(),
            _ => vec![ch],
        })
        .collect()
}

fn escape_renpy_comment(value: &str) -> String {
    value.replace('\n', " ").replace('\r', " ")
}

fn frozen_unit_for_validation(
    unit: &TranslationJobFrozenUnit,
) -> token_validation::FrozenTranslationUnit {
    let draft = translation_project::TranslationUnitDraft {
        unit_id: unit.unit_id.clone(),
        kind: TranslationUnitKind::Narration,
        source_file: unit.source_file.clone(),
        line_number: unit.line_number,
        original_text: unit.original_text.clone(),
        speaker: None,
        source_fingerprint_sha256: unit.source_fingerprint_sha256.clone(),
    };
    token_validation::freeze_translation_unit(&draft)
}

fn validate_project_pair(
    report: &TranslationReadinessReport,
    draft: &TranslationProjectDraft,
) -> Result<(), TranslationJobError> {
    if draft.profile_id.trim().is_empty()
        || draft.draft_id.trim().is_empty()
        || report.game_identity.profile_id != draft.profile_id
        || report.installation_path != draft.installation_path
    {
        return Err(TranslationJobError::InvalidInput);
    }
    Ok(())
}

fn reject_duplicate_unit_ids(
    units: &[translation_project::TranslationUnitDraft],
) -> Result<(), TranslationJobError> {
    let mut seen = BTreeSet::new();
    for unit in units {
        if !seen.insert(unit.unit_id.as_str()) {
            return Err(TranslationJobError::DuplicateUnitId);
        }
    }
    Ok(())
}

fn initial_job_state(
    readiness_state: TranslationReadinessState,
) -> Result<TranslationJobState, TranslationJobError> {
    match readiness_state {
        TranslationReadinessState::ReadyForProject => Ok(TranslationJobState::ReadyForTranslation),
        TranslationReadinessState::NeedsFontPlan => Ok(TranslationJobState::BlockedNeedsFontPlan),
        TranslationReadinessState::NeedsManualReview => {
            Ok(TranslationJobState::BlockedManualReview)
        }
        TranslationReadinessState::NeedsModel => Ok(TranslationJobState::Created),
        TranslationReadinessState::NeedsWritePermission
        | TranslationReadinessState::OverlayFallbackRecommended
        | TranslationReadinessState::BlockedUnsupportedEngine
        | TranslationReadinessState::BlockedProtectedArchive
        | TranslationReadinessState::BlockedUnsafeGame => Err(TranslationJobError::InvalidInput),
    }
}

fn job_blockers(
    report: &TranslationReadinessReport,
    draft: &TranslationProjectDraft,
) -> Vec<TranslationJobBlocker> {
    let mut blockers = draft
        .blockers
        .iter()
        .map(|blocker| TranslationJobBlocker {
            code: blocker.code.clone(),
            reason: blocker.reason.clone(),
        })
        .collect::<Vec<_>>();
    if report.readiness_state == TranslationReadinessState::NeedsManualReview
        && blockers
            .iter()
            .all(|blocker| blocker.code != "manual_review_required")
    {
        blockers.push(TranslationJobBlocker {
            code: "manual_review_required".to_string(),
            reason: "Readiness report requires manual review before translation can resume."
                .to_string(),
        });
    }
    blockers
}

fn is_resumable_state(state: TranslationJobState) -> bool {
    matches!(
        state,
        TranslationJobState::Created
            | TranslationJobState::ReadyForTranslation
            | TranslationJobState::BlockedNeedsFontPlan
            | TranslationJobState::BlockedManualReview
            | TranslationJobState::Interrupted
    )
}

fn is_translatable_state(state: TranslationJobState) -> bool {
    matches!(state, TranslationJobState::ReadyForTranslation)
}

fn translation_unit_state_label(state: TranslationUnitTranslationState) -> &'static str {
    match state {
        TranslationUnitTranslationState::Accepted => "accepted",
        TranslationUnitTranslationState::NeedsRepair => "needs_repair",
        TranslationUnitTranslationState::RepairedAccepted => "repaired_accepted",
        TranslationUnitTranslationState::RepairFailed => "repair_failed",
        TranslationUnitTranslationState::ProviderFailed => "provider_failed",
        TranslationUnitTranslationState::FrozenSnapshotInvalid => "frozen_snapshot_invalid",
    }
}

fn row_to_job(row: &Row<'_>) -> rusqlite::Result<TranslationJob> {
    let job_state_raw: String = row.get(8)?;
    let patch_build_state_raw: String = row.get(9)?;
    let source_fingerprints_json: String = row.get(5)?;
    let unit_ids_json: String = row.get(6)?;
    let frozen_units_json: String = row.get(7)?;
    let blockers_json: String = row.get(13)?;
    let resume_blockers_json: String = row.get(14)?;

    Ok(TranslationJob {
        job_id: row.get(0)?,
        profile_id: row.get(1)?,
        draft_id: row.get(2)?,
        readiness_state: row.get(3)?,
        readiness_report_fingerprint: row.get(4)?,
        source_fingerprints: from_json(5, &source_fingerprints_json)?,
        unit_ids: from_json(6, &unit_ids_json)?,
        frozen_units: from_json(7, &frozen_units_json)?,
        job_state: TranslationJobState::from_db(&job_state_raw)?,
        patch_build_state: PatchBuildState::from_db(&patch_build_state_raw)?,
        provider_identity: row.get(10)?,
        model_identity: row.get(11)?,
        prompt_identity: row.get(12)?,
        blockers: from_json(13, &blockers_json)?,
        resume_blockers: from_json(14, &resume_blockers_json)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
    })
}

fn source_fingerprints_from_report(
    report: &TranslationReadinessReport,
) -> Vec<TranslationJobSourceFingerprint> {
    report
        .source_fingerprints
        .iter()
        .map(|fingerprint| TranslationJobSourceFingerprint {
            relative_path: fingerprint.relative_path.clone(),
            sha256: fingerprint.sha256.clone(),
            byte_len: fingerprint.byte_len,
        })
        .collect()
}

fn source_fingerprint_signature(fingerprints: &[TranslationJobSourceFingerprint]) -> Vec<String> {
    let mut signature = fingerprints
        .iter()
        .map(|fingerprint| {
            format!(
                "{}\0{}\0{}",
                fingerprint.relative_path, fingerprint.sha256, fingerprint.byte_len
            )
        })
        .collect::<Vec<_>>();
    signature.sort();
    signature
}

/// Identity of what a job translates: the rules that read the game, its file layout, whether
/// it may be translated, and the content of its source files. The game's saved name, folder
/// and analysis are left out, as are files that hold no text, because renaming, moving,
/// checking or playing the game changes no line to translate.
pub(crate) fn stable_readiness_report_fingerprint(
    report: &TranslationReadinessReport,
) -> Result<String, TranslationJobError> {
    let snapshot = to_json(&(
        TRANSLATION_UNIT_RULES_VERSION,
        report.source_layout.state,
        report.source_layout.truncated,
        readiness_state_label(report.readiness_state),
        report.existing_non_kotone_mod_conflict_state.state,
        source_fingerprint_signature(&source_fingerprints_from_report(report)),
    ))?;
    Ok(hash_parts(&[snapshot.as_str()]))
}

pub(crate) fn job_id_for_project(
    report: &TranslationReadinessReport,
    draft: &TranslationProjectDraft,
) -> Result<String, TranslationJobError> {
    let readiness_report_fingerprint = stable_readiness_report_fingerprint(report)?;
    Ok(hash_to_id(
        "job",
        &[
            &draft.profile_id,
            &draft.draft_id,
            &readiness_report_fingerprint,
        ],
    ))
}

fn readiness_state_label(state: TranslationReadinessState) -> &'static str {
    match state {
        TranslationReadinessState::ReadyForProject => "ReadyForProject",
        TranslationReadinessState::NeedsManualReview => "NeedsManualReview",
        TranslationReadinessState::NeedsFontPlan => "NeedsFontPlan",
        TranslationReadinessState::NeedsModel => "NeedsModel",
        TranslationReadinessState::NeedsWritePermission => "NeedsWritePermission",
        TranslationReadinessState::OverlayFallbackRecommended => "OverlayFallbackRecommended",
        TranslationReadinessState::BlockedUnsupportedEngine => "BlockedUnsupportedEngine",
        TranslationReadinessState::BlockedProtectedArchive => "BlockedProtectedArchive",
        TranslationReadinessState::BlockedUnsafeGame => "BlockedUnsafeGame",
    }
}

fn hash_to_id(prefix: &str, parts: &[&str]) -> String {
    format!("{prefix}_{}", hash_parts(parts))
}

fn hash_parts(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{:02x}", byte))
        .collect()
}

fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<String, TranslationJobError> {
    serde_json::to_string(value).map_err(|err| TranslationJobError::Serialization(err.to_string()))
}

fn to_pretty_json<T: Serialize + ?Sized>(value: &T) -> Result<String, TranslationJobError> {
    serde_json::to_string_pretty(value)
        .map_err(|err| TranslationJobError::Serialization(err.to_string()))
}

fn from_json<T: for<'de> Deserialize<'de>>(column: usize, value: &str) -> rusqlite::Result<T> {
    serde_json::from_str(value)
        .map_err(|err| rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(err)))
}

fn empty_to_none(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn map_db_error(err: rusqlite::Error) -> TranslationJobError {
    match &err {
        rusqlite::Error::SqliteFailure(failure, _) => match failure.code {
            ErrorCode::ConstraintViolation => TranslationJobError::DuplicateJob,
            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked => {
                TranslationJobError::DatabaseBusy
            }
            _ => TranslationJobError::Database(err.to_string()),
        },
        rusqlite::Error::ToSqlConversionFailure(err) => {
            TranslationJobError::Serialization(err.to_string())
        }
        _ => TranslationJobError::Database(err.to_string()),
    }
}

fn map_fs_error(err: std::io::Error) -> TranslationJobError {
    TranslationJobError::Filesystem(err.to_string())
}

fn invalid_db_value(value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        Type::Text,
        Box::new(InvalidDbValue(value.to_string())),
    )
}

#[derive(Debug)]
struct InvalidDbValue(String);

impl fmt::Display for InvalidDbValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid translation job database value '{}'", self.0)
    }
}

impl Error for InvalidDbValue {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{GameProfile, InstallationStatus, PreferredDeliveryMode};
    use crate::translator::cache::TranslationCache;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "kotone_translation_job_{}_{}_{}",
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

    fn profile(root: &Path) -> GameProfile {
        GameProfile {
            profile_id: "gp_translation_job_test".to_string(),
            display_name: "Translation Job Fixture".to_string(),
            canonical_installation_path: root.to_string_lossy().to_string(),
            canonical_executable_path: None,
            executable_filename: None,
            engine: "renpy".to_string(),
            engine_confidence: "high".to_string(),
            safety_classification: "safe_offline".to_string(),
            capability_static_patch: "candidate".to_string(),
            capability_game_bridge: "manual_review".to_string(),
            capability_overlay: "available".to_string(),
            executable_architecture: None,
            executable_file_size: None,
            executable_last_modified_unix_secs: None,
            executable_sha256: None,
            analysis_id: "analysis-translation-job-test".to_string(),
            analysis_fingerprint: "analysis-translation-job-fingerprint".to_string(),
            preferred_delivery_mode: PreferredDeliveryMode::Auto,
            source_language_override: None,
            installation_status: InstallationStatus::Available,
            user_notes: None,
            created_at: "2026-06-23T00:00:00Z".to_string(),
            updated_at: "2026-06-23T00:00:00Z".to_string(),
            last_seen_at: None,
            revision: 1,
            warnings: Vec::new(),
        }
    }

    fn rpg_maker_profile(root: &Path) -> GameProfile {
        let mut profile = profile(root);
        profile.profile_id = "gp_rpg_translation_job_test".to_string();
        profile.display_name = "RPG Maker Translation Job Fixture".to_string();
        profile.engine = "RPG Maker".to_string();
        profile.analysis_id = "analysis-rpg-translation-job-test".to_string();
        profile.analysis_fingerprint = "analysis-rpg-translation-job-fingerprint".to_string();
        profile
    }

    fn tyrano_profile(root: &Path) -> GameProfile {
        let mut profile = profile(root);
        profile.profile_id = "gp_tyrano_translation_job_test".to_string();
        profile.display_name = "TyranoScript Translation Job Fixture".to_string();
        profile.engine = "TyranoScript".to_string();
        profile.analysis_id = "analysis-tyrano-translation-job-test".to_string();
        profile.analysis_fingerprint = "analysis-tyrano-translation-job-fingerprint".to_string();
        profile
    }

    fn cache() -> TranslationCache {
        TranslationCache::new_in_memory().expect("create in-memory cache")
    }

    fn scan(root: &Path) -> TranslationReadinessReport {
        crate::source_capability::scan_source_capability(&profile(root))
            .expect("scan source capability")
    }

    fn scan_rpg(root: &Path) -> TranslationReadinessReport {
        crate::source_capability::scan_source_capability(&rpg_maker_profile(root))
            .expect("scan RPG source capability")
    }

    fn scan_tyrano(root: &Path) -> TranslationReadinessReport {
        crate::source_capability::scan_source_capability(&tyrano_profile(root))
            .expect("scan TyranoScript source capability")
    }

    fn draft(report: &TranslationReadinessReport) -> TranslationProjectDraft {
        translation_project::draft_translation_project(report).expect("draft translation project")
    }

    fn write_basic_source(root: &Path) -> PathBuf {
        let source = root.join("game/script.rpy");
        write_file(
            &source,
            "label start:\n    \"Hello there.\"\n    e \"You have items.\"\n",
        );
        source
    }

    fn create_job_for_root(
        root: &Path,
    ) -> (TranslationCache, TranslationJob, TranslationReadinessReport) {
        create_job_for_source(
            root,
            "label start:\n    \"Hello there.\"\n    e \"You have items.\"\n",
        )
    }

    fn create_job_for_source(
        root: &Path,
        source_content: &str,
    ) -> (TranslationCache, TranslationJob, TranslationReadinessReport) {
        write_file(&root.join("game/script.rpy"), source_content);
        let mut report = scan(root);
        report.readiness_state = TranslationReadinessState::ReadyForProject;
        let draft = draft(&report);
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft)
            .expect("create translation job");
        (cache, job, report)
    }

    fn create_token_job_for_root(
        root: &Path,
    ) -> (TranslationCache, TranslationJob, TranslationReadinessReport) {
        write_basic_source(root);
        let mut report = scan(root);
        report.readiness_state = TranslationReadinessState::ReadyForProject;
        let mut draft = draft(&report);
        let source_fingerprint = report
            .source_fingerprints
            .first()
            .expect("source fingerprint")
            .sha256
            .clone();
        draft.units = vec![translation_project::TranslationUnitDraft {
            unit_id: "manual_token_unit".to_string(),
            kind: TranslationUnitKind::Narration,
            source_file: "game/script.rpy".to_string(),
            line_number: 2,
            original_text: "Hello [name].".to_string(),
            speaker: None,
            source_fingerprint_sha256: source_fingerprint,
        }];
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft)
            .expect("create translation job");
        (cache, job, report)
    }

    fn create_rpg_job_for_root(
        root: &Path,
    ) -> (TranslationCache, TranslationJob, TranslationReadinessReport) {
        write_file(
            &root.join("www/data/Map001.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Hello there."]},{"code":401,"parameters":["Please talk to the angel on the left."]}]}]}]}"#,
        );
        let report = scan_rpg(root);
        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::ReadyForProject
        );
        let draft = draft(&report);
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft)
            .expect("create RPG translation job");
        (cache, job, report)
    }

    fn create_tyrano_job_for_root(
        root: &Path,
    ) -> (TranslationCache, TranslationJob, TranslationReadinessReport) {
        write_file(
            &root.join("data/scenario/scene1.ks"),
            "; comment\n*start\n#ミナ\nこんにちは[r]私は[emb exp=\"f.name\"]です[p]\n@jump target=*end\n",
        );
        let report = scan_tyrano(root);
        assert_eq!(
            report.readiness_state,
            TranslationReadinessState::ReadyForProject
        );
        let draft = draft(&report);
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft)
            .expect("create TyranoScript translation job");
        (cache, job, report)
    }

    fn token_unit(job: &TranslationJob) -> &TranslationJobFrozenUnit {
        job.frozen_units
            .iter()
            .find(|unit| unit.frozen_text.contains("KOTONE_TOKEN_"))
            .expect("tokenized unit")
    }

    fn artifact_options(output_root: PathBuf) -> TranslationJobStaticArtifactBuildOptions {
        TranslationJobStaticArtifactBuildOptions {
            output_root,
            artifact_relative_path: None,
            target_language: "th".to_string(),
        }
    }

    fn accepted_results_for_job(job: &TranslationJob) -> Vec<TranslationJobUnitTranslationResult> {
        job.frozen_units
            .iter()
            .map(|unit| {
                accepted_result_for_unit(
                    unit,
                    format!("Translated {}", unit.frozen_text),
                    TranslationUnitTranslationState::Accepted,
                )
            })
            .collect()
    }

    fn accepted_result_for_unit(
        unit: &TranslationJobFrozenUnit,
        translated_output: String,
        state: TranslationUnitTranslationState,
    ) -> TranslationJobUnitTranslationResult {
        let frozen = frozen_unit_for_validation(unit);
        let validation = token_validation::validate_translation_output(&frozen, &translated_output);
        assert!(
            validation.usable_for_patch_build,
            "test fixture output must be token-valid"
        );
        TranslationJobUnitTranslationResult {
            unit_id: unit.unit_id.clone(),
            state,
            provider_trace_id: Some("artifact-test-trace".to_string()),
            accepted_text: validation.unfrozen_text.clone(),
            validation: Some(validation.clone()),
            failure: None,
            repair_attempt_count: usize::from(matches!(
                state,
                TranslationUnitTranslationState::RepairedAccepted
            )),
            attempts: vec![translation_attempt(
                1,
                state,
                Some("artifact-test-trace".to_string()),
                Some(validation),
                None,
            )],
            model_id: None,
            prompt_version: None,
        }
    }

    fn non_accepted_result_for_unit(
        unit: &TranslationJobFrozenUnit,
        state: TranslationUnitTranslationState,
    ) -> TranslationJobUnitTranslationResult {
        TranslationJobUnitTranslationResult {
            unit_id: unit.unit_id.clone(),
            state,
            provider_trace_id: None,
            accepted_text: None,
            validation: None,
            failure: None,
            repair_attempt_count: 0,
            attempts: Vec::new(),
            model_id: None,
            prompt_version: None,
        }
    }

    fn has_blocker(blockers: &[TranslationJobBlocker], code: &str) -> bool {
        blockers.iter().any(|blocker| blocker.code == code)
    }

    fn assert_source_fingerprints_match(job: &TranslationJob, report: &TranslationReadinessReport) {
        assert_eq!(
            source_fingerprint_signature(&job.source_fingerprints),
            source_fingerprint_signature(&source_fingerprints_from_report(report))
        );
    }

    #[test]
    fn create_job_from_valid_project_draft_persists_ready_snapshot() {
        let root = temp_root("valid_project");
        let (_cache, job, _report) = create_job_for_root(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(job.job_state, TranslationJobState::ReadyForTranslation);
        assert_eq!(job.patch_build_state, PatchBuildState::NotStarted);
        assert_eq!(job.unit_ids.len(), 2);
        assert_eq!(job.frozen_units.len(), 2);
        assert!(job.provider_identity.is_none());
        assert!(job.model_identity.is_none());
        assert!(job.prompt_identity.is_none());
    }

    #[test]
    fn needs_font_plan_creates_blocked_job_not_ready_or_patchable() {
        let root = temp_root("font_blocked");
        write_basic_source(&root);
        let report = scan(&root);
        let draft = draft(&report);
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft)
            .expect("create blocked translation job");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(job.job_state, TranslationJobState::BlockedNeedsFontPlan);
        assert_eq!(job.patch_build_state, PatchBuildState::NotStarted);
        assert!(job
            .blockers
            .iter()
            .any(|blocker| blocker.code == "font_style_plan_required"));
    }

    #[test]
    fn duplicate_unit_ids_reject_job_creation() {
        let root = temp_root("duplicate_units");
        write_basic_source(&root);
        let mut report = scan(&root);
        report.readiness_state = TranslationReadinessState::ReadyForProject;
        let mut draft = draft(&report);
        draft.units[1].unit_id = draft.units[0].unit_id.clone();
        let cache = cache();
        let result = cache.create_translation_job_from_project(&report, &draft);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(result.unwrap_err(), TranslationJobError::DuplicateUnitId);
    }

    #[test]
    fn list_and_get_job_round_trip_from_sqlite() {
        let root = temp_root("list_get");
        let (cache, job, _report) = create_job_for_root(&root);
        let _ = fs::remove_dir_all(&root);

        let jobs = cache
            .list_translation_jobs(Some(&job.profile_id))
            .expect("list jobs");
        let fetched = cache
            .get_translation_job(&job.job_id)
            .expect("get job")
            .expect("job exists");

        assert_eq!(jobs.len(), 1);
        assert_eq!(fetched.job_id, job.job_id);
    }

    #[test]
    fn unit_result_checkpoint_round_trips_and_builds_from_sqlite() {
        let root = temp_root("unit_result_checkpoint");
        let output_root = temp_root("unit_result_checkpoint_output");
        let (cache, job, report) = create_job_for_root(&root);
        let unit_result = translation_result_from_model_output(
            &job.frozen_units[0],
            "สวัสดีครับ".to_string(),
            Some("local:qwen3-5-2b-q4-k-m:unit".to_string()),
        );

        assert_eq!(unit_result.state, TranslationUnitTranslationState::Accepted);
        cache
            .upsert_translation_job_unit_results(&job.job_id, &[unit_result.clone()])
            .expect("persist unit result checkpoint");
        let loaded = cache
            .list_translation_job_unit_results(&job.job_id)
            .expect("load unit result checkpoint");
        let build = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &loaded,
                &TranslationJobStaticArtifactBuildOptions {
                    output_root: output_root.clone(),
                    artifact_relative_path: None,
                    target_language: "th".to_string(),
                },
            )
            .expect("build from checkpoint");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&output_root);

        assert_eq!(loaded, vec![unit_result]);
        assert!(build.can_build);
        assert!(build.artifact.is_some());
    }

    #[test]
    fn unit_result_provenance_round_trips_and_is_serialized_only_when_known() {
        let root = temp_root("unit_result_provenance");
        let (cache, job, _report) = create_job_for_root(&root);
        let _ = fs::remove_dir_all(&root);
        let mut with_provenance =
            translation_result_from_model_output(&job.frozen_units[0], "สวัสดีครับ".to_string(), None);
        with_provenance.model_id = Some("qwen3-5-2b-q4-k-m".to_string());
        with_provenance.prompt_version = Some(2);
        let mut without_provenance = with_provenance.clone();
        without_provenance.model_id = None;
        without_provenance.prompt_version = None;

        cache
            .upsert_translation_job_unit_results(&job.job_id, &[with_provenance.clone()])
            .expect("persist result with provenance");
        let loaded_with = cache
            .list_translation_job_unit_results(&job.job_id)
            .expect("load result with provenance");
        cache
            .upsert_translation_job_unit_results(&job.job_id, &[without_provenance.clone()])
            .expect("replace result without provenance");
        let loaded_without = cache
            .list_translation_job_unit_results(&job.job_id)
            .expect("load result without provenance");

        assert_eq!(loaded_with, vec![with_provenance.clone()]);
        assert_eq!(loaded_without, vec![without_provenance.clone()]);
        let serialized = serde_json::to_value(&with_provenance).expect("serialize");
        assert_eq!(serialized["model_id"], "qwen3-5-2b-q4-k-m");
        assert_eq!(serialized["prompt_version"], 2);
        let serialized = serde_json::to_value(&without_provenance).expect("serialize");
        assert!(serialized.get("model_id").is_none());
        assert!(serialized.get("prompt_version").is_none());
    }

    #[test]
    fn reopening_database_preserves_job() {
        let root = temp_root("persistent_job");
        let db_root = temp_root("persistent_db");
        let db_path = db_root.join("translation_cache.db");
        write_basic_source(&root);
        let mut report = scan(&root);
        report.readiness_state = TranslationReadinessState::ReadyForProject;
        let draft = draft(&report);
        let job_id = {
            let cache =
                TranslationCache::new_persistent(&db_path).expect("create persistent cache");
            cache
                .create_translation_job_from_project(&report, &draft)
                .expect("create persistent job")
                .job_id
        };
        let reopened = TranslationCache::new_persistent(&db_path).expect("reopen persistent cache");
        let fetched = reopened
            .get_translation_job(&job_id)
            .expect("get persisted job")
            .expect("job exists");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&db_root);

        assert_eq!(fetched.job_id, job_id);
    }

    #[test]
    fn source_fingerprint_change_marks_job_stale_and_blocks_resume() {
        let root = temp_root("stale_source");
        let source = write_basic_source(&root);
        let (cache, job, _report) = create_job_for_root(&root);
        write_file(&source, "label start:\n    \"Changed source.\"\n");
        let mut changed_report = scan(&root);
        changed_report.readiness_state = TranslationReadinessState::ReadyForProject;
        let resume = cache
            .check_translation_job_resume(&job.job_id, &changed_report)
            .expect("check resume");
        let _ = fs::remove_dir_all(&root);

        assert!(!resume.can_resume);
        assert_eq!(
            resume.job.job_state,
            TranslationJobState::StaleSourceChanged
        );
        assert!(resume
            .blockers
            .iter()
            .any(|blocker| blocker.code == "source_fingerprint_changed"));
        assert!(!has_blocker(&resume.blockers, "readiness_report_changed"));
    }

    #[test]
    fn renpy_save_file_keeps_job_identity_and_resume_state() {
        let root = temp_root("job_identity_renpy_save");
        let (cache, job, report) = create_job_for_root(&root);
        write_file(&root.join("game/saves/1-1-LT1.save"), "save data");
        let mut report_with_save = scan(&root);
        report_with_save.readiness_state = report.readiness_state;

        let recreate =
            cache.create_translation_job_from_project(&report_with_save, &draft(&report_with_save));
        let resume = cache
            .check_translation_job_resume(&job.job_id, &report_with_save)
            .expect("check resume with save file");
        let _ = fs::remove_dir_all(&root);

        assert_ne!(
            report_with_save.source_layout.scanned_file_count,
            report.source_layout.scanned_file_count
        );
        assert_eq!(recreate.unwrap_err(), TranslationJobError::DuplicateJob);
        assert!(resume.can_resume, "{resume:#?}");
        assert!(resume.blockers.is_empty());
        assert_eq!(resume.job.job_state, job.job_state);
    }

    #[test]
    fn renpy_launch_outputs_keep_job_identity_and_resume_state() {
        let root = temp_root("job_identity_renpy_launch");
        let (cache, job, report) = create_job_for_root(&root);
        let script_paths = report
            .translatable_documents
            .iter()
            .map(|document| document.relative_path.clone())
            .collect::<Vec<_>>();
        for script_path in &script_paths {
            write_file(&root.join(format!("{script_path}c")), "compiled script");
        }
        write_file(&root.join("game/cache/bytecode-311.rpyb"), "bytecode cache");
        write_file(&root.join("game/cache/screens.rpyb"), "screen cache");
        let mut launched_report = scan(&root);
        launched_report.readiness_state = report.readiness_state;

        let recreate =
            cache.create_translation_job_from_project(&launched_report, &draft(&launched_report));
        let resume = cache
            .check_translation_job_resume(&job.job_id, &launched_report)
            .expect("check resume after launch");
        write_file(
            &root.join("game/extra.rpyc"),
            "compiled script without source",
        );
        let mut compiled_only_report = scan(&root);
        compiled_only_report.readiness_state = report.readiness_state;
        let job_id_with_unreadable_script =
            job_id_for_project(&compiled_only_report, &draft(&compiled_only_report))
                .expect("job id");
        let _ = fs::remove_dir_all(&root);

        assert!(!script_paths.is_empty());
        assert_ne!(
            launched_report.unsupported_documents,
            report.unsupported_documents
        );
        assert_eq!(recreate.unwrap_err(), TranslationJobError::DuplicateJob);
        assert!(resume.can_resume, "{resume:#?}");
        assert!(resume.blockers.is_empty());
        assert_eq!(resume.job.job_state, job.job_state);
        assert_eq!(
            job_id_with_unreadable_script, job.job_id,
            "a script Kotone cannot read changes nothing it translates"
        );
    }

    #[test]
    fn rpg_maker_save_file_keeps_job_identity_but_source_change_marks_stale() {
        let root = temp_root("job_identity_rpg_save");
        let (cache, job, report) = create_rpg_job_for_root(&root);
        write_file(&root.join("www/save/file1.rpgsave"), "save data");
        let report_with_save = scan_rpg(&root);

        let recreate =
            cache.create_translation_job_from_project(&report_with_save, &draft(&report_with_save));
        let resume = cache
            .check_translation_job_resume(&job.job_id, &report_with_save)
            .expect("check resume with save file");
        write_file(
            &root.join("www/data/Map001.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Changed line."]}]}]}]}"#,
        );
        let changed_resume = cache
            .check_translation_job_resume(&job.job_id, &scan_rpg(&root))
            .expect("check resume after source change");
        let _ = fs::remove_dir_all(&root);

        assert_ne!(
            report_with_save.source_layout.scanned_file_count,
            report.source_layout.scanned_file_count
        );
        assert_eq!(recreate.unwrap_err(), TranslationJobError::DuplicateJob);
        assert!(resume.can_resume, "{resume:#?}");
        assert!(resume.blockers.is_empty());
        assert_eq!(resume.job.job_state, job.job_state);
        assert!(!changed_resume.can_resume);
        assert!(has_blocker(
            &changed_resume.blockers,
            "source_fingerprint_changed"
        ));
        assert_eq!(
            changed_resume.job.job_state,
            TranslationJobState::StaleSourceChanged
        );
    }

    #[test]
    fn existing_translation_tree_change_blocks_resume_without_source_change() {
        let root = temp_root("resume_existing_tl_tree");
        let (cache, job, _report) = create_job_for_root(&root);
        let source = root.join("game/script.rpy");
        let before = fs::read_to_string(&source).expect("read source before");
        write_file(
            &root.join("game/tl/th/script.rpy"),
            "translate th strings:\n    old \"Hello there.\"\n    new \"Hello there.\"\n",
        );
        let changed_report = scan(&root);

        assert_source_fingerprints_match(&job, &changed_report);
        let resume = cache
            .check_translation_job_resume(&job.job_id, &changed_report)
            .expect("check resume");
        let fetched = cache
            .get_translation_job(&job.job_id)
            .expect("get job")
            .expect("job exists");
        let after = fs::read_to_string(&source).expect("read source after");
        let _ = fs::remove_dir_all(&root);

        assert!(!resume.can_resume);
        assert!(has_blocker(&resume.blockers, "readiness_report_changed"));
        assert!(!has_blocker(&resume.blockers, "source_fingerprint_changed"));
        assert_eq!(
            resume.job.job_state,
            TranslationJobState::StaleSourceChanged
        );
        assert_eq!(resume.job.resume_blockers, resume.blockers);
        assert_eq!(fetched.resume_blockers, resume.blockers);
        assert_eq!(after, before);
    }

    #[test]
    fn a_folder_of_an_earlier_kotone_version_does_not_stop_a_resume() {
        let root = temp_root("resume_kotone_marker");
        let (cache, job, report) = create_job_for_root(&root);
        let source = root.join("game/script.rpy");
        let before = fs::read_to_string(&source).expect("read source before");
        write_file(&root.join("kotone_patch/kotone_manifest.json"), "{}\n");
        let mut changed_report = scan(&root);
        changed_report.readiness_state = report.readiness_state;

        assert_source_fingerprints_match(&job, &changed_report);
        let resume = cache
            .check_translation_job_resume(&job.job_id, &changed_report)
            .expect("check resume");
        let after = fs::read_to_string(&source).expect("read source after");
        let _ = fs::remove_dir_all(&root);

        assert!(resume.can_resume, "{resume:#?}");
        assert_eq!(resume.job.job_state, job.job_state);
        assert_eq!(after, before);
    }

    #[test]
    fn non_kotone_mod_marker_change_blocks_resume_without_source_change() {
        let root = temp_root("resume_non_kotone_mod");
        let (cache, job, _report) = create_job_for_root(&root);
        let source = root.join("game/script.rpy");
        let before = fs::read_to_string(&source).expect("read source before");
        write_file(
            &root.join("game/mods/existing_mod.txt"),
            "manual mod marker\n",
        );
        let changed_report = scan(&root);

        assert_source_fingerprints_match(&job, &changed_report);
        let resume = cache
            .check_translation_job_resume(&job.job_id, &changed_report)
            .expect("check resume");
        let after = fs::read_to_string(&source).expect("read source after");
        let _ = fs::remove_dir_all(&root);

        assert!(!resume.can_resume);
        assert!(has_blocker(&resume.blockers, "readiness_report_changed"));
        assert!(!has_blocker(&resume.blockers, "source_fingerprint_changed"));
        assert_eq!(
            resume.job.job_state,
            TranslationJobState::StaleSourceChanged
        );
        assert_eq!(resume.job.resume_blockers, resume.blockers);
        assert_eq!(after, before);
    }

    #[test]
    fn static_artifact_build_writes_staging_artifact_and_manifest_from_accepted_units() {
        let root = temp_root("artifact_success");
        let (cache, job, report) = create_token_job_for_root(&root);
        let source = root.join("game/script.rpy");
        let before = fs::read_to_string(&source).expect("read source before");
        let output_root = root.join("kotone_staging");
        let unit_results = accepted_results_for_job(&job);

        let result = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &artifact_options(output_root.clone()),
            )
            .expect("build artifact");
        let after = fs::read_to_string(&source).expect("read source after");
        let artifact = result.artifact.expect("artifact result");
        let artifact_content = fs::read_to_string(&artifact.artifact_path).expect("read artifact");
        let manifest_content = fs::read_to_string(&artifact.manifest_path).expect("read manifest");
        let manifest: TranslationJobStaticArtifactManifest =
            serde_json::from_str(&manifest_content).expect("manifest json");
        let generated_hash = sha256_bytes(artifact_content.as_bytes());
        let _ = fs::remove_dir_all(&root);

        assert!(result.can_build);
        assert!(result.blockers.is_empty());
        assert!(artifact.artifact_path.starts_with(&output_root));
        assert!(artifact.manifest_path.starts_with(&output_root));
        assert!(artifact_content.contains("translate th strings:"));
        assert!(artifact_content.contains("new \"Translated Hello [name].\""));
        assert_eq!(manifest.ownership_marker, STATIC_ARTIFACT_OWNER_MARKER);
        assert_eq!(manifest.ownership_version, STATIC_ARTIFACT_OWNER_VERSION);
        assert_eq!(manifest.job_id, job.job_id);
        assert_eq!(manifest.profile_id, job.profile_id);
        assert_eq!(manifest.target_language, "th");
        assert_eq!(
            manifest.readiness_report_fingerprint,
            job.readiness_report_fingerprint
        );
        assert_eq!(manifest.source_fingerprints, job.source_fingerprints);
        assert_eq!(manifest.generated_files.len(), 1);
        assert_eq!(
            manifest.generated_files[0].relative_path,
            format!("game/tl/th/kotone_static_patch_{}.rpy", job.job_id)
        );
        assert_eq!(manifest.generated_files[0].sha256, generated_hash);
        assert_eq!(
            manifest.generated_files[0].byte_len,
            artifact_content.len() as u64
        );
        assert!(manifest.generated_files[0].kotone_owned);
        assert_eq!(after, before);
    }

    #[test]
    fn tyranoscript_static_artifact_build_writes_staging_patch_without_modifying_source() {
        let root = temp_root("tyrano_artifact_success");
        let output_root = temp_root("tyrano_artifact_staging");
        let (cache, job, report) = create_tyrano_job_for_root(&root);
        let source = root.join("data/scenario/scene1.ks");
        let before = fs::read_to_string(&source).expect("read source before");
        let unit_results = accepted_results_for_job(&job);

        let result = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &artifact_options(output_root.clone()),
            )
            .expect("build TyranoScript artifact");
        let after = fs::read_to_string(&source).expect("read source after");
        let artifact = result.artifact.expect("TyranoScript artifact");
        let staged_content = fs::read_to_string(&artifact.artifact_path).expect("read staged");
        let manifest_content = fs::read_to_string(&artifact.manifest_path).expect("read manifest");
        let manifest: TranslationJobStaticArtifactManifest =
            serde_json::from_str(&manifest_content).expect("manifest json");

        let dry_run = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::DryRun,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("dry run TyranoScript operation");
        let after_dry_run = fs::read_to_string(&source).expect("read after dry-run");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&output_root);

        assert!(result.can_build);
        assert!(result.blockers.is_empty());
        assert!(artifact.artifact_path.starts_with(&output_root));
        assert_eq!(manifest.generated_files.len(), 1);
        assert_eq!(
            manifest.generated_files[0].relative_path,
            "data/scenario/scene1.ks"
        );
        assert!(staged_content.contains("; comment"));
        assert!(staged_content.contains("*start"));
        assert!(staged_content.contains("#ミナ"));
        assert!(staged_content.contains("@jump target=*end"));
        assert!(staged_content.contains("Translated こんにちは[r]私は[emb exp=\"f.name\"]です[p]"));
        assert_eq!(after, before);
        assert_eq!(after_dry_run, before);
        assert_eq!(
            dry_run.status,
            TranslationJobStaticPatchOperationStatus::Ready,
            "{dry_run:#?}"
        );
    }

    #[test]
    fn tyranoscript_static_patch_replaces_verifies_and_restores_the_original_scenario() {
        let root = temp_root("tyrano_patch_lifecycle");
        let (cache, job, report) = create_tyrano_job_for_root(&root);
        let source = root.join("data/scenario/scene1.ks");
        let before = fs::read(&source).expect("read source before");
        let artifact = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &accepted_results_for_job(&job),
                &artifact_options(root.join("kotone_staging")),
            )
            .expect("build TyranoScript artifact")
            .artifact
            .expect("TyranoScript artifact");
        let options = patch_options(artifact.output_root.clone(), root.clone());
        let run = |operation| {
            cache
                .run_static_patch_artifact_operation(
                    &job.job_id,
                    &scan_tyrano(&root),
                    operation,
                    &options,
                )
                .expect("patch operation")
        };

        let apply = run(TranslationJobStaticPatchOperation::Apply);
        let after_apply = fs::read_to_string(&source).expect("read after apply");
        let backed_up = root
            .join(".kotone/backup/data/scenario/scene1.ks")
            .is_file();
        let verify = run(TranslationJobStaticPatchOperation::Verify);
        let remove = run(TranslationJobStaticPatchOperation::Remove);
        let after_remove = fs::read(&source).expect("read after remove");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            apply.status,
            TranslationJobStaticPatchOperationStatus::Applied,
            "{apply:#?}"
        );
        assert!(after_apply.contains("Translated こんにちは"));
        assert!(
            backed_up,
            "the original scenario is backed up before it is replaced"
        );
        assert_eq!(
            verify.status,
            TranslationJobStaticPatchOperationStatus::Verified,
            "{verify:#?}"
        );
        assert_eq!(
            remove.status,
            TranslationJobStaticPatchOperationStatus::Removed,
            "{remove:#?}"
        );
        assert_eq!(after_remove, before, "the original bytes are back");
    }

    #[test]
    fn static_artifact_build_rejects_non_accepted_unit_states() {
        let rejected_states = [
            TranslationUnitTranslationState::NeedsRepair,
            TranslationUnitTranslationState::RepairFailed,
            TranslationUnitTranslationState::ProviderFailed,
            TranslationUnitTranslationState::FrozenSnapshotInvalid,
        ];

        for state in rejected_states {
            let root = temp_root("artifact_reject_state");
            let (cache, job, report) = create_token_job_for_root(&root);
            let output_root = root.join("kotone_staging");
            let unit_results = vec![non_accepted_result_for_unit(token_unit(&job), state)];
            let result = cache.build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &artifact_options(output_root.clone()),
            );
            let _ = fs::remove_dir_all(&root);

            assert_eq!(result.unwrap_err(), TranslationJobError::InvalidInput);
            assert!(!output_root.exists());
        }
    }

    #[test]
    fn static_artifact_build_rejects_accepted_state_without_valid_token_validation() {
        let root = temp_root("artifact_missing_validation");
        let (cache, job, report) = create_token_job_for_root(&root);
        let output_root = root.join("kotone_staging");
        let unit_results = vec![non_accepted_result_for_unit(
            token_unit(&job),
            TranslationUnitTranslationState::Accepted,
        )];
        let result = cache.build_static_patch_artifact(
            &job.job_id,
            &report,
            &unit_results,
            &artifact_options(output_root.clone()),
        );
        let _ = fs::remove_dir_all(&root);

        assert_eq!(result.unwrap_err(), TranslationJobError::InvalidInput);
        assert!(!output_root.exists());
    }

    #[test]
    fn static_artifact_build_allows_bounded_accepted_subset() {
        let root = temp_root("artifact_bounded_subset");
        let (cache, job, report) = create_job_for_root(&root);
        let output_root = root.join("kotone_staging");
        let unit_results = vec![accepted_result_for_unit(
            &job.frozen_units[0],
            format!("Translated {}", job.frozen_units[0].frozen_text),
            TranslationUnitTranslationState::Accepted,
        )];
        let result = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &artifact_options(output_root.clone()),
            )
            .expect("build bounded subset");
        let artifact = result.artifact.expect("subset artifact");
        let artifact_content = fs::read_to_string(&artifact.artifact_path).expect("read artifact");
        let _ = fs::remove_dir_all(&root);

        assert!(result.can_build);
        assert!(result.blockers.is_empty());
        assert!(artifact_content.contains("Translated Hello there."));
        assert!(!artifact_content.contains("You have items."));
    }

    #[test]
    fn static_artifact_build_blocks_source_drift_before_writing_staging_files() {
        let root = temp_root("artifact_source_drift");
        let (cache, job, _report) = create_token_job_for_root(&root);
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    e \"Changed [name].\"\n",
        );
        let mut changed_report = scan(&root);
        changed_report.readiness_state = TranslationReadinessState::ReadyForProject;
        let output_root = root.join("kotone_staging");
        let unit_results = accepted_results_for_job(&job);

        let result = cache
            .build_static_patch_artifact(
                &job.job_id,
                &changed_report,
                &unit_results,
                &artifact_options(output_root.clone()),
            )
            .expect("build result");
        let _ = fs::remove_dir_all(&root);

        assert!(!result.can_build);
        assert!(has_blocker(&result.blockers, "source_fingerprint_changed"));
        assert!(result.artifact.is_none());
        assert!(!output_root.exists());
    }

    #[test]
    fn static_artifact_build_blocks_readiness_drift_before_writing_staging_files() {
        let root = temp_root("artifact_readiness_drift");
        let (cache, job, _report) = create_token_job_for_root(&root);
        write_file(
            &root.join("game/tl/th/script.rpy"),
            "translate th strings:\n    old \"Hello [name].\"\n    new \"Hello [name].\"\n",
        );
        let changed_report = scan(&root);
        let output_root = root.join("kotone_staging");
        let unit_results = accepted_results_for_job(&job);

        let result = cache
            .build_static_patch_artifact(
                &job.job_id,
                &changed_report,
                &unit_results,
                &artifact_options(output_root.clone()),
            )
            .expect("build result");
        let _ = fs::remove_dir_all(&root);

        assert!(!result.can_build);
        assert!(has_blocker(&result.blockers, "readiness_report_changed"));
        assert!(result.artifact.is_none());
        assert!(!output_root.exists());
    }

    #[test]
    fn static_artifact_build_blocks_non_ready_job_before_writing_staging_files() {
        let root = temp_root("artifact_non_ready");
        write_basic_source(&root);
        let report = scan(&root);
        let draft = draft(&report);
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft)
            .expect("create blocked translation job");
        let output_root = root.join("kotone_staging");

        let result = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &[],
                &artifact_options(output_root.clone()),
            )
            .expect("build result");
        let _ = fs::remove_dir_all(&root);

        assert!(!result.can_build);
        assert!(has_blocker(&result.blockers, "job_state_not_translatable"));
        assert!(result.artifact.is_none());
        assert!(!output_root.exists());
    }

    #[test]
    fn static_artifact_build_rejects_traversal_and_absolute_artifact_paths() {
        let root = temp_root("artifact_path_escape");
        let (cache, job, report) = create_token_job_for_root(&root);
        let output_root = root.join("kotone_staging");
        let unit_results = accepted_results_for_job(&job);
        let escape_path = root.join("escape.rpy");

        for artifact_relative_path in [PathBuf::from("../escape.rpy"), escape_path.clone()] {
            let result = cache.build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &TranslationJobStaticArtifactBuildOptions {
                    output_root: output_root.clone(),
                    artifact_relative_path: Some(artifact_relative_path),
                    target_language: "th".to_string(),
                },
            );

            assert_eq!(result.unwrap_err(), TranslationJobError::InvalidInput);
            assert!(!escape_path.exists());
            assert!(!output_root.exists());
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn static_artifact_build_rejects_output_root_inside_game_directory() {
        let root = temp_root("artifact_game_write_blocked");
        let (cache, job, report) = create_token_job_for_root(&root);
        let source = root.join("game/script.rpy");
        let before = fs::read_to_string(&source).expect("read source before");
        let output_root = root.join("game/tl/th/kotone_staging");
        let unit_results = accepted_results_for_job(&job);

        let result = cache.build_static_patch_artifact(
            &job.job_id,
            &report,
            &unit_results,
            &artifact_options(output_root.clone()),
        );
        let after = fs::read_to_string(&source).expect("read source after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(result.unwrap_err(), TranslationJobError::InvalidInput);
        assert_eq!(after, before);
        assert!(!output_root.exists());
    }

    fn patch_options(
        artifact_root: PathBuf,
        game_root: PathBuf,
    ) -> TranslationJobStaticPatchOperationOptions {
        TranslationJobStaticPatchOperationOptions {
            artifact_root,
            game_executable_path: Some(game_root.join("Game.exe")),
            game_root,
            target_language: "th".to_string(),
        }
    }

    fn build_static_artifact_fixture(
        root: &Path,
    ) -> (
        TranslationCache,
        TranslationJob,
        TranslationReadinessReport,
        TranslationJobStaticArtifact,
    ) {
        let (cache, job, report) = create_token_job_for_root(root);
        let output_root = root.join("kotone_staging");
        let unit_results = accepted_results_for_job(&job);
        let artifact = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &artifact_options(output_root),
            )
            .expect("build static artifact")
            .artifact
            .expect("static artifact");
        (cache, job, report, artifact)
    }

    fn artifact_destination(root: &Path, artifact: &TranslationJobStaticArtifact) -> PathBuf {
        root.join(Path::new(
            &artifact.manifest.generated_files[0].relative_path,
        ))
    }

    fn write_artifact_manifest(root: &Path, manifest: &TranslationJobStaticArtifactManifest) {
        let manifest_path = root.join(STATIC_ARTIFACT_MANIFEST_FILENAME);
        write_file(
            &manifest_path,
            &format!(
                "{}\n",
                serde_json::to_string_pretty(manifest).expect("manifest json")
            ),
        );
    }

    #[test]
    fn read_static_patch_game_marker_rejects_foreign_unsupported_and_corrupt_markers() {
        let root = temp_root("invalid_game_marker");
        let marker_path = static_patch_game_marker_path(&root);
        let mut marker = TranslationJobStaticPatchGameMarker {
            ownership_marker: STATIC_GAME_MARKER_OWNER_MARKER.to_string(),
            ownership_version: STATIC_GAME_MARKER_OWNER_VERSION.to_string(),
            kotone_version: "test".to_string(),
            profile_id: "profile-test".to_string(),
            job_id: "job-test".to_string(),
            target_language: "th".to_string(),
            operation_status: TranslationJobStaticPatchOperationStatus::Verified,
            artifact_id: "artifact-test".to_string(),
            readiness_report_fingerprint: "report-test".to_string(),
            source_fingerprints: Vec::new(),
            game_root: root.clone(),
            executable_path: Some(root.join("Game.exe")),
            executable_sha256: None,
            manifest_sha256: "manifest-test".to_string(),
            generated_file_count: 0,
            generated_files: Vec::new(),
            backup_paths: Vec::new(),
            updated_at_unix_secs: 0,
        };

        marker.ownership_marker = "foreign_marker".to_string();
        write_file(
            &marker_path,
            &serde_json::to_string_pretty(&marker).expect("serialize foreign marker"),
        );
        assert!(matches!(
            read_static_patch_game_marker(&root),
            Err(TranslationJobError::InvalidInput)
        ));

        marker.ownership_marker = STATIC_GAME_MARKER_OWNER_MARKER.to_string();
        marker.ownership_version = "unsupported-version".to_string();
        write_file(
            &marker_path,
            &serde_json::to_string_pretty(&marker).expect("serialize unsupported marker"),
        );
        assert!(matches!(
            read_static_patch_game_marker(&root),
            Err(TranslationJobError::InvalidInput)
        ));

        write_file(&marker_path, "{not-json");
        assert!(matches!(
            read_static_patch_game_marker(&root),
            Err(TranslationJobError::Serialization(_))
        ));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn static_patch_dry_run_reports_planned_apply_without_writing_files() {
        let root = temp_root("patch_dry_run");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let source = root.join("game/script.rpy");
        let before = fs::read_to_string(&source).expect("read source before");
        let destination = artifact_destination(&root, &artifact);

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::DryRun,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("dry run operation");
        let after = fs::read_to_string(&source).expect("read source after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Ready
        );
        assert!(result.blockers.is_empty());
        assert_eq!(result.planned_paths.len(), 1);
        assert_eq!(
            result.planned_paths[0].action,
            TranslationJobStaticPatchPathAction::Write
        );
        assert!(!destination.exists());
        assert_eq!(after, before);
    }

    #[test]
    fn static_patch_apply_writes_manifest_owned_artifact_into_temp_game_root() {
        let root = temp_root("patch_apply");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let source = root.join("game/script.rpy");
        let before = fs::read_to_string(&source).expect("read source before");
        let destination = artifact_destination(&root, &artifact);

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let after = fs::read_to_string(&source).expect("read source after");
        let destination_content = fs::read(&destination).expect("read destination");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Applied
        );
        assert!(result.blockers.is_empty());
        assert_eq!(
            sha256_bytes(&destination_content),
            artifact.manifest.generated_files[0].sha256
        );
        assert_eq!(after, before);
    }

    #[test]
    fn rpg_maker_static_patch_replaces_verifies_and_restores_original_json() {
        let root = temp_root("rpg_patch_lifecycle");
        let (cache, job, report) = create_rpg_job_for_root(&root);
        let source = root.join("www/data/Map001.json");
        let before = fs::read_to_string(&source).expect("read source before");
        let output_root = root.join("kotone_staging");
        let unit_results = vec![accepted_result_for_unit(
            &job.frozen_units[0],
            format!("Translated {}", job.frozen_units[0].frozen_text),
            TranslationUnitTranslationState::Accepted,
        )];

        let artifact = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &artifact_options(output_root.clone()),
            )
            .expect("build RPG artifact")
            .artifact
            .expect("RPG artifact");
        let staged_content = fs::read_to_string(&artifact.artifact_path).expect("read staged");
        assert_eq!(artifact.manifest.generated_files.len(), 1);
        assert_eq!(
            artifact.manifest.generated_files[0].relative_path,
            "www/data/Map001.json"
        );
        assert!(staged_content.contains("Translated Hello there."));
        assert!(staged_content.contains("Please talk to the angel on the left."));

        let dry_run = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::DryRun,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("dry run RPG operation");
        assert_eq!(
            dry_run.status,
            TranslationJobStaticPatchOperationStatus::Ready
        );
        assert_eq!(
            fs::read_to_string(&source).expect("read after dry-run"),
            before
        );

        let apply = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply RPG operation");
        assert_eq!(
            apply.status,
            TranslationJobStaticPatchOperationStatus::Applied
        );
        let marker_path = root
            .join(STATIC_GAME_MARKER_DIR)
            .join(STATIC_GAME_MARKER_FILENAME);
        let applied_marker = apply.game_marker.as_ref().expect("applied game marker");
        assert_eq!(
            applied_marker.operation_status,
            TranslationJobStaticPatchOperationStatus::Applied
        );
        assert_eq!(applied_marker.generated_file_count, 1);
        assert_eq!(applied_marker.executable_path, Some(root.join("Game.exe")));
        assert!(marker_path.exists());
        let marker_from_disk: TranslationJobStaticPatchGameMarker =
            serde_json::from_str(&fs::read_to_string(&marker_path).expect("read marker"))
                .expect("parse marker");
        assert_eq!(
            marker_from_disk.operation_status,
            TranslationJobStaticPatchOperationStatus::Applied
        );
        let after_apply = fs::read_to_string(&source).expect("read after apply");
        assert_ne!(after_apply, before);
        assert!(after_apply.contains("Translated Hello there."));

        let applied_report = scan_rpg(&root);
        let verify = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &applied_report,
                TranslationJobStaticPatchOperation::Verify,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("verify RPG operation");
        assert_eq!(
            verify.status,
            TranslationJobStaticPatchOperationStatus::Verified
        );
        let verified_marker = verify.game_marker.as_ref().expect("verified game marker");
        assert_eq!(
            verified_marker.operation_status,
            TranslationJobStaticPatchOperationStatus::Verified
        );
        let marker_from_disk: TranslationJobStaticPatchGameMarker =
            serde_json::from_str(&fs::read_to_string(&marker_path).expect("read verified marker"))
                .expect("parse verified marker");
        assert_eq!(
            marker_from_disk.operation_status,
            TranslationJobStaticPatchOperationStatus::Verified
        );

        let remove = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &applied_report,
                TranslationJobStaticPatchOperation::Remove,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("remove RPG operation");
        let after_remove = fs::read_to_string(&source).expect("read after remove");

        assert_eq!(
            remove.status,
            TranslationJobStaticPatchOperationStatus::Removed
        );
        let removed_marker = remove.game_marker.as_ref().expect("removed game marker");
        assert_eq!(
            removed_marker.operation_status,
            TranslationJobStaticPatchOperationStatus::Removed
        );
        let marker_from_disk: TranslationJobStaticPatchGameMarker =
            serde_json::from_str(&fs::read_to_string(&marker_path).expect("read removed marker"))
                .expect("parse removed marker");
        assert_eq!(
            marker_from_disk.operation_status,
            TranslationJobStaticPatchOperationStatus::Removed
        );
        assert_eq!(after_remove, before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rpg_maker_static_patch_preserves_utf8_bom_and_restores_original_bytes() {
        let root = temp_root("rpg_patch_lifecycle_bom");
        write_file(
            &root.join("www/data/Map001.json"),
            "\u{feff}{\"events\":[null,{\"pages\":[{\"list\":[{\"code\":401,\"parameters\":[\"Hello there.\"]}]}]}]}",
        );
        let report = scan_rpg(&root);
        let draft = draft(&report);
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft)
            .expect("create RPG translation job");
        let source = root.join("www/data/Map001.json");
        let before = fs::read(&source).expect("read source before");
        assert_eq!(&before[..3], &[0xEF, 0xBB, 0xBF]);
        let output_root = root.join("kotone_staging");
        let unit_results = vec![accepted_result_for_unit(
            &job.frozen_units[0],
            "Translated Hello there.".to_string(),
            TranslationUnitTranslationState::Accepted,
        )];

        let artifact = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &artifact_options(output_root.clone()),
            )
            .expect("build RPG artifact")
            .artifact
            .expect("RPG artifact");
        let staged_bytes = fs::read(&artifact.artifact_path).expect("read staged bytes");
        assert_eq!(&staged_bytes[..3], &[0xEF, 0xBB, 0xBF]);

        let apply = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply RPG operation");
        assert_eq!(
            apply.status,
            TranslationJobStaticPatchOperationStatus::Applied
        );

        let applied_report = scan_rpg(&root);
        let remove = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &applied_report,
                TranslationJobStaticPatchOperation::Remove,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("remove RPG operation");
        let after_remove = fs::read(&source).expect("read after remove");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            remove.status,
            TranslationJobStaticPatchOperationStatus::Removed
        );
        assert_eq!(after_remove, before);
    }

    #[test]
    fn static_patch_apply_refuses_manifest_path_escape() {
        let absolute_escape_path = std::env::temp_dir()
            .join("kotone_static_patch_abs_escape.rpy")
            .to_string_lossy()
            .to_string();
        for generated_path in ["../escape.rpy".to_string(), absolute_escape_path] {
            let root = temp_root("patch_path_escape");
            let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
            let escape_path = root.join("escape.rpy");
            let mut manifest = artifact.manifest.clone();
            manifest.generated_files[0].relative_path = generated_path;
            write_artifact_manifest(&artifact.output_root, &manifest);

            let result = cache
                .run_static_patch_artifact_operation(
                    &job.job_id,
                    &report,
                    TranslationJobStaticPatchOperation::Apply,
                    &patch_options(artifact.output_root.clone(), root.clone()),
                )
                .expect("apply operation");
            let _ = fs::remove_dir_all(&root);

            assert_eq!(
                result.status,
                TranslationJobStaticPatchOperationStatus::Blocked
            );
            assert!(has_blocker(
                &result.blockers,
                "manifest_generated_path_invalid"
            ));
            assert!(!escape_path.exists());
        }
    }

    #[test]
    fn static_patch_apply_refuses_non_kotone_manifest_ownership() {
        let root = temp_root("patch_bad_owner");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        let mut manifest = artifact.manifest.clone();
        manifest.ownership_marker = "not_kotone".to_string();
        write_artifact_manifest(&artifact.output_root, &manifest);

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let destination_exists = destination.exists();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(&result.blockers, "manifest_ownership_invalid"));
        assert!(!destination_exists);
    }

    #[test]
    fn static_patch_apply_refuses_manifest_target_language_or_file_ownership_mismatch() {
        let root = temp_root("patch_language_ownership_mismatch");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        let mut manifest = artifact.manifest.clone();
        manifest.target_language = "en".to_string();
        manifest.generated_files[0].kotone_owned = false;
        write_artifact_manifest(&artifact.output_root, &manifest);

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let destination_exists = destination.exists();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(
            &result.blockers,
            "manifest_target_language_mismatch"
        ));
        assert!(has_blocker(
            &result.blockers,
            "manifest_generated_file_not_owned"
        ));
        assert!(!destination_exists);
    }

    #[test]
    fn static_patch_apply_refuses_manifest_job_mismatch() {
        let root = temp_root("patch_job_mismatch");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        let mut manifest = artifact.manifest.clone();
        manifest.job_id = "other_job".to_string();
        write_artifact_manifest(&artifact.output_root, &manifest);

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let destination_exists = destination.exists();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(&result.blockers, "manifest_job_mismatch"));
        assert!(!destination_exists);
    }
    #[test]
    fn static_patch_apply_refuses_unowned_destination_conflict() {
        let root = temp_root("patch_conflict");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        write_file(&destination, "manual translation tree content");

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let destination_after = fs::read_to_string(&destination).expect("read destination after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(
            &result.blockers,
            "destination_conflict_unowned"
        ));
        assert_eq!(destination_after, "manual translation tree content");
    }

    #[test]
    fn static_patch_verify_passes_when_destination_hash_matches_manifest() {
        let root = temp_root("patch_verify_ok");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Verify,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("verify operation");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Verified
        );
        assert!(result.blockers.is_empty());
        assert!(result.hashes_checked.iter().any(|check| check.matched));
    }

    #[test]
    fn static_patch_verify_blocks_missing_destination() {
        let root = temp_root("patch_verify_missing");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Verify,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("verify operation");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(&result.blockers, "destination_missing"));
    }

    #[test]
    fn static_patch_verify_blocks_changed_destination_hash() {
        let root = temp_root("patch_verify_changed");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let destination = artifact_destination(&root, &artifact);
        write_file(&destination, "changed translated artifact");

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Verify,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("verify operation");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(&result.blockers, "destination_hash_mismatch"));
    }

    #[test]
    fn static_patch_apply_blocks_before_writing_when_marker_dir_is_a_file() {
        let root = temp_root("patch_marker_dir_file");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        write_file(&root.join(STATIC_GAME_MARKER_DIR), "not a directory");

        let results = [
            TranslationJobStaticPatchOperation::DryRun,
            TranslationJobStaticPatchOperation::Apply,
        ]
        .map(|operation| {
            cache
                .run_static_patch_artifact_operation(
                    &job.job_id,
                    &report,
                    operation,
                    &patch_options(artifact.output_root.clone(), root.clone()),
                )
                .expect("patch operation")
        });
        let destination_exists = destination.exists();
        let _ = fs::remove_dir_all(&root);

        for result in results {
            assert_eq!(
                result.status,
                TranslationJobStaticPatchOperationStatus::Blocked
            );
            assert!(
                has_blocker(&result.blockers, "game_marker_path_blocked"),
                "{result:#?}"
            );
            assert!(result.game_marker.is_none());
        }
        assert!(!destination_exists);
    }

    #[test]
    fn static_patch_apply_blocks_before_writing_when_foreign_marker_exists() {
        let root = temp_root("patch_foreign_marker");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        let marker_path = static_patch_game_marker_path(&root);
        let foreign_marker = "{\"ownership_marker\":\"another_tool\"}\n";
        write_file(&marker_path, foreign_marker);

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let destination_exists = destination.exists();
        let marker_after = fs::read_to_string(&marker_path).expect("read foreign marker");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(
            has_blocker(&result.blockers, "game_marker_ownership_invalid"),
            "{result:#?}"
        );
        assert!(!destination_exists);
        assert_eq!(marker_after, foreign_marker);
    }

    #[test]
    fn static_patch_apply_blocks_while_another_jobs_patch_is_applied() {
        let root = temp_root("patch_other_job_marker");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        let options = patch_options(artifact.output_root.clone(), root.clone());
        let run = |operation| {
            cache
                .run_static_patch_artifact_operation(&job.job_id, &report, operation, &options)
                .expect("patch operation")
        };
        run(TranslationJobStaticPatchOperation::Apply);
        run(TranslationJobStaticPatchOperation::Remove);
        let mut other_marker = read_static_patch_game_marker(&root)
            .expect("read marker")
            .expect("marker exists");
        other_marker.job_id = "job_other".to_string();
        let write_other_marker = |status| {
            let marker = TranslationJobStaticPatchGameMarker {
                operation_status: status,
                ..other_marker.clone()
            };
            write_file(
                &static_patch_game_marker_path(&root),
                &serde_json::to_string_pretty(&marker).expect("marker json"),
            );
        };

        write_other_marker(TranslationJobStaticPatchOperationStatus::Applied);
        let blocked_dry_run = run(TranslationJobStaticPatchOperation::DryRun);
        let blocked_apply = run(TranslationJobStaticPatchOperation::Apply);
        let destination_after_blocked_apply = destination.exists();
        write_other_marker(TranslationJobStaticPatchOperationStatus::Verified);
        let blocked_after_verify = run(TranslationJobStaticPatchOperation::Apply);
        write_other_marker(TranslationJobStaticPatchOperationStatus::Removed);
        let apply_after_remove = run(TranslationJobStaticPatchOperation::Apply);
        let _ = fs::remove_dir_all(&root);

        for blocked in [&blocked_dry_run, &blocked_apply, &blocked_after_verify] {
            assert_eq!(
                blocked.status,
                TranslationJobStaticPatchOperationStatus::Blocked
            );
            assert!(
                has_blocker(&blocked.blockers, "existing_patch_from_other_job"),
                "{blocked:#?}"
            );
            assert!(blocked.game_marker.is_none());
        }
        assert!(!destination_after_blocked_apply);
        assert_eq!(
            apply_after_remove.status,
            TranslationJobStaticPatchOperationStatus::Applied,
            "{apply_after_remove:#?}"
        );
        assert_eq!(
            apply_after_remove
                .game_marker
                .expect("marker written")
                .job_id,
            job.job_id
        );
    }

    #[test]
    fn static_patch_blocked_verify_marks_existing_marker_blocked() {
        let root = temp_root("patch_verify_marker_blocked");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let apply = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        assert_eq!(
            apply.status,
            TranslationJobStaticPatchOperationStatus::Applied
        );
        write_file(
            &artifact_destination(&root, &artifact),
            "changed translated artifact",
        );

        let verify = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Verify,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("verify operation");
        let marker_from_disk = read_static_patch_game_marker(&root)
            .expect("read marker")
            .expect("marker exists");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            verify.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(&verify.blockers, "destination_hash_mismatch"));
        assert!(!has_blocker(&verify.blockers, "game_marker_write_failed"));
        assert_eq!(
            marker_from_disk.operation_status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert_eq!(marker_from_disk.job_id, job.job_id);
    }

    #[test]
    fn static_patch_verify_accepts_own_translation_tree_but_blocks_added_files() {
        let root = temp_root("patch_verify_own_tree");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let options = patch_options(artifact.output_root.clone(), root.clone());
        let verify_with_rescan = || {
            cache
                .run_static_patch_artifact_operation(
                    &job.job_id,
                    &scan(&root),
                    TranslationJobStaticPatchOperation::Verify,
                    &options,
                )
                .expect("verify operation")
        };
        cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &options,
            )
            .expect("apply operation");

        let own_tree_verify = verify_with_rescan();
        write_file(
            &root.join("game/tl/th/manual.rpy"),
            "translate th strings:\n",
        );
        let mixed_tree_verify = verify_with_rescan();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            own_tree_verify.status,
            TranslationJobStaticPatchOperationStatus::Verified,
            "{own_tree_verify:#?}"
        );
        assert_eq!(
            mixed_tree_verify.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(
            &mixed_tree_verify.blockers,
            "readiness_report_changed"
        ));
    }

    #[test]
    fn static_patch_verify_and_remove_proceed_after_job_turns_stale() {
        let root = temp_root("patch_stale_job_verify_remove");
        let (cache, job, report) = create_rpg_job_for_root(&root);
        let source = root.join("www/data/Map001.json");
        let before = fs::read_to_string(&source).expect("read source before");
        let unit_results = vec![accepted_result_for_unit(
            &job.frozen_units[0],
            format!("Translated {}", job.frozen_units[0].frozen_text),
            TranslationUnitTranslationState::Accepted,
        )];
        let artifact = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &unit_results,
                &artifact_options(root.join("kotone_staging")),
            )
            .expect("build RPG artifact")
            .artifact
            .expect("RPG artifact");
        let options = patch_options(artifact.output_root.clone(), root.clone());
        let apply = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &options,
            )
            .expect("apply operation");
        assert_eq!(
            apply.status,
            TranslationJobStaticPatchOperationStatus::Applied
        );
        let applied_report = scan_rpg(&root);
        let resume = cache
            .check_translation_job_resume(&job.job_id, &applied_report)
            .expect("resume check after apply");
        assert_eq!(
            resume.job.job_state,
            TranslationJobState::StaleSourceChanged
        );

        let verify = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &applied_report,
                TranslationJobStaticPatchOperation::Verify,
                &options,
            )
            .expect("verify operation");
        let remove = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &scan_rpg(&root),
                TranslationJobStaticPatchOperation::Remove,
                &options,
            )
            .expect("remove operation");
        let after_remove = fs::read_to_string(&source).expect("read source after remove");
        let marker_from_disk = read_static_patch_game_marker(&root)
            .expect("read marker")
            .expect("marker exists");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            verify.status,
            TranslationJobStaticPatchOperationStatus::Verified,
            "{verify:#?}"
        );
        assert_eq!(
            remove.status,
            TranslationJobStaticPatchOperationStatus::Removed,
            "{remove:#?}"
        );
        assert_eq!(after_remove, before);
        assert_eq!(marker_from_disk.job_id, job.job_id);
        assert_eq!(
            marker_from_disk.operation_status,
            TranslationJobStaticPatchOperationStatus::Removed
        );
    }

    #[test]
    fn static_patch_remove_deletes_only_matching_manifest_owned_file() {
        let root = temp_root("patch_remove");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let source = root.join("game/script.rpy");
        let before = fs::read_to_string(&source).expect("read source before");
        let unrelated_translation = root.join("game/tl/None/common.rpym");
        write_file(&unrelated_translation, "translate None strings:\n");
        cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let destination = artifact_destination(&root, &artifact);

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Remove,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("remove operation");
        let after = fs::read_to_string(&source).expect("read source after");
        let destination_exists = destination.exists();
        let target_tree_exists = root.join("game/tl/th").exists();
        let unrelated_translation_exists = unrelated_translation.exists();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Removed
        );
        assert!(result.blockers.is_empty());
        assert!(!destination_exists);
        assert!(!target_tree_exists);
        assert!(unrelated_translation_exists);
        assert_eq!(after, before);
    }

    #[test]
    fn static_patch_remove_refuses_changed_destination_hash() {
        let root = temp_root("patch_remove_changed");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("apply operation");
        let destination = artifact_destination(&root, &artifact);
        write_file(&destination, "changed translated artifact");

        let result = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Remove,
                &patch_options(artifact.output_root.clone(), root.clone()),
            )
            .expect("remove operation");
        let destination_after = fs::read_to_string(&destination).expect("read destination after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(&result.blockers, "destination_hash_mismatch"));
        assert_eq!(destination_after, "changed translated artifact");
    }

    #[test]
    fn static_patch_operations_block_source_drift_before_file_changes() {
        for operation in [
            TranslationJobStaticPatchOperation::DryRun,
            TranslationJobStaticPatchOperation::Apply,
            TranslationJobStaticPatchOperation::Verify,
        ] {
            let root = temp_root("patch_source_drift");
            let (cache, job, _report, artifact) = build_static_artifact_fixture(&root);
            write_file(
                &root.join("game/script.rpy"),
                "label start:\n    e \"Changed [name].\"\n",
            );
            let mut changed_report = scan(&root);
            changed_report.readiness_state = TranslationReadinessState::ReadyForProject;

            let result = cache
                .run_static_patch_artifact_operation(
                    &job.job_id,
                    &changed_report,
                    operation,
                    &patch_options(artifact.output_root.clone(), root.clone()),
                )
                .expect("patch operation");
            let _ = fs::remove_dir_all(&root);

            assert_eq!(
                result.status,
                TranslationJobStaticPatchOperationStatus::Blocked
            );
            assert!(has_blocker(&result.blockers, "source_fingerprint_changed"));
        }
    }

    #[test]
    fn static_patch_operations_block_readiness_drift_before_file_changes() {
        for operation in [
            TranslationJobStaticPatchOperation::DryRun,
            TranslationJobStaticPatchOperation::Apply,
            TranslationJobStaticPatchOperation::Verify,
        ] {
            let root = temp_root("patch_readiness_drift");
            let (cache, job, _report, artifact) = build_static_artifact_fixture(&root);
            write_file(
                &root.join("game/tl/th/manual.rpy"),
                "translate th strings:\n    old \"Hello [name].\"\n    new \"Manual\"\n",
            );
            let changed_report = scan(&root);

            let result = cache
                .run_static_patch_artifact_operation(
                    &job.job_id,
                    &changed_report,
                    operation,
                    &patch_options(artifact.output_root.clone(), root.clone()),
                )
                .expect("patch operation");
            let _ = fs::remove_dir_all(&root);

            assert_eq!(
                result.status,
                TranslationJobStaticPatchOperationStatus::Blocked
            );
            assert!(has_blocker(&result.blockers, "readiness_report_changed"));
        }
    }

    #[test]
    fn static_patch_operations_block_non_ready_job_before_manifest_or_file_changes() {
        for operation in [
            TranslationJobStaticPatchOperation::DryRun,
            TranslationJobStaticPatchOperation::Apply,
        ] {
            let root = temp_root("patch_non_ready");
            write_basic_source(&root);
            let report = scan(&root);
            let draft = draft(&report);
            let cache = cache();
            let job = cache
                .create_translation_job_from_project(&report, &draft)
                .expect("create blocked translation job");
            let artifact_root = root.join("kotone_staging");

            let result = cache
                .run_static_patch_artifact_operation(
                    &job.job_id,
                    &report,
                    operation,
                    &patch_options(artifact_root, root.clone()),
                )
                .expect("patch operation");
            let _ = fs::remove_dir_all(&root);

            assert_eq!(
                result.status,
                TranslationJobStaticPatchOperationStatus::Blocked
            );
            assert!(has_blocker(&result.blockers, "job_state_not_translatable"));
        }
    }
    #[test]
    fn unchanged_source_fingerprints_allow_resume_state() {
        let root = temp_root("resume_ok");
        let (cache, job, report) = create_job_for_root(&root);
        let resume = cache
            .check_translation_job_resume(&job.job_id, &report)
            .expect("check resume");
        let _ = fs::remove_dir_all(&root);

        assert!(resume.can_resume);
        assert!(resume.blockers.is_empty());
        assert_eq!(
            resume.job.job_state,
            TranslationJobState::ReadyForTranslation
        );
    }

    #[test]
    fn duplicate_existing_job_is_not_silently_overwritten() {
        let root = temp_root("duplicate_job");
        write_basic_source(&root);
        let mut report = scan(&root);
        report.readiness_state = TranslationReadinessState::ReadyForProject;
        let draft = draft(&report);
        let cache = cache();
        let first = cache.create_translation_job_from_project(&report, &draft);
        let second = cache.create_translation_job_from_project(&report, &draft);
        let _ = fs::remove_dir_all(&root);

        assert!(first.is_ok());
        assert_eq!(second.unwrap_err(), TranslationJobError::DuplicateJob);
    }

    #[test]
    fn creating_job_does_not_modify_game_source_files() {
        let root = temp_root("no_source_write");
        let source = write_basic_source(&root);
        let before = fs::read_to_string(&source).expect("read source before");
        let mut report = scan(&root);
        report.readiness_state = TranslationReadinessState::ReadyForProject;
        let draft = draft(&report);
        let cache = cache();
        cache
            .create_translation_job_from_project(&report, &draft)
            .expect("create translation job");
        let after = fs::read_to_string(&source).expect("read source after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(after, before);
    }

    fn file_hash(path: &Path) -> (String, u64) {
        read_file_hash(path)
            .expect("hash file")
            .expect("file exists")
    }

    /// A planned new game file whose staged copy is `artifact_path`.
    fn planned_new_file(
        game_root: &Path,
        relative_path: &str,
        artifact_path: PathBuf,
    ) -> StaticPatchOperationFile {
        let (expected_sha256, byte_len) = read_file_hash(&artifact_path)
            .expect("hash staged file")
            .unwrap_or_default();
        StaticPatchOperationFile {
            relative_path: relative_path.to_string(),
            artifact_path,
            destination_path: game_root.join(relative_path),
            expected_sha256,
            byte_len,
            original_sha256: None,
            original_byte_len: None,
            backup_paths: Vec::new(),
        }
    }

    /// A planned replacement of an existing game file, backed up to `backup_path`.
    fn planned_replacement(
        game_root: &Path,
        relative_path: &str,
        artifact_path: PathBuf,
        backup_path: PathBuf,
        original: &str,
    ) -> StaticPatchOperationFile {
        let (expected_sha256, byte_len) = file_hash(&artifact_path);
        let mut hasher = Sha256::new();
        hasher.update(original.as_bytes());
        StaticPatchOperationFile {
            relative_path: relative_path.to_string(),
            artifact_path,
            destination_path: game_root.join(relative_path),
            expected_sha256,
            byte_len,
            original_sha256: Some(format!("{:x}", hasher.finalize())),
            original_byte_len: Some(original.len() as u64),
            backup_paths: vec![backup_path],
        }
    }

    #[test]
    fn failed_apply_deletes_the_new_files_it_wrote() {
        let root = temp_root("apply_undo_new_files");
        let game_root = root.join("game_root");
        let staged = root.join("staged");
        write_file(&game_root.join("game/script.rpy"), "label start:\n");
        write_file(&staged.join("a.rpy"), "translate th strings:\n");
        let files = [
            planned_new_file(&game_root, "game/tl/th/a.rpy", staged.join("a.rpy")),
            planned_new_file(&game_root, "game/tl/th/b.rpy", staged.join("missing.rpy")),
        ];

        let failure = apply_static_patch_files(&game_root, &files)
            .expect_err("the second file cannot be written");
        let tl_exists = game_root.join("game/tl").exists();
        let source_kept = game_root.join("game/script.rpy").is_file();
        let _ = fs::remove_dir_all(&root);

        assert!(failure.restored);
        assert!(matches!(failure.error, TranslationJobError::Filesystem(_)));
        assert!(!tl_exists, "the written file and its new folders are gone");
        assert!(source_kept);
    }

    #[test]
    fn failed_apply_restores_replaced_files_and_keeps_files_patched_before_it() {
        let root = temp_root("apply_undo_replacements");
        let game_root = root.join("game_root");
        let staged = root.join("staged");
        let original = "{\"original\":1}\n";
        let patched = "{\"translated\":1}\n";
        write_file(&game_root.join("www/data/Map001.json"), original);
        write_file(&game_root.join("www/data/Map002.json"), patched);
        write_file(&staged.join("Map001.json"), patched);
        write_file(&staged.join("Map002.json"), patched);
        let files = [
            planned_replacement(
                &game_root,
                "www/data/Map001.json",
                staged.join("Map001.json"),
                staged.join(".kotone-backup/Map001.json"),
                original,
            ),
            planned_replacement(
                &game_root,
                "www/data/Map002.json",
                staged.join("Map002.json"),
                staged.join(".kotone-backup/Map002.json"),
                original,
            ),
            planned_new_file(
                &game_root,
                "www/data/Extra.json",
                staged.join("missing.json"),
            ),
        ];

        let failure = apply_static_patch_files(&game_root, &files)
            .expect_err("the third file cannot be written");
        let map001 = fs::read_to_string(game_root.join("www/data/Map001.json"));
        let map002 = fs::read_to_string(game_root.join("www/data/Map002.json"));
        let backup = fs::read_to_string(staged.join(".kotone-backup/Map001.json"));
        let _ = fs::remove_dir_all(&root);

        assert!(failure.restored);
        assert_eq!(
            map001.expect("Map001"),
            original,
            "the replaced file is put back"
        );
        assert_eq!(
            map002.expect("Map002"),
            patched,
            "a file patched before this Apply is left as it was"
        );
        assert_eq!(backup.expect("backup"), original);
    }

    #[test]
    fn apply_whose_write_fails_puts_every_changed_file_back_and_writes_no_marker() {
        let root = temp_root("apply_write_fails");
        write_file(
            &root.join("www/data/Map001.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Hello there."]}]}]}]}"#,
        );
        write_file(
            &root.join("www/data/Map002.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Good night."]}]}]}]}"#,
        );
        let report = scan_rpg(&root);
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft(&report))
            .expect("create job");
        let artifact = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &accepted_results_for_job(&job),
                &artifact_options(root.join("kotone_staging")),
            )
            .expect("build")
            .artifact
            .expect("artifact");
        let generated = artifact
            .manifest
            .generated_files
            .iter()
            .map(|file| file.relative_path.clone())
            .collect::<Vec<_>>();
        let map001 = root.join("www/data/Map001.json");
        let map002 = root.join("www/data/Map002.json");
        let before = [
            fs::read(&map001).expect("Map001"),
            fs::read(&map002).expect("Map002"),
        ];
        let set_read_only = |path: &Path, read_only: bool| {
            let mut permissions = fs::metadata(path).expect("metadata").permissions();
            permissions.set_readonly(read_only);
            fs::set_permissions(path, permissions).expect("set permissions");
        };
        set_read_only(&map002, true);

        let result = cache.run_static_patch_artifact_operation(
            &job.job_id,
            &report,
            TranslationJobStaticPatchOperation::Apply,
            &patch_options(artifact.output_root.clone(), root.clone()),
        );
        let after = [
            fs::read(&map001).expect("Map001"),
            fs::read(&map002).expect("Map002"),
        ];
        let map001_backed_up = root.join(".kotone/backup/www/data/Map001.json").is_file();
        let marker_written = static_patch_game_marker_path(&root).exists();
        set_read_only(&map002, false);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            generated,
            ["www/data/Map001.json", "www/data/Map002.json"],
            "Map001 is written before Map002 fails"
        );
        let result = result.expect("a failed write is reported as a result");
        assert_eq!(
            result.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert_eq!(result.blockers.len(), 1, "{result:#?}");
        assert_eq!(result.blockers[0].code, APPLY_FAILED_RESTORED_BLOCKER);
        assert!(map001_backed_up, "Map001 was replaced before the failure");
        assert_eq!(
            after, before,
            "every game file is back to its original bytes"
        );
        assert!(result.game_marker.is_none());
        assert!(!marker_written);
    }

    fn marker_context<'a>(
        root: &'a Path,
        job: &'a TranslationJob,
        artifact: &'a TranslationJobStaticArtifact,
    ) -> StaticPatchGameMarkerContext<'a> {
        StaticPatchGameMarkerContext {
            game_root: root,
            job,
            manifest: &artifact.manifest,
            executable_path: None,
            executable_sha256: None,
            manifest_sha256: "manifest-test".to_string(),
            backup_paths: Vec::new(),
        }
    }

    #[test]
    fn a_failed_apply_restores_the_previous_marker_or_keeps_the_patch_recorded() {
        let root = temp_root("apply_failure_record");
        let (_cache, job, _report, artifact) = build_static_artifact_fixture(&root);
        let context = marker_context(&root, &job, &artifact);
        let failure = |restored| StaticPatchApplyFailure {
            error: TranslationJobError::Filesystem("disk full".to_string()),
            restored,
        };
        let applied = context.marker(TranslationJobStaticPatchOperationStatus::Applied);
        let previous = TranslationJobStaticPatchGameMarker {
            job_id: "job_earlier".to_string(),
            ..context.marker(TranslationJobStaticPatchOperationStatus::Removed)
        };
        let record = |restored, previous: Option<TranslationJobStaticPatchGameMarker>| {
            let mut blockers = Vec::new();
            write_static_patch_game_marker(&root, applied.clone(), &mut blockers)
                .expect("Apply records its patch first");
            let marker = record_static_patch_apply_failure(
                &failure(restored),
                &root,
                applied.clone(),
                previous,
                &mut blockers,
            );
            let on_disk = read_static_patch_game_marker(&root).expect("read marker");
            (marker, on_disk, blockers)
        };

        let (no_marker, no_marker_on_disk, no_marker_blockers) = record(true, None);
        let marker_dir_left = root.join(STATIC_GAME_MARKER_DIR).exists();
        let (earlier, earlier_on_disk, earlier_blockers) = record(true, Some(previous.clone()));
        let (partial, partial_on_disk, partial_blockers) = record(false, Some(previous.clone()));
        let _ = fs::remove_dir_all(&root);

        assert_eq!(no_marker, None);
        assert_eq!(
            no_marker_on_disk, None,
            "a folder without a marker gets none"
        );
        assert!(!marker_dir_left, "the marker folder Apply created is gone");
        assert_eq!(no_marker_blockers.len(), 1);
        assert_eq!(no_marker_blockers[0].code, APPLY_FAILED_RESTORED_BLOCKER);
        assert!(no_marker_blockers[0].reason.contains("disk full"));

        assert_eq!(earlier.as_ref(), Some(&previous));
        assert_eq!(
            earlier_on_disk,
            Some(previous),
            "the earlier marker is back"
        );
        assert_eq!(earlier_blockers.len(), 1);

        assert_eq!(partial_blockers.len(), 1);
        assert_eq!(partial_blockers[0].code, APPLY_FAILED_NOT_RESTORED_BLOCKER);
        assert!(partial_blockers[0].reason.contains("disk full"));
        assert_eq!(partial.as_ref(), Some(&applied), "the patch stays recorded");
        assert_eq!(partial_on_disk, Some(applied));
    }

    #[test]
    fn an_apply_whose_marker_cannot_be_written_changes_no_game_file() {
        let root = temp_root("apply_marker_unwritable");
        let (_cache, job, _report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        let planned = [planned_new_file(
            &root,
            &artifact.manifest.generated_files[0].relative_path,
            artifact.artifact_path.clone(),
        )];
        write_file(
            &root.join(STATIC_GAME_MARKER_DIR),
            "a file where the marker folder goes",
        );
        let context = marker_context(&root, &job, &artifact);

        let mut blockers = Vec::new();
        let (status, marker) =
            apply_static_patch_with_marker(&planned, &context, None, &mut blockers);
        let destination_written = destination.exists();
        let _ = fs::remove_dir_all(&root);

        assert_eq!(status, TranslationJobStaticPatchOperationStatus::Blocked);
        assert_eq!(marker, None);
        assert!(
            has_blocker(&blockers, GAME_MARKER_WRITE_FAILED_BLOCKER),
            "{blockers:#?}"
        );
        assert!(
            !destination_written,
            "no game file is written before the patch is recorded"
        );
    }

    #[test]
    fn a_failed_apply_puts_the_earlier_marker_back() {
        let root = temp_root("apply_marker_put_back");
        let (_cache, job, _report, artifact) = build_static_artifact_fixture(&root);
        let destination = artifact_destination(&root, &artifact);
        // A folder in the destination's place makes the write fail before any file changes.
        fs::create_dir_all(&destination).expect("block the destination");
        let planned = [planned_new_file(
            &root,
            &artifact.manifest.generated_files[0].relative_path,
            artifact.artifact_path.clone(),
        )];
        let context = marker_context(&root, &job, &artifact);
        let previous = context.marker(TranslationJobStaticPatchOperationStatus::Removed);
        write_static_patch_game_marker(&root, previous.clone(), &mut Vec::new())
            .expect("an earlier marker");

        let mut blockers = Vec::new();
        let (status, marker) = apply_static_patch_with_marker(
            &planned,
            &context,
            Some(previous.clone()),
            &mut blockers,
        );
        let on_disk = read_static_patch_game_marker(&root).expect("read marker");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(status, TranslationJobStaticPatchOperationStatus::Blocked);
        assert!(
            has_blocker(&blockers, APPLY_FAILED_RESTORED_BLOCKER),
            "{blockers:#?}"
        );
        assert_eq!(marker.as_ref(), Some(&previous));
        assert_eq!(on_disk, Some(previous), "the earlier marker is put back");
    }

    #[test]
    fn only_markers_whose_patch_may_be_in_the_game_hold_an_applied_patch() {
        let root = temp_root("marker_holds_patch");
        let (_cache, job, _report, artifact) = build_static_artifact_fixture(&root);
        let context = marker_context(&root, &job, &artifact);
        let _ = fs::remove_dir_all(&root);
        use TranslationJobStaticPatchOperationStatus as Status;

        for (status, holds) in [
            (Status::Applied, true),
            (Status::Verified, true),
            (Status::Blocked, true),
            (Status::Removed, false),
            (Status::Ready, false),
        ] {
            assert_eq!(
                static_patch_marker_holds_applied_patch(&context.marker(status)),
                holds,
                "{status:?}"
            );
        }
    }

    #[test]
    fn remove_deletes_the_script_renpy_compiled_and_runs_after_the_game_was_played() {
        let root = temp_root("patch_remove_rpyc");
        let (cache, job, _report, artifact) = build_static_artifact_fixture(&root);
        let options = patch_options(artifact.output_root.clone(), root.clone());
        let run = |operation| {
            cache
                .run_static_patch_artifact_operation(&job.job_id, &scan(&root), operation, &options)
                .expect("patch operation")
        };
        let destination = artifact_destination(&root, &artifact);
        run(TranslationJobStaticPatchOperation::Apply);
        let compiled = renpy_compiled_script_path(&destination).expect("compiled path");
        write_file(&compiled, "compiled by Ren'Py when the game runs");

        let verify = run(TranslationJobStaticPatchOperation::Verify);
        let remove = run(TranslationJobStaticPatchOperation::Remove);
        let target_tree_exists = root.join("game/tl").exists();
        let _ = fs::remove_dir_all(&root);

        assert!(compiled.to_string_lossy().ends_with(".rpyc"));
        assert_eq!(
            verify.status,
            TranslationJobStaticPatchOperationStatus::Verified,
            "{verify:#?}"
        );
        assert_eq!(
            remove.status,
            TranslationJobStaticPatchOperationStatus::Removed,
            "{remove:#?}"
        );
        assert!(
            !target_tree_exists,
            "the script, its compiled copy and their folders are gone"
        );
    }

    #[test]
    fn remove_finishes_a_removal_that_stopped_partway_or_was_not_recorded() {
        let root = temp_root("patch_remove_again");
        write_file(
            &root.join("www/data/Map001.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Hello there."]}]}]}]}"#,
        );
        write_file(
            &root.join("www/data/Map002.json"),
            r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Good night."]}]}]}]}"#,
        );
        let report = scan_rpg(&root);
        let cache = cache();
        let job = cache
            .create_translation_job_from_project(&report, &draft(&report))
            .expect("create job");
        let artifact = cache
            .build_static_patch_artifact(
                &job.job_id,
                &report,
                &accepted_results_for_job(&job),
                &artifact_options(root.join("kotone_staging")),
            )
            .expect("build")
            .artifact
            .expect("artifact");
        let options = patch_options(artifact.output_root.clone(), root.clone());
        let run = |operation| {
            cache
                .run_static_patch_artifact_operation(
                    &job.job_id,
                    &scan_rpg(&root),
                    operation,
                    &options,
                )
                .expect("patch operation")
        };
        let maps = ["www/data/Map001.json", "www/data/Map002.json"].map(|path| root.join(path));
        let originals = maps
            .clone()
            .map(|path| fs::read(path).expect("original map"));
        let map002_backup = root.join(".kotone/backup/www/data/Map002.json");
        assert_eq!(
            run(TranslationJobStaticPatchOperation::Apply).status,
            TranslationJobStaticPatchOperationStatus::Applied
        );
        let held_backup = artifact.output_root.join("held-backup.json");
        fs::rename(&map002_backup, &held_backup).expect("hold the second backup");

        let stopped = run(TranslationJobStaticPatchOperation::Remove);
        let marker_after_stop = read_static_patch_game_marker(&root)
            .expect("marker")
            .expect("marker");
        let map001_after_stop = fs::read(&maps[0]).expect("Map001");
        fs::rename(&held_backup, &map002_backup).expect("put the backup back");
        let finished = run(TranslationJobStaticPatchOperation::Remove);
        let after = maps.clone().map(|path| fs::read(path).expect("map after"));
        let marker_after_finish = read_static_patch_game_marker(&root)
            .expect("marker")
            .expect("marker");
        // A Remove that restored every file but could not record it leaves the old marker.
        write_static_patch_game_marker(&root, marker_after_stop.clone(), &mut Vec::new())
            .expect("an unrecorded removal");
        let unrecorded = run(TranslationJobStaticPatchOperation::Remove);
        let marker_after_unrecorded = read_static_patch_game_marker(&root)
            .expect("marker")
            .expect("marker");
        let nothing_recorded = run(TranslationJobStaticPatchOperation::Remove);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            stopped.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(
            has_blocker(&stopped.blockers, REMOVE_BACKUP_MISSING_BLOCKER),
            "{stopped:#?}"
        );
        assert_eq!(
            map001_after_stop, originals[0],
            "Map001 was restored before the stop"
        );
        assert!(
            static_patch_marker_holds_applied_patch(&marker_after_stop),
            "the patch stays recorded, so Remove can run again"
        );
        assert_eq!(
            finished.status,
            TranslationJobStaticPatchOperationStatus::Removed,
            "{finished:#?}"
        );
        assert_eq!(after, originals);
        assert_eq!(
            marker_after_finish.operation_status,
            TranslationJobStaticPatchOperationStatus::Removed
        );
        assert_eq!(
            unrecorded.status,
            TranslationJobStaticPatchOperationStatus::Removed,
            "{unrecorded:#?}"
        );
        assert_eq!(
            marker_after_unrecorded.operation_status,
            TranslationJobStaticPatchOperationStatus::Removed
        );
        assert_eq!(
            nothing_recorded.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(&nothing_recorded.blockers, "patch_not_applied"));
    }

    #[test]
    fn remove_refuses_while_another_jobs_patch_is_recorded() {
        let root = temp_root("patch_remove_other_job");
        let (cache, job, report, artifact) = build_static_artifact_fixture(&root);
        let options = patch_options(artifact.output_root.clone(), root.clone());
        cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Apply,
                &options,
            )
            .expect("apply");
        let mut other = read_static_patch_game_marker(&root)
            .expect("marker")
            .expect("marker");
        other.job_id = "job_other".to_string();
        write_static_patch_game_marker(&root, other.clone(), &mut Vec::new())
            .expect("other marker");

        let remove = cache
            .run_static_patch_artifact_operation(
                &job.job_id,
                &report,
                TranslationJobStaticPatchOperation::Remove,
                &options,
            )
            .expect("remove");
        let destination_kept = artifact_destination(&root, &artifact).exists();
        let marker = read_static_patch_game_marker(&root).expect("marker");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            remove.status,
            TranslationJobStaticPatchOperationStatus::Blocked
        );
        assert!(has_blocker(
            &remove.blockers,
            "existing_patch_from_other_job"
        ));
        assert!(destination_kept);
        assert_eq!(marker, Some(other), "the other job's record is kept");
    }
}
