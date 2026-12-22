//! Persistent game library profiles for K2.2.
//!
//! Profiles live in the existing Kotone SQLite database. This module owns the
//! profile domain, validation, matching, and SQL repository logic; callers pass
//! the already-configured connection from `TranslationCache`.

use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreferredDeliveryMode {
    Auto,
    StaticPatch,
    GameBridge,
    Overlay,
}

impl PreferredDeliveryMode {
    fn as_db(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::StaticPatch => "static_patch",
            Self::GameBridge => "game_bridge",
            Self::Overlay => "overlay",
        }
    }

    fn from_db_lossy(value: &str) -> (Self, Option<String>) {
        match value {
            "auto" => (Self::Auto, None),
            "static_patch" => (Self::StaticPatch, None),
            "game_bridge" => (Self::GameBridge, None),
            "overlay" => (Self::Overlay, None),
            other => (
                Self::Auto,
                Some(format!(
                    "Invalid preferred delivery mode '{}' was replaced with auto",
                    other
                )),
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallationStatus {
    Available,
    Missing,
    RelinkRequired,
}

impl InstallationStatus {
    fn as_db(self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Missing => "missing",
            Self::RelinkRequired => "relink_required",
        }
    }

    fn from_db_lossy(value: &str) -> Self {
        match value {
            "available" => Self::Available,
            "missing" => Self::Missing,
            "relink_required" => Self::RelinkRequired,
            _ => Self::RelinkRequired,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    ExactMatch,
    ProbableUpdatedExecutable,
    RelinkRequired,
    NoMatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ProfileError {
    DuplicateIdentity,
    InvalidDeliveryMode,
    InvalidInput,
    NotFound,
    StaleRevision,
    RelinkConflict,
    DatabaseBusy,
    Database(String),
}

impl ProfileError {
    pub fn to_client_message(&self) -> String {
        match self {
            Self::DuplicateIdentity => {
                "A game profile for this installation already exists [PROFILE_DUPLICATE]"
                    .to_string()
            }
            Self::InvalidDeliveryMode => {
                "Preferred delivery mode is not allowed for this profile [PROFILE_MODE_INVALID]"
                    .to_string()
            }
            Self::InvalidInput => "Game profile input is invalid [PROFILE_INPUT_INVALID]".to_string(),
            Self::NotFound => "Game profile was not found [PROFILE_NOT_FOUND]".to_string(),
            Self::StaleRevision => {
                "Game profile changed before this operation completed [PROFILE_STALE]"
                    .to_string()
            }
            Self::RelinkConflict => {
                "Selected installation conflicts with the existing profile [PROFILE_RELINK_CONFLICT]"
                    .to_string()
            }
            Self::DatabaseBusy => {
                "Profile database is temporarily busy; please retry [PROFILE_DB_BUSY]".to_string()
            }
            Self::Database(_) => "Profile database operation failed [PROFILE_DB_ERROR]".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameProfile {
    pub profile_id: String,
    pub display_name: String,
    pub canonical_installation_path: String,
    pub canonical_executable_path: Option<String>,
    pub executable_filename: Option<String>,
    pub engine: String,
    pub engine_confidence: String,
    pub safety_classification: String,
    pub capability_static_patch: String,
    pub capability_game_bridge: String,
    pub capability_overlay: String,
    pub executable_architecture: Option<String>,
    pub executable_file_size: Option<u64>,
    pub executable_last_modified_unix_secs: Option<u64>,
    pub executable_sha256: Option<String>,
    pub analysis_id: String,
    pub analysis_fingerprint: String,
    pub preferred_delivery_mode: PreferredDeliveryMode,
    pub source_language_override: Option<String>,
    pub installation_status: InstallationStatus,
    pub user_notes: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub last_seen_at: Option<String>,
    pub revision: u64,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSettings {
    pub layout_mode: Option<String>,
    pub font_size: Option<u32>,
    pub opacity: Option<u32>,
    pub source_language: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSettingsPatch {
    pub layout_mode: Option<String>,
    pub font_size: Option<u32>,
    pub opacity: Option<u32>,
    pub source_language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateGameProfileRequest {
    pub analysis_id: String,
    pub display_name: String,
    pub canonical_installation_path: String,
    pub canonical_executable_path: Option<String>,
    pub executable_filename: Option<String>,
    pub engine: String,
    pub engine_confidence: String,
    pub safety_classification: String,
    pub capability_static_patch: String,
    pub capability_game_bridge: String,
    pub capability_overlay: String,
    pub executable_architecture: Option<String>,
    pub executable_file_size: Option<u64>,
    pub executable_last_modified_unix_secs: Option<u64>,
    pub executable_sha256: Option<String>,
    pub preferred_delivery_mode: PreferredDeliveryMode,
    pub source_language_override: Option<String>,
    pub user_notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateGameProfileRequest {
    pub profile_id: String,
    pub expected_revision: u64,
    pub display_name: Option<String>,
    pub preferred_delivery_mode: Option<PreferredDeliveryMode>,
    pub source_language_override: Option<String>,
    pub user_notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteGameProfileRequest {
    pub profile_id: String,
    pub expected_revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGameProfileRequest {
    pub source_profile_id: String,
    pub expected_source_revision: u64,
    pub target: CreateGameProfileRequest,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkGameProfileRequest {
    pub profile_id: String,
    pub expected_revision: u64,
    pub target: CreateGameProfileRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MatchResult {
    pub kind: MatchKind,
    pub profile_id: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileMutationResult {
    pub profile: GameProfile,
    pub settings: ProfileSettings,
    pub match_result: Option<MatchResult>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeleteGameProfileResult {
    pub deleted_profile_id: String,
}

struct PreparedProfile {
    profile_id: String,
    identity_key: String,
    analysis_fingerprint: String,
    display_name: String,
    canonical_installation_path: String,
    canonical_executable_path: Option<String>,
    executable_filename: Option<String>,
    engine: String,
    engine_confidence: String,
    safety_classification: String,
    capability_static_patch: String,
    capability_game_bridge: String,
    capability_overlay: String,
    executable_architecture: Option<String>,
    executable_file_size: Option<u64>,
    executable_last_modified_unix_secs: Option<u64>,
    executable_sha256: Option<String>,
    analysis_id: String,
    preferred_delivery_mode: PreferredDeliveryMode,
    source_language_override: Option<String>,
    user_notes: Option<String>,
}

pub fn migrate_v3(conn: &Connection) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS game_profiles (
            profile_id TEXT PRIMARY KEY,
            identity_key TEXT NOT NULL UNIQUE,
            display_name TEXT NOT NULL CHECK(length(trim(display_name)) > 0),
            canonical_installation_path TEXT NOT NULL,
            canonical_executable_path TEXT,
            executable_filename TEXT,
            engine TEXT NOT NULL,
            engine_confidence TEXT NOT NULL,
            safety_classification TEXT NOT NULL,
            capability_static_patch TEXT NOT NULL,
            capability_game_bridge TEXT NOT NULL,
            capability_overlay TEXT NOT NULL,
            executable_architecture TEXT,
            executable_file_size INTEGER,
            executable_last_modified_unix_secs INTEGER,
            executable_sha256 TEXT,
            analysis_id TEXT NOT NULL,
            analysis_fingerprint TEXT NOT NULL,
            preferred_delivery_mode TEXT NOT NULL,
            source_language_override TEXT,
            installation_status TEXT NOT NULL DEFAULT 'available',
            user_notes TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            last_seen_at TEXT,
            revision INTEGER NOT NULL DEFAULT 1
        );

        CREATE TABLE IF NOT EXISTS game_profile_settings (
            profile_id TEXT PRIMARY KEY,
            layout_mode TEXT,
            font_size INTEGER CHECK(font_size IS NULL OR (font_size >= 8 AND font_size <= 72)),
            opacity INTEGER CHECK(opacity IS NULL OR (opacity >= 0 AND opacity <= 100)),
            source_language TEXT,
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY(profile_id) REFERENCES game_profiles(profile_id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_game_profiles_display_name
            ON game_profiles(display_name);
        CREATE INDEX IF NOT EXISTS idx_game_profiles_executable_hash
            ON game_profiles(executable_sha256);
        CREATE INDEX IF NOT EXISTS idx_game_profiles_status
            ON game_profiles(installation_status);
        ",
    )?;
    tx.execute(
        "INSERT INTO schema_version (version)
         SELECT 3
         WHERE NOT EXISTS (SELECT 1 FROM schema_version WHERE version = 3)",
        [],
    )?;
    tx.commit()
}

pub struct ProfileRepository<'conn> {
    conn: &'conn Connection,
}

impl<'conn> ProfileRepository<'conn> {
    pub fn new(conn: &'conn Connection) -> Self {
        Self { conn }
    }

    pub fn profile_table_exists(&self) -> Result<bool, ProfileError> {
        self.table_exists("game_profiles")
    }

    pub fn profile_settings_table_exists(&self) -> Result<bool, ProfileError> {
        self.table_exists("game_profile_settings")
    }

    pub fn create_game_profile(
        &self,
        request: CreateGameProfileRequest,
    ) -> Result<ProfileMutationResult, ProfileError> {
        let prepared = prepare_profile(request)?;
        validate_delivery_mode(
            prepared.preferred_delivery_mode,
            &prepared.safety_classification,
            &prepared.capability_static_patch,
            &prepared.capability_game_bridge,
        )?;

        let tx = self.conn.unchecked_transaction().map_err(map_db_error)?;
        insert_prepared_profile(&tx, &prepared, None).map_err(map_db_error)?;
        insert_empty_settings(&tx, &prepared.profile_id).map_err(map_db_error)?;
        tx.commit().map_err(map_db_error)?;

        self.profile_result(&prepared.profile_id, None)
    }

    pub fn list_game_profiles(&self) -> Result<Vec<GameProfile>, ProfileError> {
        self.refresh_installation_statuses()?;

        let mut stmt = self
            .conn
            .prepare(
                "SELECT
                    profile_id, display_name, canonical_installation_path,
                    canonical_executable_path, executable_filename, engine, engine_confidence,
                    safety_classification, capability_static_patch, capability_game_bridge,
                    capability_overlay, executable_architecture, executable_file_size,
                    executable_last_modified_unix_secs, executable_sha256, analysis_id,
                    analysis_fingerprint, preferred_delivery_mode, source_language_override,
                    installation_status, user_notes, created_at, updated_at, last_seen_at, revision
                 FROM game_profiles
                 ORDER BY lower(display_name), created_at",
            )
            .map_err(map_db_error)?;
        let rows = stmt.query_map([], row_to_profile).map_err(map_db_error)?;

        let mut profiles = Vec::new();
        for row in rows {
            profiles.push(row.map_err(map_db_error)?);
        }
        Ok(profiles)
    }

    pub fn get_game_profile(&self, profile_id: &str) -> Result<Option<GameProfile>, ProfileError> {
        self.refresh_installation_status(profile_id)?;

        self.conn
            .query_row(
                "SELECT
                    profile_id, display_name, canonical_installation_path,
                    canonical_executable_path, executable_filename, engine, engine_confidence,
                    safety_classification, capability_static_patch, capability_game_bridge,
                    capability_overlay, executable_architecture, executable_file_size,
                    executable_last_modified_unix_secs, executable_sha256, analysis_id,
                    analysis_fingerprint, preferred_delivery_mode, source_language_override,
                    installation_status, user_notes, created_at, updated_at, last_seen_at, revision
                 FROM game_profiles
                 WHERE profile_id = ?1",
                [profile_id],
                row_to_profile,
            )
            .optional()
            .map_err(map_db_error)
    }

    pub fn update_game_profile(
        &self,
        request: UpdateGameProfileRequest,
    ) -> Result<ProfileMutationResult, ProfileError> {
        let current = self
            .get_game_profile(&request.profile_id)?
            .ok_or(ProfileError::NotFound)?;
        if current.revision != request.expected_revision {
            return Err(ProfileError::StaleRevision);
        }

        let display_name = match request.display_name {
            Some(name) => sanitize_required(&name)?,
            None => current.display_name,
        };
        let preferred_delivery_mode = request
            .preferred_delivery_mode
            .unwrap_or(current.preferred_delivery_mode);
        validate_delivery_mode(
            preferred_delivery_mode,
            &current.safety_classification,
            &current.capability_static_patch,
            &current.capability_game_bridge,
        )?;

        let changed = self
            .conn
            .execute(
                "UPDATE game_profiles
                 SET display_name = ?1,
                     preferred_delivery_mode = ?2,
                     source_language_override = ?3,
                     user_notes = ?4,
                     updated_at = datetime('now'),
                     revision = revision + 1
                 WHERE profile_id = ?5 AND revision = ?6",
                params![
                    display_name,
                    preferred_delivery_mode.as_db(),
                    request
                        .source_language_override
                        .as_deref()
                        .and_then(empty_to_none),
                    request.user_notes.as_deref().and_then(empty_to_none),
                    request.profile_id,
                    request.expected_revision as i64
                ],
            )
            .map_err(map_db_error)?;
        if changed == 0 {
            return Err(ProfileError::StaleRevision);
        }

        self.profile_result(&request.profile_id, None)
    }

    pub fn update_game_profile_settings(
        &self,
        profile_id: &str,
        expected_revision: u64,
        patch: ProfileSettingsPatch,
    ) -> Result<ProfileMutationResult, ProfileError> {
        let current = self
            .get_game_profile(profile_id)?
            .ok_or(ProfileError::NotFound)?;
        if current.revision != expected_revision {
            return Err(ProfileError::StaleRevision);
        }
        validate_settings(&patch)?;

        let tx = self.conn.unchecked_transaction().map_err(map_db_error)?;
        let changed = tx
            .execute(
                "UPDATE game_profile_settings
                 SET layout_mode = COALESCE(?1, layout_mode),
                     font_size = COALESCE(?2, font_size),
                     opacity = COALESCE(?3, opacity),
                     source_language = COALESCE(?4, source_language),
                     updated_at = datetime('now')
                 WHERE profile_id = ?5",
                params![
                    patch.layout_mode.as_deref().and_then(empty_to_none),
                    patch.font_size.map(i64::from),
                    patch.opacity.map(i64::from),
                    patch.source_language.as_deref().and_then(empty_to_none),
                    profile_id
                ],
            )
            .map_err(map_db_error)?;
        if changed == 0 {
            return Err(ProfileError::NotFound);
        }
        let changed_profile = tx
            .execute(
                "UPDATE game_profiles
                 SET source_language_override = COALESCE(?1, source_language_override),
                     updated_at = datetime('now'),
                     revision = revision + 1
                 WHERE profile_id = ?2 AND revision = ?3",
                params![
                    patch.source_language.as_deref().and_then(empty_to_none),
                    profile_id,
                    expected_revision as i64
                ],
            )
            .map_err(map_db_error)?;
        if changed_profile == 0 {
            return Err(ProfileError::StaleRevision);
        }
        tx.commit().map_err(map_db_error)?;

        self.profile_result(profile_id, None)
    }

    pub fn delete_game_profile(
        &self,
        request: DeleteGameProfileRequest,
    ) -> Result<DeleteGameProfileResult, ProfileError> {
        let existing = self.get_game_profile(&request.profile_id)?;
        let Some(profile) = existing else {
            return Err(ProfileError::NotFound);
        };
        if profile.revision != request.expected_revision {
            return Err(ProfileError::StaleRevision);
        }
        let changed = self
            .conn
            .execute(
                "DELETE FROM game_profiles WHERE profile_id = ?1 AND revision = ?2",
                params![request.profile_id, request.expected_revision as i64],
            )
            .map_err(map_db_error)?;
        if changed == 0 {
            return Err(ProfileError::StaleRevision);
        }
        Ok(DeleteGameProfileResult {
            deleted_profile_id: request.profile_id,
        })
    }

    pub fn duplicate_game_profile(
        &self,
        request: DuplicateGameProfileRequest,
    ) -> Result<ProfileMutationResult, ProfileError> {
        let source = self
            .get_game_profile(&request.source_profile_id)?
            .ok_or(ProfileError::NotFound)?;
        if source.revision != request.expected_source_revision {
            return Err(ProfileError::StaleRevision);
        }

        let prepared = prepare_profile(request.target)?;
        validate_delivery_mode(
            prepared.preferred_delivery_mode,
            &prepared.safety_classification,
            &prepared.capability_static_patch,
            &prepared.capability_game_bridge,
        )?;

        let source_settings = self.get_settings(&request.source_profile_id)?;
        let tx = self.conn.unchecked_transaction().map_err(map_db_error)?;
        insert_prepared_profile(&tx, &prepared, Some(source.display_name.as_str()))
            .map_err(map_db_error)?;
        insert_settings(&tx, &prepared.profile_id, &source_settings).map_err(map_db_error)?;
        tx.commit().map_err(map_db_error)?;

        self.profile_result(&prepared.profile_id, None)
    }

    pub fn match_game_profile(
        &self,
        request: CreateGameProfileRequest,
    ) -> Result<MatchResult, ProfileError> {
        let prepared = prepare_profile(request)?;
        let profiles = self.list_game_profiles()?;

        for profile in &profiles {
            if identity_key_for_profile(profile) == prepared.identity_key {
                if profile.executable_sha256.is_some()
                    && prepared.executable_sha256.is_some()
                    && profile.executable_sha256 != prepared.executable_sha256
                {
                    return Ok(MatchResult {
                        kind: MatchKind::ProbableUpdatedExecutable,
                        profile_id: Some(profile.profile_id.clone()),
                        reason:
                            "Canonical executable path still matches but executable hash changed"
                                .to_string(),
                    });
                }
                return Ok(MatchResult {
                    kind: MatchKind::ExactMatch,
                    profile_id: Some(profile.profile_id.clone()),
                    reason: "Canonical installation and executable paths match".to_string(),
                });
            }
        }

        let checked_folder = normalize_identity_path(&prepared.canonical_installation_path);
        if let Some(profile) = profiles.iter().find(|profile| {
            normalize_identity_path(&profile.canonical_installation_path) == checked_folder
        }) {
            return Ok(MatchResult {
                kind: MatchKind::ExactMatch,
                profile_id: Some(profile.profile_id.clone()),
                reason: "The game folder is already saved with another program".to_string(),
            });
        }

        if let Some(profile) = profiles.iter().find(|profile| {
            profile.executable_sha256.is_some()
                && profile.executable_sha256 == prepared.executable_sha256
                && profile.engine == prepared.engine
                && folder_may_have_moved(
                    &profile.canonical_installation_path,
                    &prepared.canonical_installation_path,
                )
        }) {
            return Ok(MatchResult {
                kind: MatchKind::RelinkRequired,
                profile_id: Some(profile.profile_id.clone()),
                reason: "The saved folder is gone and the same game is in this one".to_string(),
            });
        }

        Ok(MatchResult {
            kind: MatchKind::NoMatch,
            profile_id: None,
            reason: "No existing profile matched this analyzed installation".to_string(),
        })
    }

    pub fn relink_game_profile(
        &self,
        request: RelinkGameProfileRequest,
    ) -> Result<ProfileMutationResult, ProfileError> {
        let current = self
            .get_game_profile(&request.profile_id)?
            .ok_or(ProfileError::NotFound)?;
        if current.revision != request.expected_revision {
            return Err(ProfileError::StaleRevision);
        }
        let prepared = prepare_profile(request.target)?;
        if current.engine != prepared.engine {
            return Err(ProfileError::RelinkConflict);
        }
        validate_delivery_mode(
            prepared.preferred_delivery_mode,
            &prepared.safety_classification,
            &prepared.capability_static_patch,
            &prepared.capability_game_bridge,
        )?;

        let duplicate_owner = self
            .conn
            .query_row(
                "SELECT profile_id FROM game_profiles WHERE identity_key = ?1",
                [prepared.identity_key.as_str()],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(map_db_error)?;
        if duplicate_owner
            .as_deref()
            .is_some_and(|owner| owner != request.profile_id)
        {
            return Err(ProfileError::DuplicateIdentity);
        }

        let changed = self
            .conn
            .execute(
                "UPDATE game_profiles
                 SET identity_key = ?1,
                     display_name = ?2,
                     canonical_installation_path = ?3,
                     canonical_executable_path = ?4,
                     executable_filename = ?5,
                     engine = ?6,
                     engine_confidence = ?7,
                     safety_classification = ?8,
                     capability_static_patch = ?9,
                     capability_game_bridge = ?10,
                     capability_overlay = ?11,
                     executable_architecture = ?12,
                     executable_file_size = ?13,
                     executable_last_modified_unix_secs = ?14,
                     executable_sha256 = ?15,
                     analysis_id = ?16,
                     analysis_fingerprint = ?17,
                     preferred_delivery_mode = ?18,
                     source_language_override = ?19,
                     installation_status = 'available',
                     user_notes = ?20,
                     updated_at = datetime('now'),
                     last_seen_at = datetime('now'),
                     revision = revision + 1
                 WHERE profile_id = ?21 AND revision = ?22",
                params![
                    prepared.identity_key,
                    current.display_name,
                    prepared.canonical_installation_path,
                    prepared.canonical_executable_path,
                    prepared.executable_filename,
                    prepared.engine,
                    prepared.engine_confidence,
                    prepared.safety_classification,
                    prepared.capability_static_patch,
                    prepared.capability_game_bridge,
                    prepared.capability_overlay,
                    prepared.executable_architecture,
                    prepared.executable_file_size.map(|value| value as i64),
                    prepared
                        .executable_last_modified_unix_secs
                        .map(|value| value as i64),
                    prepared.executable_sha256,
                    prepared.analysis_id,
                    prepared.analysis_fingerprint,
                    prepared.preferred_delivery_mode.as_db(),
                    prepared.source_language_override,
                    prepared.user_notes,
                    request.profile_id,
                    request.expected_revision as i64
                ],
            )
            .map_err(map_db_error)?;
        if changed == 0 {
            return Err(ProfileError::StaleRevision);
        }

        self.profile_result(
            &request.profile_id,
            Some(MatchResult {
                kind: MatchKind::RelinkRequired,
                profile_id: Some(request.profile_id.clone()),
                reason: "Profile relinked to the selected installation".to_string(),
            }),
        )
    }

    pub fn get_settings(&self, profile_id: &str) -> Result<ProfileSettings, ProfileError> {
        self.conn
            .query_row(
                "SELECT layout_mode, font_size, opacity, source_language
                 FROM game_profile_settings
                 WHERE profile_id = ?1",
                [profile_id],
                |row| {
                    Ok(ProfileSettings {
                        layout_mode: row.get(0)?,
                        font_size: row.get::<_, Option<i64>>(1)?.map(|value| value as u32),
                        opacity: row.get::<_, Option<i64>>(2)?.map(|value| value as u32),
                        source_language: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(map_db_error)?
            .ok_or(ProfileError::NotFound)
    }

    fn refresh_installation_statuses(&self) -> Result<(), ProfileError> {
        let rows = {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT profile_id, canonical_installation_path,
                            canonical_executable_path, installation_status
                     FROM game_profiles",
                )
                .map_err(map_db_error)?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                })
                .map_err(map_db_error)?;

            let mut profiles = Vec::new();
            for row in rows {
                profiles.push(row.map_err(map_db_error)?);
            }
            profiles
        };

        for (profile_id, installation_path, executable_path, stored_status) in rows {
            let status =
                installation_status_for_paths(&installation_path, executable_path.as_deref());
            if status.as_db() != stored_status {
                self.conn
                    .execute(
                        "UPDATE game_profiles
                         SET installation_status = ?1,
                             updated_at = datetime('now')
                         WHERE profile_id = ?2",
                        params![status.as_db(), profile_id],
                    )
                    .map_err(map_db_error)?;
            }
        }
        Ok(())
    }

    fn refresh_installation_status(&self, profile_id: &str) -> Result<(), ProfileError> {
        let Some((installation_path, executable_path, stored_status)) = self
            .conn
            .query_row(
                "SELECT canonical_installation_path, canonical_executable_path,
                        installation_status
                 FROM game_profiles
                 WHERE profile_id = ?1",
                [profile_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()
            .map_err(map_db_error)?
        else {
            return Ok(());
        };

        let status = installation_status_for_paths(&installation_path, executable_path.as_deref());
        if status.as_db() != stored_status {
            self.conn
                .execute(
                    "UPDATE game_profiles
                     SET installation_status = ?1,
                         updated_at = datetime('now')
                     WHERE profile_id = ?2",
                    params![status.as_db(), profile_id],
                )
                .map_err(map_db_error)?;
        }
        Ok(())
    }

    fn table_exists(&self, table_name: &str) -> Result<bool, ProfileError> {
        self.conn
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM sqlite_master
                    WHERE type = 'table' AND name = ?1
                 )",
                [table_name],
                |row| row.get::<_, i64>(0),
            )
            .map(|exists| exists == 1)
            .map_err(map_db_error)
    }

    fn profile_result(
        &self,
        profile_id: &str,
        match_result: Option<MatchResult>,
    ) -> Result<ProfileMutationResult, ProfileError> {
        let profile = self
            .get_game_profile(profile_id)?
            .ok_or(ProfileError::NotFound)?;
        let settings = self.get_settings(profile_id)?;
        Ok(ProfileMutationResult {
            profile,
            settings,
            match_result,
        })
    }
}

fn prepare_profile(request: CreateGameProfileRequest) -> Result<PreparedProfile, ProfileError> {
    let display_name = sanitize_required(&request.display_name)?;
    let canonical_installation_path = sanitize_required(&request.canonical_installation_path)?;
    let canonical_executable_path = request
        .canonical_executable_path
        .as_deref()
        .and_then(empty_to_none)
        .map(str::to_string);
    let executable_filename = request
        .executable_filename
        .as_deref()
        .and_then(empty_to_none)
        .map(str::to_string);
    let engine = sanitize_required(&request.engine)?;
    let engine_confidence = sanitize_required(&request.engine_confidence)?;
    let safety_classification = sanitize_required(&request.safety_classification)?;
    let capability_static_patch = sanitize_required(&request.capability_static_patch)?;
    let capability_game_bridge = sanitize_required(&request.capability_game_bridge)?;
    let capability_overlay = sanitize_required(&request.capability_overlay)?;
    let analysis_id = sanitize_required(&request.analysis_id)?;
    let executable_sha256 = request
        .executable_sha256
        .as_deref()
        .and_then(empty_to_none)
        .map(str::to_string);

    let identity_key = identity_key_for_parts(
        &canonical_installation_path,
        canonical_executable_path.as_deref(),
    );
    let profile_id = format!("gp_{}", short_hash(&identity_key, 20));
    let analysis_fingerprint = analysis_fingerprint_for_request(
        &canonical_installation_path,
        canonical_executable_path.as_deref(),
        &engine,
        request.executable_file_size,
        request.executable_last_modified_unix_secs,
        executable_sha256.as_deref(),
    );

    Ok(PreparedProfile {
        profile_id,
        identity_key,
        analysis_fingerprint,
        display_name,
        canonical_installation_path,
        canonical_executable_path,
        executable_filename,
        engine,
        engine_confidence,
        safety_classification,
        capability_static_patch,
        capability_game_bridge,
        capability_overlay,
        executable_architecture: request
            .executable_architecture
            .as_deref()
            .and_then(empty_to_none)
            .map(str::to_string),
        executable_file_size: request.executable_file_size,
        executable_last_modified_unix_secs: request.executable_last_modified_unix_secs,
        executable_sha256,
        analysis_id,
        preferred_delivery_mode: request.preferred_delivery_mode,
        source_language_override: request
            .source_language_override
            .as_deref()
            .and_then(empty_to_none)
            .map(str::to_string),
        user_notes: request
            .user_notes
            .as_deref()
            .and_then(empty_to_none)
            .map(str::to_string),
    })
}

fn insert_prepared_profile(
    conn: &Connection,
    prepared: &PreparedProfile,
    display_name_override: Option<&str>,
) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO game_profiles (
            profile_id, identity_key, display_name, canonical_installation_path,
            canonical_executable_path, executable_filename, engine, engine_confidence,
            safety_classification, capability_static_patch, capability_game_bridge,
            capability_overlay, executable_architecture, executable_file_size,
            executable_last_modified_unix_secs, executable_sha256, analysis_id,
            analysis_fingerprint, preferred_delivery_mode, source_language_override,
            installation_status, user_notes, last_seen_at
         )
         VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
            ?16, ?17, ?18, ?19, ?20, 'available', ?21, datetime('now')
         )",
        params![
            prepared.profile_id,
            prepared.identity_key,
            display_name_override.unwrap_or(prepared.display_name.as_str()),
            prepared.canonical_installation_path,
            prepared.canonical_executable_path,
            prepared.executable_filename,
            prepared.engine,
            prepared.engine_confidence,
            prepared.safety_classification,
            prepared.capability_static_patch,
            prepared.capability_game_bridge,
            prepared.capability_overlay,
            prepared.executable_architecture,
            prepared.executable_file_size.map(|value| value as i64),
            prepared
                .executable_last_modified_unix_secs
                .map(|value| value as i64),
            prepared.executable_sha256,
            prepared.analysis_id,
            prepared.analysis_fingerprint,
            prepared.preferred_delivery_mode.as_db(),
            prepared.source_language_override,
            prepared.user_notes,
        ],
    )
}

fn insert_empty_settings(conn: &Connection, profile_id: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO game_profile_settings (profile_id) VALUES (?1)",
        [profile_id],
    )
}

fn insert_settings(
    conn: &Connection,
    profile_id: &str,
    settings: &ProfileSettings,
) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO game_profile_settings (
            profile_id, layout_mode, font_size, opacity, source_language
         )
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            profile_id,
            settings.layout_mode,
            settings.font_size.map(i64::from),
            settings.opacity.map(i64::from),
            settings.source_language,
        ],
    )
}

fn row_to_profile(row: &Row<'_>) -> rusqlite::Result<GameProfile> {
    let preferred_delivery_mode_raw: String = row.get(17)?;
    let (preferred_delivery_mode, warning) =
        PreferredDeliveryMode::from_db_lossy(&preferred_delivery_mode_raw);
    let installation_status_raw: String = row.get(19)?;
    let mut warnings = Vec::new();
    if let Some(warning) = warning {
        warnings.push(warning);
    }

    Ok(GameProfile {
        profile_id: row.get(0)?,
        display_name: row.get(1)?,
        canonical_installation_path: row.get(2)?,
        canonical_executable_path: row.get(3)?,
        executable_filename: row.get(4)?,
        engine: row.get(5)?,
        engine_confidence: row.get(6)?,
        safety_classification: row.get(7)?,
        capability_static_patch: row.get(8)?,
        capability_game_bridge: row.get(9)?,
        capability_overlay: row.get(10)?,
        executable_architecture: row.get(11)?,
        executable_file_size: row.get::<_, Option<i64>>(12)?.map(|value| value as u64),
        executable_last_modified_unix_secs: row
            .get::<_, Option<i64>>(13)?
            .map(|value| value as u64),
        executable_sha256: row.get(14)?,
        analysis_id: row.get(15)?,
        analysis_fingerprint: row.get(16)?,
        preferred_delivery_mode,
        source_language_override: row.get(18)?,
        installation_status: InstallationStatus::from_db_lossy(&installation_status_raw),
        user_notes: row.get(20)?,
        created_at: row.get(21)?,
        updated_at: row.get(22)?,
        last_seen_at: row.get(23)?,
        revision: row.get::<_, i64>(24)? as u64,
        warnings,
    })
}

fn validate_delivery_mode(
    mode: PreferredDeliveryMode,
    safety_classification: &str,
    capability_static_patch: &str,
    capability_game_bridge: &str,
) -> Result<(), ProfileError> {
    match mode {
        PreferredDeliveryMode::GameBridge => {
            if matches!(
                safety_classification,
                "online_or_anti_cheat_risk" | "unknown_mixed"
            ) || matches!(
                capability_game_bridge,
                "blocked" | "restricted" | "unsupported" | "requires_verified_adapter"
            ) {
                return Err(ProfileError::InvalidDeliveryMode);
            }
        }
        PreferredDeliveryMode::StaticPatch => {
            if matches!(
                capability_static_patch,
                "blocked" | "restricted" | "unsupported" | "requires_verified_adapter"
            ) {
                return Err(ProfileError::InvalidDeliveryMode);
            }
        }
        PreferredDeliveryMode::Auto | PreferredDeliveryMode::Overlay => {}
    }
    Ok(())
}

fn validate_settings(patch: &ProfileSettingsPatch) -> Result<(), ProfileError> {
    if patch
        .font_size
        .is_some_and(|value| !(8..=72).contains(&value))
    {
        return Err(ProfileError::InvalidInput);
    }
    if patch.opacity.is_some_and(|value| value > 100) {
        return Err(ProfileError::InvalidInput);
    }
    Ok(())
}

fn identity_key_for_profile(profile: &GameProfile) -> String {
    identity_key_for_parts(
        &profile.canonical_installation_path,
        profile.canonical_executable_path.as_deref(),
    )
}

fn identity_key_for_parts(installation_path: &str, executable_path: Option<&str>) -> String {
    let installation = normalize_identity_path(installation_path);
    let executable = executable_path
        .map(normalize_identity_path)
        .unwrap_or_else(|| "<none>".to_string());
    format!("{}|{}", installation, executable)
}

fn normalize_identity_path(path: &str) -> String {
    path.trim().replace('/', "\\").to_lowercase()
}

/// True when the saved folder is gone and the checked one has its name. Every game made with one
/// version of an engine ships the same program, so an equal program alone never tells that two
/// folders hold the same game.
fn folder_may_have_moved(saved_folder: &str, checked_folder: &str) -> bool {
    let name = |folder: &str| {
        Path::new(folder)
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
    };
    matches!(Path::new(saved_folder).try_exists(), Ok(false))
        && name(saved_folder).is_some()
        && name(saved_folder) == name(checked_folder)
}

fn installation_status_for_paths(
    installation_path: &str,
    executable_path: Option<&str>,
) -> InstallationStatus {
    let installation_probe = Path::new(installation_path).try_exists();
    let executable_probe = executable_path.map(|path| Path::new(path).try_exists());
    installation_status_from_probe_results(installation_probe, executable_probe)
}

fn installation_status_from_probe_results(
    installation_probe: io::Result<bool>,
    executable_probe: Option<io::Result<bool>>,
) -> InstallationStatus {
    match installation_probe {
        Ok(true) => {}
        Ok(false) => return InstallationStatus::Missing,
        Err(_) => return InstallationStatus::RelinkRequired,
    }

    match executable_probe {
        Some(Ok(true)) | None => InstallationStatus::Available,
        Some(Ok(false)) | Some(Err(_)) => InstallationStatus::RelinkRequired,
    }
}

#[cfg(test)]
pub(crate) fn test_installation_status_from_probe_results(
    installation_probe: io::Result<bool>,
    executable_probe: Option<io::Result<bool>>,
) -> InstallationStatus {
    installation_status_from_probe_results(installation_probe, executable_probe)
}

fn analysis_fingerprint_for_request(
    installation_path: &str,
    executable_path: Option<&str>,
    engine: &str,
    executable_file_size: Option<u64>,
    executable_last_modified_unix_secs: Option<u64>,
    executable_sha256: Option<&str>,
) -> String {
    let payload = format!(
        "{}|{}|{}|{}|{}|{}",
        normalize_identity_path(installation_path),
        executable_path
            .map(normalize_identity_path)
            .unwrap_or_default(),
        engine,
        executable_file_size
            .map(|value| value.to_string())
            .unwrap_or_default(),
        executable_last_modified_unix_secs
            .map(|value| value.to_string())
            .unwrap_or_default(),
        executable_sha256.unwrap_or_default()
    );
    full_hash(&payload)
}

fn short_hash(input: &str, len: usize) -> String {
    full_hash(input).chars().take(len).collect()
}

fn full_hash(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn sanitize_required(value: &str) -> Result<String, ProfileError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(ProfileError::InvalidInput)
    } else {
        Ok(trimmed.to_string())
    }
}

fn empty_to_none(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub(crate) fn map_db_error(err: rusqlite::Error) -> ProfileError {
    match &err {
        rusqlite::Error::SqliteFailure(failure, _) => match failure.code {
            ErrorCode::ConstraintViolation => ProfileError::DuplicateIdentity,
            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked => ProfileError::DatabaseBusy,
            _ => ProfileError::Database(err.to_string()),
        },
        _ => ProfileError::Database(err.to_string()),
    }
}
