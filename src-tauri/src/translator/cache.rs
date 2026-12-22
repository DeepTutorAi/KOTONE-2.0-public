use crate::game_covers::{self, CoverSource, StoredCover};
use crate::profiles::{
    self, CreateGameProfileRequest, DeleteGameProfileRequest, DeleteGameProfileResult,
    DuplicateGameProfileRequest, MatchResult, ProfileError, ProfileMutationResult,
    ProfileRepository, ProfileSettingsPatch, RelinkGameProfileRequest, UpdateGameProfileRequest,
};
use crate::source_capability::TranslationReadinessReport;
use crate::translation_job::{
    self, TranslationJob, TranslationJobError, TranslationJobRepository, TranslationJobResumeCheck,
    TranslationJobStaticArtifactBuildOptions, TranslationJobStaticArtifactBuildResult,
    TranslationJobStaticPatchOperation, TranslationJobStaticPatchOperationOptions,
    TranslationJobStaticPatchOperationResult, TranslationJobUnitTranslationResult,
};
use crate::translation_project::{TranslationProjectDraft, TranslationUnitDraft};
use rusqlite::{params, Connection, ErrorCode, OpenFlags, OptionalExtension, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub struct TranslationCache {
    conn: Connection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CacheStorageDiagnostics {
    pub database_path: Option<String>,
    pub integrity_check: Option<String>,
    pub connection_autocommit: bool,
    pub profile_count: u64,
    pub translation_job_count: u64,
    pub character_metadata_count: u64,
    pub durable_profile_count: Option<u64>,
    pub durable_translation_job_count: Option<u64>,
    pub durable_character_metadata_count: Option<u64>,
    pub durable_read_error: Option<String>,
}

impl CacheStorageDiagnostics {
    /// Adds integrity and row counts read through a separate read-only connection.
    /// Call this without holding the shared cache lock: quick_check scans the whole file.
    pub fn with_durable_snapshot(mut self) -> Self {
        let Some(database_path) = self.database_path.clone() else {
            self.durable_read_error =
                Some("The live cache connection is not backed by a database file.".to_string());
            return self;
        };
        if let Err(err) = self.read_durable_snapshot(&database_path) {
            self.durable_read_error = Some(err.to_string());
        }
        self
    }

    fn read_durable_snapshot(&mut self, database_path: &str) -> Result<()> {
        let connection =
            Connection::open_with_flags(database_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let quick_check_rows = {
            let mut stmt = connection.prepare("PRAGMA quick_check")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>>>()?
        };
        self.integrity_check = Some(quick_check_rows.join("; "));
        let (profile_count, translation_job_count, character_metadata_count) =
            durable_row_counts(&connection)?;
        self.durable_profile_count = Some(profile_count);
        self.durable_translation_job_count = Some(translation_job_count);
        self.durable_character_metadata_count = Some(character_metadata_count);
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CharacterMetadata {
    pub profile_id: String,
    pub speaker_name: String,
    pub display_name_th: Option<String>,
    pub gender: String,
    pub honorific_usage: Option<String>,
    pub first_seen_source: Option<String>,
    pub first_seen_line: Option<u32>,
    pub bio_th: Option<String>,
    pub personality_th: Option<String>,
    pub analysis_confidence: String,
    pub analysis_source: String,
    pub evidence_count: u32,
    pub extract_source: String,
    pub user_verified: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CharacterMetadataUpsert {
    pub profile_id: String,
    pub speaker_name: String,
    pub display_name_th: Option<String>,
    pub gender: String,
    pub honorific_usage: Option<String>,
    pub first_seen_source: Option<String>,
    pub first_seen_line: Option<u32>,
    pub bio_th: Option<String>,
    pub personality_th: Option<String>,
    pub analysis_confidence: Option<String>,
    pub analysis_source: Option<String>,
    pub evidence_count: Option<u32>,
    pub extract_source: String,
    pub user_verified: bool,
}

const SETTING_CLOSE_TO_TRAY: &str = "close_to_tray";
const SETTING_KEEP_AWAKE_DURING_TRANSLATION: &str = "keep_awake_during_translation";
const SETTING_UI_LANGUAGE: &str = "ui_language";
const SETTING_THEME: &str = "theme";
const SETTING_DEVELOPER_MODE: &str = "developer_mode";
const SETTING_TRANSLATION_ENGINE: &str = "translation_engine";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiLanguage {
    #[default]
    Th,
    En,
}

impl UiLanguage {
    fn as_str(self) -> &'static str {
        match self {
            Self::Th => "th",
            Self::En => "en",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "th" => Some(Self::Th),
            "en" => Some(Self::En),
            _ => None,
        }
    }
}

/// `System` follows the Windows light or dark setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemePreference {
    fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

/// Which AI translates whole games.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranslationEngine {
    /// A model on this computer; the game's text never leaves it.
    #[default]
    Local,
    /// A model in a Google Colab notebook, which takes and returns a file.
    Colab,
    /// The Gemini API with the user's own key.
    Gemini,
}

impl TranslationEngine {
    fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Colab => "colab",
            Self::Gemini => "gemini",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "local" => Some(Self::Local),
            "colab" => Some(Self::Colab),
            "gemini" => Some(Self::Gemini),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AppSettings {
    pub close_to_tray: bool,
    pub keep_awake_during_translation: bool,
    pub ui_language: UiLanguage,
    pub theme: ThemePreference,
    pub developer_mode: bool,
    pub translation_engine: TranslationEngine,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            keep_awake_during_translation: true,
            ui_language: UiLanguage::default(),
            theme: ThemePreference::default(),
            developer_mode: false,
            translation_engine: TranslationEngine::default(),
        }
    }
}

/// Settings to change; omitted fields keep their stored value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppSettingsUpdate {
    pub close_to_tray: Option<bool>,
    pub keep_awake_during_translation: Option<bool>,
    pub ui_language: Option<UiLanguage>,
    pub theme: Option<ThemePreference>,
    pub developer_mode: Option<bool>,
    pub translation_engine: Option<TranslationEngine>,
}

/// How the user finished the character review of a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CharacterReview {
    Reviewed,
    Skipped,
}

impl CharacterReview {
    fn as_db(self) -> &'static str {
        match self {
            Self::Reviewed => "reviewed",
            Self::Skipped => "skipped",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "reviewed" => Some(Self::Reviewed),
            "skipped" => Some(Self::Skipped),
            _ => None,
        }
    }
}

/// Setup steps a game has finished. `None` means the step has not finished; a game
/// without a stored row has finished neither.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GameSetupFacts {
    pub profile_id: String,
    /// UTC time (SQLite datetime('now')) the last character analysis finished successfully.
    pub characters_analyzed_at: Option<String>,
    pub character_review: Option<CharacterReview>,
}

fn parse_stored_bool(value: &str) -> Option<bool> {
    match value {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CharacterMetadataProposal {
    speaker_name: String,
    male_lines: u32,
    female_lines: u32,
    honorific_usage: Option<String>,
    first_seen_source: Option<String>,
    first_seen_line: Option<u32>,
    evidence_count: u32,
}

fn table_columns(conn: &Connection, table_name: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({})", table_name))?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    rows.collect()
}

fn count_rows(conn: &Connection, query: &str) -> Result<u64> {
    let count: i64 = conn.query_row(query, [], |row| row.get(0))?;
    u64::try_from(count).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(0, count))
}

fn durable_row_counts(connection: &Connection) -> Result<(u64, u64, u64)> {
    Ok((
        count_rows(connection, "SELECT COUNT(*) FROM game_profiles")?,
        count_rows(connection, "SELECT COUNT(*) FROM translation_jobs")?,
        count_rows(connection, "SELECT COUNT(*) FROM character_metadata")?,
    ))
}

fn add_column_if_missing(
    conn: &Connection,
    table_name: &str,
    column_name: &str,
    alter_sql: &str,
) -> Result<()> {
    let columns = table_columns(conn, table_name)?;
    if !columns.iter().any(|column| column == column_name) {
        conn.execute(alter_sql, [])?;
    }
    Ok(())
}

fn rebuild_manual_corrections_for_target_language(conn: &Connection) -> Result<()> {
    let columns = table_columns(conn, "manual_corrections")?;
    if columns.iter().any(|column| column == "target_language") {
        return Ok(());
    }

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS manual_corrections_v6 (
            id INTEGER PRIMARY KEY,
            source_text TEXT NOT NULL,
            source_language TEXT,
            target_language TEXT NOT NULL DEFAULT 'th',
            corrected_translation TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE(source_text, source_language, target_language)
        );

        INSERT OR IGNORE INTO manual_corrections_v6 (
            id, source_text, source_language, target_language, corrected_translation, created_at
        )
        SELECT id, source_text, source_language, 'th', corrected_translation, created_at
        FROM manual_corrections;

        DROP TABLE manual_corrections;
        ALTER TABLE manual_corrections_v6 RENAME TO manual_corrections;
        ",
    )
}

impl TranslationCache {
    pub fn new_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let cache = Self { conn };
        cache.initialize_tables()?;
        Ok(cache)
    }

    pub fn new_persistent(db_path: &std::path::Path) -> Result<Self> {
        let conn = Connection::open(db_path)?;
        let cache = Self { conn };
        cache.initialize_tables()?;
        Ok(cache)
    }

    /// Opens the database at `db_path`. A file that is damaged is kept under another name, which
    /// is returned, and a new database takes its place.
    pub fn open_or_replace_damaged(
        db_path: &std::path::Path,
    ) -> Result<(Self, Option<std::path::PathBuf>)> {
        let error = match Self::new_persistent(db_path) {
            Ok(cache) => return Ok((cache, None)),
            Err(error) => error,
        };
        let damaged = matches!(
            error.sqlite_error_code(),
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
        );
        let Some(set_aside) = damaged
            .then(|| set_aside_damaged_database(db_path).ok())
            .flatten()
        else {
            return Err(error);
        };
        Ok((Self::new_persistent(db_path)?, Some(set_aside)))
    }

    pub fn storage_diagnostics(&self) -> Result<CacheStorageDiagnostics> {
        let database_path = {
            let mut stmt = self.conn.prepare("PRAGMA database_list")?;
            let mut rows = stmt.query([])?;
            let mut path = None;
            while let Some(row) = rows.next()? {
                let schema_name: String = row.get(1)?;
                if schema_name == "main" {
                    let database_path: String = row.get(2)?;
                    path = (!database_path.trim().is_empty()).then_some(database_path);
                    break;
                }
            }
            path
        };
        let profile_count = count_rows(&self.conn, "SELECT COUNT(*) FROM game_profiles")?;
        let translation_job_count =
            count_rows(&self.conn, "SELECT COUNT(*) FROM translation_jobs")?;
        let character_metadata_count =
            count_rows(&self.conn, "SELECT COUNT(*) FROM character_metadata")?;

        Ok(CacheStorageDiagnostics {
            database_path,
            integrity_check: None,
            connection_autocommit: self.conn.is_autocommit(),
            profile_count,
            translation_job_count,
            character_metadata_count,
            durable_profile_count: None,
            durable_translation_job_count: None,
            durable_character_metadata_count: None,
            durable_read_error: None,
        })
    }

    /// Initialize or migrate tables to current schema version.
    /// Uses versioned migration: checks `schema_version` table, applies upgrades.
    pub fn initialize_tables(&self) -> Result<()> {
        // Enable WAL mode for better concurrent read performance
        self.conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA busy_timeout=5000; PRAGMA foreign_keys=ON;",
        )?;

        // Create schema version tracker if not exists
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS schema_version (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL DEFAULT (datetime('now'))
            )",
            [],
        )?;

        // Check current version
        let current: u32 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_version",
                [],
                |row| row.get(0),
            )
            .unwrap_or(0);

        if current < 1 {
            self.migrate_v1()?;
        }
        if current < 2 {
            self.migrate_v2()?;
        }
        if current < 3 {
            profiles::migrate_v3(&self.conn)?;
        }
        if current < 4 {
            translation_job::migrate_v4(&self.conn)?;
        }
        if current < 5 {
            self.migrate_v5()?;
        }
        if current < 6 {
            self.migrate_v6()?;
        }
        if current < 7 {
            translation_job::migrate_v7_unit_results(&self.conn)?;
        }
        if current < 8 {
            self.migrate_v8()?;
        }
        if current < 9 {
            self.migrate_v9()?;
        }
        if current < 10 {
            self.migrate_v10()?;
        }
        if current < 11 {
            game_covers::migrate_v11(&self.conn)?;
        }
        if current < 12 {
            self.migrate_v12()?;
        }

        Ok(())
    }

    fn migrate_v1(&self) -> Result<()> {
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS translation_cache (
                id INTEGER PRIMARY KEY,
                source_text TEXT NOT NULL,
                translated_text TEXT NOT NULL,
                source_language TEXT DEFAULT 'ja',
                prompt_version INTEGER NOT NULL DEFAULT 1,
                model_version TEXT DEFAULT '',
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            )",
            [],
        )?;
        // Create a unique index instead of constraint — allows COALESCE-like behavior
        self.conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_cache_lookup
             ON translation_cache(source_text, source_language, prompt_version, model_version)",
            [],
        )?;
        self.conn
            .execute("INSERT INTO schema_version (version) VALUES (1)", [])?;
        Ok(())
    }

    fn migrate_v5(&self) -> Result<()> {
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS active_model_selection (
                id INTEGER PRIMARY KEY CHECK(id = 1),
                model_id TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            )",
            [],
        )?;
        self.conn
            .execute("INSERT INTO schema_version (version) VALUES (5)", [])?;
        Ok(())
    }

    fn migrate_v6(&self) -> Result<()> {
        add_column_if_missing(
            &self.conn,
            "translation_cache",
            "target_language",
            "ALTER TABLE translation_cache ADD COLUMN target_language TEXT NOT NULL DEFAULT 'th'",
        )?;
        add_column_if_missing(
            &self.conn,
            "dialogue_history",
            "target_language",
            "ALTER TABLE dialogue_history ADD COLUMN target_language TEXT NOT NULL DEFAULT 'th'",
        )?;
        rebuild_manual_corrections_for_target_language(&self.conn)?;
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS character_metadata (
                profile_id TEXT NOT NULL,
                speaker_name TEXT NOT NULL,
                display_name_th TEXT,
                gender TEXT NOT NULL DEFAULT 'unknown'
                    CHECK(gender IN ('male','female','unknown','narrator')),
                honorific_usage TEXT,
                first_seen_source TEXT,
                first_seen_line INTEGER,
                extract_source TEXT NOT NULL DEFAULT 'ai_proposed'
                    CHECK(extract_source IN ('ai_proposed','user_manual','parser_auto')),
                user_verified INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (profile_id, speaker_name),
                FOREIGN KEY(profile_id) REFERENCES game_profiles(profile_id) ON DELETE CASCADE
            )",
            [],
        )?;
        self.conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_character_metadata_profile_verified
             ON character_metadata(profile_id, user_verified, gender)",
            [],
        )?;
        self.conn
            .execute("DROP INDEX IF EXISTS idx_cache_lookup", [])?;
        self.conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_cache_lookup
             ON translation_cache(source_text, source_language, target_language, prompt_version, model_version)",
            [],
        )?;
        self.conn
            .execute("INSERT INTO schema_version (version) VALUES (6)", [])?;
        Ok(())
    }

    fn migrate_v8(&self) -> Result<()> {
        add_column_if_missing(
            &self.conn,
            "character_metadata",
            "bio_th",
            "ALTER TABLE character_metadata ADD COLUMN bio_th TEXT",
        )?;
        add_column_if_missing(
            &self.conn,
            "character_metadata",
            "personality_th",
            "ALTER TABLE character_metadata ADD COLUMN personality_th TEXT",
        )?;
        add_column_if_missing(
            &self.conn,
            "character_metadata",
            "analysis_confidence",
            "ALTER TABLE character_metadata ADD COLUMN analysis_confidence TEXT NOT NULL DEFAULT 'unknown'",
        )?;
        add_column_if_missing(
            &self.conn,
            "character_metadata",
            "analysis_source",
            "ALTER TABLE character_metadata ADD COLUMN analysis_source TEXT NOT NULL DEFAULT 'parser_auto'",
        )?;
        add_column_if_missing(
            &self.conn,
            "character_metadata",
            "evidence_count",
            "ALTER TABLE character_metadata ADD COLUMN evidence_count INTEGER NOT NULL DEFAULT 0",
        )?;
        self.conn
            .execute("INSERT INTO schema_version (version) VALUES (8)", [])?;
        Ok(())
    }

    /// Records which model and prompt version produced each unit result; rows saved
    /// before this version keep NULL.
    fn migrate_v9(&self) -> Result<()> {
        add_column_if_missing(
            &self.conn,
            "translation_job_unit_results",
            "model_id",
            "ALTER TABLE translation_job_unit_results ADD COLUMN model_id TEXT",
        )?;
        add_column_if_missing(
            &self.conn,
            "translation_job_unit_results",
            "prompt_version",
            "ALTER TABLE translation_job_unit_results ADD COLUMN prompt_version INTEGER",
        )?;
        self.conn
            .execute("INSERT INTO schema_version (version) VALUES (9)", [])?;
        Ok(())
    }

    /// App settings and per-game manual corrections. The legacy `manual_corrections`
    /// table is unique per source text across all games, so corrections that belong
    /// to one game get their own table.
    fn migrate_v10(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS profile_manual_corrections (
                profile_id TEXT NOT NULL,
                source_text TEXT NOT NULL,
                corrected_text TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (profile_id, source_text),
                FOREIGN KEY(profile_id) REFERENCES game_profiles(profile_id) ON DELETE CASCADE
            );
            INSERT OR IGNORE INTO schema_version (version) VALUES (10);",
        )
    }

    /// Per-game setup facts: when character analysis last finished and how the user
    /// finished the character review.
    fn migrate_v12(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS game_setup_facts (
                profile_id TEXT PRIMARY KEY REFERENCES game_profiles(profile_id) ON DELETE CASCADE,
                characters_analyzed_at TEXT,
                character_review TEXT CHECK(character_review IN ('reviewed','skipped'))
            );
            INSERT OR IGNORE INTO schema_version (version) VALUES (12);",
        )
    }

    fn migrate_v2(&self) -> Result<()> {
        // Add columns that may be missing from v1
        // Use ALTER TABLE IF NOT EXISTS pattern via checking
        let columns: Vec<String> = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(translation_cache)")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
            rows.filter_map(|r| r.ok()).collect()
        };

        if !columns.contains(&"source_language".to_string()) {
            self.conn.execute(
                "ALTER TABLE translation_cache ADD COLUMN source_language TEXT",
                [],
            )?;
        }
        if !columns.contains(&"prompt_version".to_string()) {
            self.conn
                .execute(
                    "ALTER TABLE translation_cache ADD COLUMN prompt_version INTEGER NOT NULL DEFAULT 1",
                    [],
                )?;
        }
        if !columns.contains(&"model_version".to_string()) {
            self.conn.execute(
                "ALTER TABLE translation_cache ADD COLUMN model_version TEXT",
                [],
            )?;
        }
        if !columns.contains(&"created_at".to_string()) {
            self.conn.execute(
                "ALTER TABLE translation_cache ADD COLUMN created_at TEXT NOT NULL DEFAULT (datetime('now'))",
                [],
            )?;
        }

        // Create dialogue_history table
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS dialogue_history (
                id INTEGER PRIMARY KEY,
                source_text TEXT NOT NULL,
                translated_text TEXT NOT NULL,
                source_language TEXT,
                speaker TEXT,
                confidence REAL,
                generation_id INTEGER,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            )",
            [],
        )?;

        // Create manual_corrections table (user corrections always override model)
        self.conn.execute(
            "CREATE TABLE IF NOT EXISTS manual_corrections (
                id INTEGER PRIMARY KEY,
                source_text TEXT NOT NULL,
                source_language TEXT,
                corrected_translation TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                UNIQUE(source_text, source_language)
            )",
            [],
        )?;

        self.conn
            .execute("INSERT INTO schema_version (version) VALUES (2)", [])?;
        Ok(())
    }

    pub fn upsert_character_metadata(&self, metadata: CharacterMetadataUpsert) -> Result<()> {
        let speaker_name = metadata.speaker_name.trim();
        let profile_id = metadata.profile_id.trim();
        if speaker_name.is_empty() || profile_id.is_empty() {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let gender = normalize_character_gender(&metadata.gender);
        let extract_source = normalize_character_extract_source(&metadata.extract_source);
        let analysis_confidence =
            normalize_character_analysis_confidence(metadata.analysis_confidence.as_deref());
        let analysis_source =
            normalize_character_analysis_source(metadata.analysis_source.as_deref());
        self.conn.execute(
            "INSERT INTO character_metadata (
                profile_id, speaker_name, display_name_th, gender, honorific_usage,
                first_seen_source, first_seen_line, bio_th, personality_th,
                analysis_confidence, analysis_source, evidence_count, extract_source, user_verified
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(profile_id, speaker_name) DO UPDATE SET
                display_name_th = CASE
                    WHEN excluded.user_verified = 1 THEN excluded.display_name_th
                    ELSE COALESCE(character_metadata.display_name_th, excluded.display_name_th)
                END,
                gender = CASE
                    WHEN excluded.user_verified = 1 THEN excluded.gender
                    WHEN character_metadata.user_verified = 0
                         AND (character_metadata.analysis_source = 'parser_auto'
                              OR (character_metadata.gender = 'unknown'
                                  AND excluded.gender <> 'unknown'))
                    THEN excluded.gender
                    ELSE character_metadata.gender
                END,
                honorific_usage = COALESCE(excluded.honorific_usage, character_metadata.honorific_usage),
                first_seen_source = COALESCE(character_metadata.first_seen_source, excluded.first_seen_source),
                first_seen_line = COALESCE(character_metadata.first_seen_line, excluded.first_seen_line),
                bio_th = CASE
                    WHEN excluded.user_verified = 1
                    THEN COALESCE(excluded.bio_th, character_metadata.bio_th)
                    WHEN character_metadata.user_verified = 0
                         AND character_metadata.analysis_source = 'parser_auto'
                         AND excluded.bio_th IS NOT NULL
                    THEN excluded.bio_th
                    ELSE COALESCE(character_metadata.bio_th, excluded.bio_th)
                END,
                personality_th = CASE
                    WHEN excluded.user_verified = 1
                    THEN COALESCE(excluded.personality_th, character_metadata.personality_th)
                    WHEN character_metadata.user_verified = 0
                         AND character_metadata.analysis_source = 'parser_auto'
                         AND excluded.personality_th IS NOT NULL
                    THEN excluded.personality_th
                    ELSE COALESCE(character_metadata.personality_th, excluded.personality_th)
                END,
                analysis_confidence = CASE
                    WHEN excluded.user_verified = 1 AND excluded.analysis_confidence <> 'unknown'
                    THEN excluded.analysis_confidence
                    WHEN character_metadata.analysis_confidence = 'unknown'
                         AND excluded.analysis_confidence <> 'unknown'
                    THEN excluded.analysis_confidence
                    ELSE character_metadata.analysis_confidence
                END,
                analysis_source = CASE
                    WHEN excluded.user_verified = 1 AND excluded.analysis_source <> 'parser_auto'
                    THEN excluded.analysis_source
                    WHEN character_metadata.analysis_source = 'parser_auto'
                         AND excluded.analysis_source <> 'parser_auto'
                    THEN excluded.analysis_source
                    ELSE character_metadata.analysis_source
                END,
                evidence_count = MAX(character_metadata.evidence_count, excluded.evidence_count),
                extract_source = CASE
                    WHEN excluded.user_verified = 1 THEN excluded.extract_source
                    ELSE character_metadata.extract_source
                END,
                user_verified = CASE
                    WHEN excluded.user_verified = 1 THEN 1
                    ELSE character_metadata.user_verified
                END,
                updated_at = datetime('now')",
            params![
                profile_id,
                speaker_name,
                metadata.display_name_th.as_deref().and_then(empty_to_none),
                gender,
                metadata.honorific_usage.as_deref().and_then(empty_to_none),
                metadata.first_seen_source.as_deref().and_then(empty_to_none),
                metadata.first_seen_line.map(i64::from),
                metadata.bio_th.as_deref().and_then(empty_to_none),
                metadata.personality_th.as_deref().and_then(empty_to_none),
                analysis_confidence,
                analysis_source,
                metadata.evidence_count.map(i64::from).unwrap_or(0),
                extract_source,
                if metadata.user_verified { 1 } else { 0 },
            ],
        )?;
        Ok(())
    }

    pub fn list_character_metadata(&self, profile_id: &str) -> Result<Vec<CharacterMetadata>> {
        let mut stmt = self.conn.prepare(
            "SELECT profile_id, speaker_name, display_name_th, gender, honorific_usage,
                    first_seen_source, first_seen_line, bio_th, personality_th,
                    analysis_confidence, analysis_source, evidence_count,
                    extract_source, user_verified, created_at, updated_at
             FROM character_metadata
             WHERE profile_id = ?1
             ORDER BY evidence_count DESC, lower(speaker_name)",
        )?;
        let rows = stmt.query_map([profile_id], row_to_character_metadata)?;
        rows.collect()
    }

    pub fn propose_character_metadata_from_units(
        &self,
        profile_id: &str,
        units: &[TranslationUnitDraft],
    ) -> Result<Vec<CharacterMetadata>> {
        let mut proposals: BTreeMap<String, CharacterMetadataProposal> = BTreeMap::new();
        for unit in units {
            let explicit_speaker = unit.speaker.as_deref().and_then(empty_to_none);
            let speaker_from_text = if explicit_speaker.is_some() {
                None
            } else {
                speaker_label_from_text(&unit.original_text)
            };
            let Some(raw_speaker) = explicit_speaker.or(speaker_from_text.as_deref()) else {
                continue;
            };
            let speaker_name = raw_speaker.trim().to_string();
            let entry = proposals.entry(speaker_name.clone()).or_insert_with(|| {
                CharacterMetadataProposal {
                    speaker_name,
                    male_lines: 0,
                    female_lines: 0,
                    honorific_usage: detect_honorific_usage(raw_speaker),
                    first_seen_source: Some(unit.source_file.clone()),
                    first_seen_line: Some(unit.line_number as u32),
                    evidence_count: 0,
                }
            });
            entry.evidence_count = entry.evidence_count.saturating_add(1);
            match gendered_speech(&unit.original_text) {
                Some(GenderedSpeech::Male) => entry.male_lines += 1,
                Some(GenderedSpeech::Female) => entry.female_lines += 1,
                None => {}
            }
            if entry.honorific_usage.is_none() {
                entry.honorific_usage = detect_honorific_usage(raw_speaker);
            }
        }

        for proposal in proposals.values() {
            let gender = proposed_gender(proposal.male_lines, proposal.female_lines);
            let bio_th = parser_character_bio(&proposal.speaker_name);
            self.upsert_character_metadata(CharacterMetadataUpsert {
                profile_id: profile_id.to_string(),
                speaker_name: proposal.speaker_name.clone(),
                display_name_th: None,
                gender: gender.to_string(),
                honorific_usage: proposal.honorific_usage.clone(),
                first_seen_source: proposal.first_seen_source.clone(),
                first_seen_line: proposal.first_seen_line,
                bio_th: Some(bio_th),
                personality_th: Some(
                    parser_character_personality(&proposal.speaker_name).to_string(),
                ),
                analysis_confidence: Some(
                    parser_character_confidence(proposal.evidence_count).to_string(),
                ),
                analysis_source: Some("parser_auto".to_string()),
                evidence_count: Some(proposal.evidence_count),
                extract_source: "parser_auto".to_string(),
                user_verified: false,
            })?;
        }

        self.list_character_metadata(profile_id)
    }

    pub fn get_schema_version(&self) -> Result<u32> {
        self.conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM schema_version",
            [],
            |row| row.get(0),
        )
    }

    pub fn get_active_model_id(&self) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT model_id FROM active_model_selection WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()
    }

    pub fn set_active_model_id(&self, model_id: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO active_model_selection (id, model_id, updated_at)
             VALUES (1, ?1, datetime('now'))
             ON CONFLICT(id) DO UPDATE SET
                model_id = excluded.model_id,
                updated_at = datetime('now')",
            params![model_id],
        )?;
        Ok(())
    }

    /// Stored settings over their defaults. A stored value the setting cannot hold is
    /// an error rather than a silent default.
    pub fn get_app_settings(&self) -> Result<AppSettings> {
        let mut settings = AppSettings::default();
        let mut stmt = self.conn.prepare("SELECT key, value FROM app_settings")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (key, value) = row?;
            let parsed = match key.as_str() {
                SETTING_CLOSE_TO_TRAY => {
                    parse_stored_bool(&value).map(|v| settings.close_to_tray = v)
                }
                SETTING_KEEP_AWAKE_DURING_TRANSLATION => {
                    parse_stored_bool(&value).map(|v| settings.keep_awake_during_translation = v)
                }
                SETTING_DEVELOPER_MODE => {
                    parse_stored_bool(&value).map(|v| settings.developer_mode = v)
                }
                SETTING_UI_LANGUAGE => UiLanguage::parse(&value).map(|v| settings.ui_language = v),
                SETTING_THEME => ThemePreference::parse(&value).map(|v| settings.theme = v),
                SETTING_TRANSLATION_ENGINE => {
                    TranslationEngine::parse(&value).map(|v| settings.translation_engine = v)
                }
                _ => continue,
            };
            if parsed.is_none() {
                return Err(rusqlite::Error::FromSqlConversionFailure(
                    1,
                    rusqlite::types::Type::Text,
                    format!("setting '{key}' has the invalid value '{value}'").into(),
                ));
            }
        }
        Ok(settings)
    }

    /// Stored settings, or the defaults when they cannot be read, so unreadable settings
    /// never stop the app from starting. `get_app_settings` still reports the error.
    pub fn app_settings_or_defaults(&self) -> AppSettings {
        self.get_app_settings().unwrap_or_else(|error| {
            eprintln!("[Kotone] Saved settings could not be read; using defaults: {error}");
            AppSettings::default()
        })
    }

    pub fn set_app_settings(&self, update: AppSettingsUpdate) -> Result<AppSettings> {
        let tx = self.conn.unchecked_transaction()?;
        for (key, value) in [
            (
                SETTING_CLOSE_TO_TRAY,
                update.close_to_tray.map(|v| v.to_string()),
            ),
            (
                SETTING_KEEP_AWAKE_DURING_TRANSLATION,
                update.keep_awake_during_translation.map(|v| v.to_string()),
            ),
            (
                SETTING_DEVELOPER_MODE,
                update.developer_mode.map(|v| v.to_string()),
            ),
            (
                SETTING_UI_LANGUAGE,
                update.ui_language.map(|v| v.as_str().to_string()),
            ),
            (SETTING_THEME, update.theme.map(|v| v.as_str().to_string())),
            (
                SETTING_TRANSLATION_ENGINE,
                update.translation_engine.map(|v| v.as_str().to_string()),
            ),
        ] {
            if let Some(value) = value {
                tx.execute(
                    "INSERT INTO app_settings (key, value, updated_at)
                     VALUES (?1, ?2, datetime('now'))
                     ON CONFLICT(key) DO UPDATE SET
                        value = excluded.value,
                        updated_at = excluded.updated_at",
                    params![key, value],
                )?;
            }
        }
        tx.commit()?;
        self.get_app_settings()
    }

    /// Stores the user's correction for one game, replacing an earlier correction of
    /// the same source text.
    pub fn save_profile_manual_correction(
        &self,
        profile_id: &str,
        source_text: &str,
        corrected_text: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO profile_manual_corrections (profile_id, source_text, corrected_text)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(profile_id, source_text) DO UPDATE SET
                corrected_text = excluded.corrected_text,
                updated_at = datetime('now')",
            params![profile_id, source_text, corrected_text],
        )?;
        Ok(())
    }

    /// Corrected text by source text for one game.
    pub fn list_profile_manual_corrections(
        &self,
        profile_id: &str,
    ) -> Result<std::collections::HashMap<String, String>> {
        let mut stmt = self.conn.prepare(
            "SELECT source_text, corrected_text FROM profile_manual_corrections
             WHERE profile_id = ?1",
        )?;
        let rows = stmt.query_map([profile_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect()
    }

    /// Records that character analysis of the game just finished successfully. Returns
    /// false when the game no longer exists; nothing is stored then.
    pub fn record_character_analysis(&self, profile_id: &str) -> Result<bool> {
        let changed = self.conn.execute(
            "INSERT INTO game_setup_facts (profile_id, characters_analyzed_at)
             SELECT ?1, datetime('now')
             WHERE EXISTS (SELECT 1 FROM game_profiles WHERE profile_id = ?1)
             ON CONFLICT(profile_id) DO UPDATE SET
                characters_analyzed_at = excluded.characters_analyzed_at",
            [profile_id],
        )?;
        Ok(changed > 0)
    }

    /// Records how the user finished the character review. Returns false when the game
    /// no longer exists; nothing is stored then.
    pub fn finish_character_review(
        &self,
        profile_id: &str,
        review: CharacterReview,
    ) -> Result<bool> {
        let changed = self.conn.execute(
            "INSERT INTO game_setup_facts (profile_id, character_review)
             SELECT ?1, ?2
             WHERE EXISTS (SELECT 1 FROM game_profiles WHERE profile_id = ?1)
             ON CONFLICT(profile_id) DO UPDATE SET
                character_review = excluded.character_review",
            params![profile_id, review.as_db()],
        )?;
        Ok(changed > 0)
    }

    pub fn get_game_setup_facts(&self, profile_id: &str) -> Result<GameSetupFacts> {
        let stored = self
            .conn
            .query_row(
                "SELECT characters_analyzed_at, character_review FROM game_setup_facts
                 WHERE profile_id = ?1",
                [profile_id],
                |row| {
                    let review: Option<String> = row.get(1)?;
                    let review = review
                        .map(|value| {
                            CharacterReview::parse(&value).ok_or_else(|| {
                                rusqlite::Error::FromSqlConversionFailure(
                                    1,
                                    rusqlite::types::Type::Text,
                                    format!("unknown character review '{value}'").into(),
                                )
                            })
                        })
                        .transpose()?;
                    Ok((row.get::<_, Option<String>>(0)?, review))
                },
            )
            .optional()?;
        let (characters_analyzed_at, character_review) = stored.unwrap_or_default();
        Ok(GameSetupFacts {
            profile_id: profile_id.to_string(),
            characters_analyzed_at,
            character_review,
        })
    }

    /// Deletes the reusable text cache left by the previous on-screen translator.
    /// Games, translation jobs, characters, corrections and settings are not touched.
    pub fn clear_legacy_translation_cache(&self) -> Result<u64> {
        let tx = self.conn.unchecked_transaction()?;
        let mut removed_rows = 0;
        for table in ["translation_cache", "dialogue_history"] {
            removed_rows += tx.execute(&format!("DELETE FROM {table}"), [])? as u64;
        }
        tx.commit()?;
        Ok(removed_rows)
    }

    pub fn profile_table_exists(&self) -> std::result::Result<bool, ProfileError> {
        ProfileRepository::new(&self.conn).profile_table_exists()
    }

    pub fn profile_settings_table_exists(&self) -> std::result::Result<bool, ProfileError> {
        ProfileRepository::new(&self.conn).profile_settings_table_exists()
    }

    pub fn create_game_profile(
        &self,
        request: CreateGameProfileRequest,
    ) -> std::result::Result<ProfileMutationResult, ProfileError> {
        ProfileRepository::new(&self.conn).create_game_profile(request)
    }

    pub fn list_game_profiles(
        &self,
    ) -> std::result::Result<Vec<profiles::GameProfile>, ProfileError> {
        ProfileRepository::new(&self.conn).list_game_profiles()
    }

    pub fn get_game_profile(
        &self,
        profile_id: &str,
    ) -> std::result::Result<Option<profiles::GameProfile>, ProfileError> {
        ProfileRepository::new(&self.conn).get_game_profile(profile_id)
    }

    pub fn update_game_profile(
        &self,
        request: UpdateGameProfileRequest,
    ) -> std::result::Result<ProfileMutationResult, ProfileError> {
        ProfileRepository::new(&self.conn).update_game_profile(request)
    }

    pub fn update_game_profile_settings(
        &self,
        profile_id: &str,
        expected_revision: u64,
        patch: ProfileSettingsPatch,
    ) -> std::result::Result<ProfileMutationResult, ProfileError> {
        ProfileRepository::new(&self.conn).update_game_profile_settings(
            profile_id,
            expected_revision,
            patch,
        )
    }

    /// Deletes a game with its cover row and setup facts in one transaction and returns
    /// the cover file name. Those rows are deleted explicitly rather than through the
    /// foreign key.
    pub fn delete_game_profile(
        &self,
        request: DeleteGameProfileRequest,
    ) -> std::result::Result<(DeleteGameProfileResult, Option<String>), ProfileError> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(profiles::map_db_error)?;
        let cover_file = game_covers::delete_cover_row(&tx, &request.profile_id)
            .map_err(profiles::map_db_error)?;
        tx.execute(
            "DELETE FROM game_setup_facts WHERE profile_id = ?1",
            [&request.profile_id],
        )
        .map_err(profiles::map_db_error)?;
        let deleted = ProfileRepository::new(&tx).delete_game_profile(request)?;
        tx.commit().map_err(profiles::map_db_error)?;
        Ok((deleted, cover_file))
    }

    pub fn get_game_cover(&self, profile_id: &str) -> Result<Option<StoredCover>> {
        game_covers::select_cover(&self.conn, profile_id)
    }

    pub fn list_game_covers(&self) -> Result<Vec<StoredCover>> {
        game_covers::select_all_covers(&self.conn)
    }

    /// Stores a game's cover; `None` when the game no longer exists. See
    /// `game_covers::save_cover_row`.
    pub fn save_game_cover(
        &self,
        profile_id: &str,
        file_name: Option<&str>,
        source: CoverSource,
    ) -> Result<Option<(StoredCover, Option<String>)>> {
        game_covers::save_cover_row(&self.conn, profile_id, file_name, source)
    }

    pub fn duplicate_game_profile(
        &self,
        request: DuplicateGameProfileRequest,
    ) -> std::result::Result<ProfileMutationResult, ProfileError> {
        ProfileRepository::new(&self.conn).duplicate_game_profile(request)
    }

    pub fn match_game_profile(
        &self,
        request: CreateGameProfileRequest,
    ) -> std::result::Result<MatchResult, ProfileError> {
        ProfileRepository::new(&self.conn).match_game_profile(request)
    }

    pub fn relink_game_profile(
        &self,
        request: RelinkGameProfileRequest,
    ) -> std::result::Result<ProfileMutationResult, ProfileError> {
        ProfileRepository::new(&self.conn).relink_game_profile(request)
    }

    pub fn create_translation_job_from_project(
        &self,
        report: &TranslationReadinessReport,
        draft: &TranslationProjectDraft,
    ) -> std::result::Result<TranslationJob, TranslationJobError> {
        TranslationJobRepository::new(&self.conn).create_job_from_project(report, draft)
    }

    pub fn list_translation_jobs(
        &self,
        profile_id: Option<&str>,
    ) -> std::result::Result<Vec<TranslationJob>, TranslationJobError> {
        TranslationJobRepository::new(&self.conn).list_jobs(profile_id)
    }

    pub fn upsert_translation_job_unit_results(
        &self,
        job_id: &str,
        unit_results: &[TranslationJobUnitTranslationResult],
    ) -> std::result::Result<(), TranslationJobError> {
        TranslationJobRepository::new(&self.conn).upsert_unit_results(job_id, unit_results)
    }

    pub fn list_translation_job_unit_results(
        &self,
        job_id: &str,
    ) -> std::result::Result<Vec<TranslationJobUnitTranslationResult>, TranslationJobError> {
        TranslationJobRepository::new(&self.conn).list_unit_results(job_id)
    }

    pub fn get_translation_job(
        &self,
        job_id: &str,
    ) -> std::result::Result<Option<TranslationJob>, TranslationJobError> {
        TranslationJobRepository::new(&self.conn).get_job(job_id)
    }

    pub fn check_translation_job_resume(
        &self,
        job_id: &str,
        current_report: &TranslationReadinessReport,
    ) -> std::result::Result<TranslationJobResumeCheck, TranslationJobError> {
        TranslationJobRepository::new(&self.conn).check_resume(job_id, current_report)
    }

    /// Records that the game's files no longer match the job.
    pub fn mark_translation_job_source_changed(
        &self,
        job_id: &str,
        blockers: &[crate::translation_job::TranslationJobBlocker],
    ) -> std::result::Result<TranslationJob, TranslationJobError> {
        TranslationJobRepository::new(&self.conn).mark_stale_source_changed(job_id, blockers)
    }

    pub fn build_static_patch_artifact(
        &self,
        job_id: &str,
        current_report: &TranslationReadinessReport,
        unit_results: &[crate::translation_job::TranslationJobUnitTranslationResult],
        options: &TranslationJobStaticArtifactBuildOptions,
    ) -> std::result::Result<TranslationJobStaticArtifactBuildResult, TranslationJobError> {
        TranslationJobRepository::new(&self.conn).build_static_patch_artifact(
            job_id,
            current_report,
            unit_results,
            options,
        )
    }

    pub fn run_static_patch_artifact_operation(
        &self,
        job_id: &str,
        current_report: &TranslationReadinessReport,
        operation: TranslationJobStaticPatchOperation,
        options: &TranslationJobStaticPatchOperationOptions,
    ) -> std::result::Result<TranslationJobStaticPatchOperationResult, TranslationJobError> {
        TranslationJobRepository::new(&self.conn).run_static_patch_artifact_operation(
            job_id,
            current_report,
            operation,
            options,
        )
    }

    #[cfg(test)]
    pub(crate) fn set_busy_timeout_for_tests(&self, millis: u64) -> Result<()> {
        self.conn
            .busy_timeout(std::time::Duration::from_millis(millis))
    }

    #[cfg(test)]
    pub(crate) fn execute_profile_test_sql(&self, sql: &str) -> Result<()> {
        self.conn.execute_batch(sql)
    }

    #[cfg(test)]
    pub(crate) fn query_profile_test_i64(&self, sql: &str) -> Result<i64> {
        self.conn.query_row(sql, [], |row| row.get(0))
    }

    #[cfg(test)]
    pub(crate) fn query_profile_test_string(&self, sql: &str) -> Result<String> {
        self.conn.query_row(sql, [], |row| row.get(0))
    }
}

fn row_to_character_metadata(row: &rusqlite::Row<'_>) -> rusqlite::Result<CharacterMetadata> {
    Ok(CharacterMetadata {
        profile_id: row.get(0)?,
        speaker_name: row.get(1)?,
        display_name_th: row.get(2)?,
        gender: row.get(3)?,
        honorific_usage: row.get(4)?,
        first_seen_source: row.get(5)?,
        first_seen_line: row.get::<_, Option<i64>>(6)?.map(|value| value as u32),
        bio_th: row.get(7)?,
        personality_th: row.get(8)?,
        analysis_confidence: row.get(9)?,
        analysis_source: row.get(10)?,
        evidence_count: row.get::<_, i64>(11)?.max(0) as u32,
        extract_source: row.get(12)?,
        user_verified: row.get::<_, i64>(13)? != 0,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

fn normalize_character_gender(value: &str) -> &'static str {
    match value.trim() {
        "male" => "male",
        "female" => "female",
        "narrator" => "narrator",
        _ => "unknown",
    }
}

/// Renames a damaged database together with the files SQLite keeps beside it.
fn set_aside_damaged_database(db_path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let with_suffix = |path: &std::path::Path, suffix: &str| {
        let mut name = path.as_os_str().to_os_string();
        name.push(suffix);
        std::path::PathBuf::from(name)
    };
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let set_aside = with_suffix(db_path, &format!(".damaged-{seconds}"));
    std::fs::rename(db_path, &set_aside)?;
    for suffix in ["-wal", "-shm"] {
        let beside = with_suffix(db_path, suffix);
        if beside.exists() {
            std::fs::rename(&beside, with_suffix(&set_aside, suffix))?;
        }
    }
    Ok(set_aside)
}

fn normalize_character_extract_source(value: &str) -> &'static str {
    match value.trim() {
        "user_manual" => "user_manual",
        "parser_auto" => "parser_auto",
        _ => "ai_proposed",
    }
}

fn normalize_character_analysis_confidence(value: Option<&str>) -> &'static str {
    match value.unwrap_or("unknown").trim() {
        "high" => "high",
        "medium" => "medium",
        "low" => "low",
        _ => "unknown",
    }
}

fn normalize_character_analysis_source(value: Option<&str>) -> &'static str {
    match value.unwrap_or("parser_auto").trim() {
        "ai_deep" => "ai_deep",
        "user_manual" => "user_manual",
        _ => "parser_auto",
    }
}

fn parser_character_confidence(evidence_count: u32) -> &'static str {
    if evidence_count >= 12 {
        "medium"
    } else if evidence_count >= 3 {
        "low"
    } else {
        "unknown"
    }
}

/// What a speaker's name says about them, or "unknown", which the app shows as such.
fn parser_character_personality(speaker_name: &str) -> &'static str {
    let lower = speaker_name.to_ascii_lowercase();
    if lower.contains("cheerful") {
        "ชื่อบอกว่าเป็นคนร่าเริงหรือเป็นมิตร"
    } else if lower.contains("troubled") {
        "ชื่อบอกว่ากำลังกังวลหรือมีปัญหา"
    } else if lower.contains("strange") {
        "ชื่อบอกว่าแปลกหรือเหนือจริง"
    } else if lower.contains("angel") {
        "อยู่ในกลุ่มเทวทูต"
    } else if lower.contains("voice") {
        "เป็นเสียงพูดนอกฉาก"
    } else {
        "unknown"
    }
}

fn parser_character_bio(speaker_name: &str) -> String {
    let lower = speaker_name.to_ascii_lowercase();
    let role = if lower.contains("voice") {
        "เสียงพูดนอกฉาก"
    } else if lower.contains("angel") {
        "เทวทูต"
    } else if lower.contains("god") {
        "เทพเจ้า"
    } else if lower.contains("girl") {
        "ตัวละครหญิง"
    } else if lower.contains("boy") {
        "ตัวละครชาย"
    } else {
        "ตัวละคร"
    };
    format!("{role}ชื่อ {speaker_name} ที่พบในบทพูดของเกม")
}

/// Whose way of speaking a Japanese line shows.
enum GenderedSpeech {
    Male,
    Female,
}

/// Judges one line by the endings of its sentences. An ending counts only at the end of a
/// sentence, because the same kana also occur inside ordinary words (どのような, 構わねえ).
fn gendered_speech(text: &str) -> Option<GenderedSpeech> {
    const MALE_ENDINGS: [&str; 2] = ["ぜ", "ぞ"];
    const ORDINARY_WORDS: [&str; 5] = ["なぜ", "かぜ", "なぞ", "どうぞ", "なにとぞ"];
    const FEMALE_ENDINGS: [&str; 4] = ["かしら", "わね", "わよ", "のよ"];

    let ends_with =
        |sentence: &str, endings: &[&str]| endings.iter().any(|ending| sentence.ends_with(ending));
    let (mut male, mut female) = (0, 0);
    for sentence in text.split(|ch: char| !ch.is_alphanumeric()) {
        let sentence = sentence.trim_end_matches(['ー', 'っ', 'ッ']);
        if ends_with(sentence, &MALE_ENDINGS) && !ends_with(sentence, &ORDINARY_WORDS) {
            male += 1;
        } else if ends_with(sentence, &FEMALE_ENDINGS) {
            female += 1;
        }
    }
    match proposed_gender(male, female) {
        "male" => Some(GenderedSpeech::Male),
        "female" => Some(GenderedSpeech::Female),
        _ => None,
    }
}

/// The gender that clearly more lines speak for; a wrong guess changes every pronoun.
fn proposed_gender(male_lines: u32, female_lines: u32) -> &'static str {
    if male_lines > female_lines.saturating_mul(2) {
        "male"
    } else if female_lines > male_lines.saturating_mul(2) {
        "female"
    } else {
        "unknown"
    }
}

fn detect_honorific_usage(speaker_name: &str) -> Option<String> {
    ["ちゃん", "さん", "くん", "君", "様", "さま"]
        .into_iter()
        .find(|suffix| speaker_name.trim().ends_with(suffix))
        .map(str::to_string)
}

fn speaker_label_from_text(text: &str) -> Option<String> {
    let name = text.trim().strip_suffix(':')?.trim();
    if name.is_empty() || name.len() > 80 {
        return None;
    }
    if !name.chars().any(|ch| ch.is_ascii_alphabetic()) {
        return None;
    }
    if !name.chars().all(|ch| {
        ch.is_ascii_alphanumeric()
            || matches!(
                ch,
                ' ' | '.' | '_' | '-' | '\'' | '"' | '(' | ')' | '[' | ']'
            )
    }) {
        return None;
    }
    Some(name.to_string())
}

fn empty_to_none(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[cfg(test)]
mod cache_version_tests {
    use super::*;

    #[test]
    fn test_schema_migration_idempotent() {
        let cache = TranslationCache::new_in_memory().unwrap();
        // Calling initialize_tables again should not fail
        cache.initialize_tables().unwrap();
        let version = cache.get_schema_version().unwrap();
        assert_eq!(version, 12, "Schema should be at v12");
    }

    #[test]
    fn game_cover_migration_is_idempotent_and_checks_the_source() {
        let cache = TranslationCache::new_in_memory().unwrap();
        cache.initialize_tables().unwrap();
        game_covers::migrate_v11(&cache.conn).unwrap();

        assert_eq!(cache.get_schema_version().unwrap(), 12);
        assert_eq!(
            count_rows(
                &cache.conn,
                "SELECT COUNT(*) FROM schema_version WHERE version = 11"
            )
            .unwrap(),
            1
        );
        assert_eq!(
            table_columns(&cache.conn, "game_profile_covers").unwrap(),
            ["profile_id", "file_name", "source", "updated_at"]
        );
        cache.conn.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        assert!(cache
            .conn
            .execute(
                "INSERT INTO game_profile_covers (profile_id, source, updated_at)
                 VALUES ('gp_x', 'guessed', datetime('now'))",
                [],
            )
            .is_err());
        cache
            .conn
            .execute(
                "INSERT INTO game_profile_covers (profile_id, source, updated_at)
                 VALUES ('gp_x', 'none_found', datetime('now'))",
                [],
            )
            .unwrap();
    }

    fn add_setup_fixture_game(cache: &TranslationCache, folder: &str) -> String {
        cache
            .create_game_profile(CreateGameProfileRequest {
                analysis_id: format!("analysis-{folder}"),
                display_name: "Setup Facts Fixture".to_string(),
                canonical_installation_path: std::env::temp_dir()
                    .join(folder)
                    .to_string_lossy()
                    .into_owned(),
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
                preferred_delivery_mode: profiles::PreferredDeliveryMode::Auto,
                source_language_override: None,
                user_notes: None,
            })
            .expect("create profile")
            .profile
            .profile_id
    }

    #[test]
    fn game_setup_facts_migration_is_idempotent_and_checks_the_review() {
        let cache = TranslationCache::new_in_memory().unwrap();
        let profile_id = add_setup_fixture_game(&cache, "kotone-setup-facts-a");
        cache.record_character_analysis(&profile_id).unwrap();

        cache.initialize_tables().unwrap();
        cache.migrate_v12().unwrap();

        assert_eq!(cache.get_schema_version().unwrap(), 12);
        assert_eq!(
            count_rows(
                &cache.conn,
                "SELECT COUNT(*) FROM schema_version WHERE version = 12"
            )
            .unwrap(),
            1
        );
        assert_eq!(
            table_columns(&cache.conn, "game_setup_facts").unwrap(),
            ["profile_id", "characters_analyzed_at", "character_review"]
        );
        assert!(
            cache
                .get_game_setup_facts(&profile_id)
                .unwrap()
                .characters_analyzed_at
                .is_some(),
            "a stored fact survives running the migration again"
        );
        cache.conn.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        assert!(cache
            .conn
            .execute(
                "INSERT INTO game_setup_facts (profile_id, character_review) VALUES ('gp_x', 'maybe')",
                [],
            )
            .is_err());
    }

    #[test]
    fn game_setup_facts_record_analysis_and_review_and_round_trip() {
        let cache = TranslationCache::new_in_memory().unwrap();
        let profile_id = add_setup_fixture_game(&cache, "kotone-setup-facts-a");

        assert_eq!(
            cache.get_game_setup_facts(&profile_id).unwrap(),
            GameSetupFacts {
                profile_id: profile_id.clone(),
                characters_analyzed_at: None,
                character_review: None,
            }
        );

        assert!(cache.record_character_analysis(&profile_id).unwrap());
        let analyzed = cache.get_game_setup_facts(&profile_id).unwrap();
        assert!(analyzed.characters_analyzed_at.is_some());
        assert_eq!(analyzed.character_review, None);

        assert!(cache
            .finish_character_review(&profile_id, CharacterReview::Skipped)
            .unwrap());
        let skipped = cache.get_game_setup_facts(&profile_id).unwrap();
        assert_eq!(skipped.character_review, Some(CharacterReview::Skipped));
        assert_eq!(
            skipped.characters_analyzed_at, analyzed.characters_analyzed_at,
            "finishing the review keeps the analysis time"
        );

        assert!(cache
            .finish_character_review(&profile_id, CharacterReview::Reviewed)
            .unwrap());
        assert!(cache.record_character_analysis(&profile_id).unwrap());
        let reviewed = cache.get_game_setup_facts(&profile_id).unwrap();
        assert_eq!(reviewed.character_review, Some(CharacterReview::Reviewed));
        assert!(reviewed.characters_analyzed_at.is_some());

        assert_eq!(
            serde_json::to_value(&reviewed).unwrap()["character_review"],
            "reviewed"
        );
        assert_eq!(
            CharacterReview::parse("skipped"),
            Some(CharacterReview::Skipped)
        );
        assert_eq!(CharacterReview::parse("Skipped"), None);
    }

    #[test]
    fn game_setup_facts_are_not_stored_for_a_missing_game() {
        let cache = TranslationCache::new_in_memory().unwrap();

        assert!(!cache.record_character_analysis("gp_missing").unwrap());
        assert!(!cache
            .finish_character_review("gp_missing", CharacterReview::Reviewed)
            .unwrap());
        assert_eq!(
            count_rows(&cache.conn, "SELECT COUNT(*) FROM game_setup_facts").unwrap(),
            0
        );
    }

    #[test]
    fn deleting_a_game_deletes_its_setup_facts_explicitly() {
        let cache = TranslationCache::new_in_memory().unwrap();
        let profile_id = add_setup_fixture_game(&cache, "kotone-setup-facts-a");
        let kept_id = add_setup_fixture_game(&cache, "kotone-setup-facts-b");
        for id in [&profile_id, &kept_id] {
            cache.record_character_analysis(id).unwrap();
            cache
                .finish_character_review(id, CharacterReview::Skipped)
                .unwrap();
        }
        cache.conn.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
        let revision = cache
            .get_game_profile(&profile_id)
            .unwrap()
            .expect("profile")
            .revision;

        let stale = cache.delete_game_profile(DeleteGameProfileRequest {
            profile_id: profile_id.clone(),
            expected_revision: revision + 1,
        });
        assert!(stale.is_err(), "a refused delete keeps the facts");
        assert_eq!(
            cache
                .get_game_setup_facts(&profile_id)
                .unwrap()
                .character_review,
            Some(CharacterReview::Skipped)
        );

        cache
            .delete_game_profile(DeleteGameProfileRequest {
                profile_id: profile_id.clone(),
                expected_revision: revision,
            })
            .expect("delete profile");

        assert_eq!(
            count_rows(&cache.conn, "SELECT COUNT(*) FROM game_setup_facts").unwrap(),
            1
        );
        assert_eq!(
            cache.get_game_setup_facts(&profile_id).unwrap(),
            GameSetupFacts {
                profile_id: profile_id.clone(),
                characters_analyzed_at: None,
                character_review: None,
            }
        );
        assert_eq!(
            cache
                .get_game_setup_facts(&kept_id)
                .unwrap()
                .character_review,
            Some(CharacterReview::Skipped)
        );
    }

    #[test]
    fn app_settings_default_to_background_mode_thai_follow_windows_and_no_developer_mode() {
        let cache = TranslationCache::new_in_memory().unwrap();

        assert_eq!(
            cache.get_app_settings().unwrap(),
            AppSettings {
                close_to_tray: true,
                keep_awake_during_translation: true,
                ui_language: UiLanguage::Th,
                theme: ThemePreference::System,
                developer_mode: false,
                translation_engine: TranslationEngine::Local,
            }
        );
    }

    #[test]
    fn app_settings_round_trip_and_partial_updates_keep_other_values() {
        let cache = TranslationCache::new_in_memory().unwrap();

        let saved = cache
            .set_app_settings(AppSettingsUpdate {
                close_to_tray: Some(false),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            saved,
            AppSettings {
                close_to_tray: false,
                ..AppSettings::default()
            }
        );

        let saved = cache
            .set_app_settings(AppSettingsUpdate {
                keep_awake_during_translation: Some(false),
                ui_language: Some(UiLanguage::En),
                theme: Some(ThemePreference::Light),
                developer_mode: Some(true),
                translation_engine: Some(TranslationEngine::Gemini),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            saved,
            AppSettings {
                close_to_tray: false,
                keep_awake_during_translation: false,
                ui_language: UiLanguage::En,
                theme: ThemePreference::Light,
                developer_mode: true,
                translation_engine: TranslationEngine::Gemini,
            }
        );
        assert_eq!(cache.get_app_settings().unwrap(), saved);

        let saved = cache
            .set_app_settings(AppSettingsUpdate {
                theme: Some(ThemePreference::Dark),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(saved.theme, ThemePreference::Dark);
        assert_eq!(saved.ui_language, UiLanguage::En);
    }

    #[test]
    fn app_settings_migration_is_idempotent_and_keeps_saved_values() {
        let cache = TranslationCache::new_in_memory().unwrap();
        let saved = cache
            .set_app_settings(AppSettingsUpdate {
                close_to_tray: Some(false),
                keep_awake_during_translation: Some(false),
                ui_language: Some(UiLanguage::En),
                theme: Some(ThemePreference::Dark),
                developer_mode: Some(true),
                translation_engine: Some(TranslationEngine::Colab),
            })
            .unwrap();

        cache.initialize_tables().unwrap();
        cache.migrate_v10().unwrap();

        assert_eq!(cache.get_schema_version().unwrap(), 12);
        assert_eq!(
            count_rows(
                &cache.conn,
                "SELECT COUNT(*) FROM schema_version WHERE version = 10"
            )
            .unwrap(),
            1
        );
        assert_eq!(cache.get_app_settings().unwrap(), saved);
    }

    #[test]
    fn app_settings_reject_an_unreadable_stored_value() {
        for (key, value) in [
            ("close_to_tray", "maybe"),
            ("developer_mode", "1"),
            ("ui_language", "jp"),
            ("theme", "Dark"),
            ("translation_engine", "cloud"),
        ] {
            let cache = TranslationCache::new_in_memory().unwrap();
            cache
                .conn
                .execute(
                    "INSERT INTO app_settings (key, value, updated_at)
                     VALUES (?1, ?2, datetime('now'))",
                    params![key, value],
                )
                .unwrap();

            let error = cache.get_app_settings().expect_err("invalid value");
            assert!(error.to_string().contains(key), "{error}");
        }
    }

    #[test]
    fn startup_settings_use_thai_when_the_language_is_missing_or_unreadable() {
        let cache = TranslationCache::new_in_memory().unwrap();
        assert_eq!(cache.app_settings_or_defaults().ui_language, UiLanguage::Th);

        cache
            .conn
            .execute(
                "INSERT INTO app_settings (key, value, updated_at)
                 VALUES ('ui_language', 'jp', datetime('now'))",
                [],
            )
            .unwrap();
        assert!(cache.get_app_settings().is_err());
        assert_eq!(cache.app_settings_or_defaults(), AppSettings::default());
        assert_eq!(cache.app_settings_or_defaults().ui_language, UiLanguage::Th);

        let unknown: std::result::Result<AppSettingsUpdate, _> =
            serde_json::from_value(serde_json::json!({ "uiLanguage": "jp" }));
        assert!(unknown.is_err(), "an unknown language is never stored");
    }

    #[test]
    fn app_settings_update_rejects_unknown_fields_and_values() {
        let update: std::result::Result<AppSettingsUpdate, _> =
            serde_json::from_value(serde_json::json!({ "close_to_tray": false }));
        assert!(update.is_err(), "snake_case keys must not be ignored");

        let update: std::result::Result<AppSettingsUpdate, _> =
            serde_json::from_value(serde_json::json!({ "theme": "sepia" }));
        assert!(update.is_err(), "an unknown theme must not be stored");

        let update: AppSettingsUpdate = serde_json::from_value(serde_json::json!({
            "keepAwakeDuringTranslation": false,
            "uiLanguage": "en",
            "theme": "system",
            "developerMode": true
        }))
        .unwrap();
        assert_eq!(
            update,
            AppSettingsUpdate {
                keep_awake_during_translation: Some(false),
                ui_language: Some(UiLanguage::En),
                theme: Some(ThemePreference::System),
                developer_mode: Some(true),
                ..Default::default()
            }
        );
    }

    #[test]
    fn clearing_the_legacy_cache_keeps_every_other_table() {
        let cache = TranslationCache::new_in_memory().unwrap();
        cache
            .conn
            .execute_batch(
                "INSERT INTO translation_cache
                     (source_text, translated_text, source_language, target_language, prompt_version, model_version)
                     VALUES ('こんにちは', 'สวัสดี', 'ja', 'th', 1, 'legacy-model'),
                            ('さようなら', 'ลาก่อน', 'ja', 'th', 1, 'legacy-model');
                 INSERT INTO dialogue_history
                     (source_text, translated_text, source_language, target_language, generation_id)
                     VALUES ('こんにちは', 'สวัสดี', 'ja', 'th', 1);
                 INSERT INTO manual_corrections
                     (source_text, source_language, target_language, corrected_translation)
                     VALUES ('こんにちは', 'ja', 'th', 'หวัดดี');",
            )
            .unwrap();
        cache.set_active_model_id("gemma-4-E2B-it-Q4_K_M").unwrap();
        cache
            .set_app_settings(AppSettingsUpdate {
                close_to_tray: Some(false),
                ..Default::default()
            })
            .unwrap();
        let kept_tables = [
            "manual_corrections",
            "active_model_selection",
            "app_settings",
            "game_profiles",
            "translation_jobs",
            "translation_job_unit_results",
            "character_metadata",
            "profile_manual_corrections",
        ];
        let kept_counts_before = kept_tables.map(|table| {
            count_rows(&cache.conn, &format!("SELECT COUNT(*) FROM {table}")).unwrap()
        });

        assert_eq!(cache.clear_legacy_translation_cache().unwrap(), 3);

        for table in ["translation_cache", "dialogue_history"] {
            let rows = count_rows(&cache.conn, &format!("SELECT COUNT(*) FROM {table}")).unwrap();
            assert_eq!(rows, 0, "{table} is legacy cache and must be emptied");
        }
        let kept_counts_after = kept_tables.map(|table| {
            count_rows(&cache.conn, &format!("SELECT COUNT(*) FROM {table}")).unwrap()
        });
        assert_eq!(kept_counts_after, kept_counts_before);
        assert_eq!(kept_counts_after[..3], [1, 1, 1]);
        assert_eq!(cache.clear_legacy_translation_cache().unwrap(), 0);
    }

    #[test]
    fn legacy_translation_tables_and_rows_survive_reinitialization() {
        let cache = TranslationCache::new_in_memory().unwrap();
        cache
            .conn
            .execute_batch(
                "INSERT INTO translation_cache
                     (source_text, translated_text, source_language, target_language, prompt_version, model_version)
                     VALUES ('こんにちは', 'สวัสดี', 'ja', 'th', 1, 'legacy-model');
                 INSERT INTO manual_corrections
                     (source_text, source_language, target_language, corrected_translation)
                     VALUES ('こんにちは', 'ja', 'th', 'หวัดดี');
                 INSERT INTO dialogue_history
                     (source_text, translated_text, source_language, target_language, generation_id)
                     VALUES ('こんにちは', 'สวัสดี', 'ja', 'th', 1);",
            )
            .unwrap();

        cache.initialize_tables().unwrap();

        for table in [
            "translation_cache",
            "manual_corrections",
            "dialogue_history",
        ] {
            let rows = count_rows(&cache.conn, &format!("SELECT COUNT(*) FROM {table}")).unwrap();
            assert_eq!(
                rows, 1,
                "{table} rows from an existing database must be kept"
            );
        }
    }

    #[test]
    fn unit_result_provenance_migration_keeps_existing_rows_as_unknown() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "
            CREATE TABLE schema_version (
                version INTEGER PRIMARY KEY,
                applied_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            INSERT INTO schema_version (version) VALUES (8);
            CREATE TABLE translation_job_unit_results (
                job_id TEXT NOT NULL,
                unit_id TEXT NOT NULL,
                result_state TEXT NOT NULL,
                accepted INTEGER NOT NULL DEFAULT 0,
                result_json TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (job_id, unit_id)
            );
            INSERT INTO translation_job_unit_results (job_id, unit_id, result_state, accepted, result_json)
            VALUES ('job', 'unit', 'accepted', 1, '{}');
            ",
        )
        .unwrap();
        let cache = TranslationCache { conn };

        cache.initialize_tables().unwrap();
        cache.initialize_tables().unwrap();

        let columns = table_columns(&cache.conn, "translation_job_unit_results").unwrap();
        assert!(columns.iter().any(|column| column == "model_id"));
        assert!(columns.iter().any(|column| column == "prompt_version"));
        let (model_id, prompt_version): (Option<String>, Option<i64>) = cache
            .conn
            .query_row(
                "SELECT model_id, prompt_version FROM translation_job_unit_results",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((model_id, prompt_version), (None, None));
        assert_eq!(cache.get_schema_version().unwrap(), 12);
    }

    #[test]
    fn test_active_model_selection_schema_round_trips() {
        let cache = TranslationCache::new_in_memory().unwrap();
        assert_eq!(cache.get_active_model_id().unwrap(), None);

        cache.set_active_model_id("gemma-4-E2B-it-Q4_K_M").unwrap();
        assert_eq!(
            cache.get_active_model_id().unwrap().as_deref(),
            Some("gemma-4-E2B-it-Q4_K_M")
        );

        cache.initialize_tables().unwrap();
        assert_eq!(
            cache.get_active_model_id().unwrap().as_deref(),
            Some("gemma-4-E2B-it-Q4_K_M")
        );
    }

    #[test]
    fn storage_diagnostics_reports_the_active_persistent_database_path() {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock before unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("kotone-cache-diagnostics-{unique}"));
        fs::create_dir_all(&root).expect("create temp diagnostic root");
        let database_path = root.join("translation_cache.db");

        let cache = TranslationCache::new_persistent(&database_path)
            .expect("create persistent diagnostic cache");
        let diagnostics = cache
            .storage_diagnostics()
            .expect("read persistent cache diagnostics")
            .with_durable_snapshot();
        drop(cache);
        fs::remove_dir_all(&root).expect("remove temp diagnostic root");

        assert_eq!(
            diagnostics.database_path.as_deref(),
            Some(database_path.to_string_lossy().as_ref())
        );
        assert_eq!(diagnostics.integrity_check.as_deref(), Some("ok"));
        assert_eq!(diagnostics.durable_read_error, None);
    }

    #[test]
    fn storage_diagnostics_reports_why_in_memory_cache_has_no_durable_snapshot() {
        let diagnostics = TranslationCache::new_in_memory()
            .expect("create in-memory cache")
            .storage_diagnostics()
            .expect("read in-memory diagnostics")
            .with_durable_snapshot();

        assert_eq!(diagnostics.database_path, None);
        assert_eq!(diagnostics.integrity_check, None);
        assert_eq!(diagnostics.durable_profile_count, None);
        assert!(diagnostics.durable_read_error.is_some());
    }

    #[test]
    fn storage_diagnostics_compares_live_and_fresh_read_only_persistent_counts() {
        use std::fs;
        use std::time::{SystemTime, UNIX_EPOCH};

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock before unix epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("kotone-cache-durable-diagnostics-{unique}"));
        fs::create_dir_all(&root).expect("create temp diagnostic root");
        let database_path = root.join("translation_cache.db");

        let cache = TranslationCache::new_persistent(&database_path)
            .expect("create persistent diagnostic cache");
        let initial = cache
            .storage_diagnostics()
            .expect("read initial diagnostics");
        assert_eq!(initial.character_metadata_count, 0);

        let writer = Connection::open(&database_path).expect("open second persistent connection");
        writer
            .execute(
                "INSERT INTO game_profiles (
                    profile_id, identity_key, display_name, canonical_installation_path,
                    engine, engine_confidence, safety_classification, capability_static_patch,
                    capability_game_bridge, capability_overlay, analysis_id, analysis_fingerprint,
                    preferred_delivery_mode
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    "durable-profile",
                    "durable-identity",
                    "Durable game",
                    root.to_string_lossy(),
                    "test",
                    "high",
                    "safe",
                    "supported",
                    "unsupported",
                    "supported",
                    "durable-analysis",
                    "durable-fingerprint",
                    "overlay",
                ],
            )
            .expect("write profile through second connection");
        writer
            .execute(
                "INSERT INTO character_metadata (profile_id, speaker_name) VALUES (?1, ?2)",
                params!["durable-profile", "Durable Speaker"],
            )
            .expect("write character metadata through second connection");
        drop(writer);

        let diagnostics = cache
            .storage_diagnostics()
            .expect("read refreshed diagnostics")
            .with_durable_snapshot();
        drop(cache);
        fs::remove_dir_all(&root).expect("remove temp diagnostic root");

        assert!(diagnostics.connection_autocommit);
        assert_eq!(diagnostics.character_metadata_count, 1);
        assert_eq!(diagnostics.durable_profile_count, Some(1));
        assert_eq!(diagnostics.durable_character_metadata_count, Some(1));
        assert_eq!(diagnostics.durable_read_error, None);
    }

    #[test]
    fn list_character_metadata_orders_by_evidence_then_speaker_name() {
        let cache = TranslationCache::new_in_memory().expect("create cache");
        cache
            .conn
            .execute(
                "INSERT INTO game_profiles (
                    profile_id, identity_key, display_name, canonical_installation_path,
                    engine, engine_confidence, safety_classification, capability_static_patch,
                    capability_game_bridge, capability_overlay, analysis_id, analysis_fingerprint,
                    preferred_delivery_mode
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    "character-order-profile",
                    "character-order-identity",
                    "Character order fixture",
                    "C:/character-order-fixture",
                    "test",
                    "high",
                    "safe",
                    "supported",
                    "unsupported",
                    "supported",
                    "character-order-analysis",
                    "character-order-fingerprint",
                    "overlay",
                ],
            )
            .expect("insert profile");

        for (speaker_name, evidence_count) in
            [("Beta", 1), ("High", 99), ("Alpha", 1), ("Middle", 9)]
        {
            cache
                .upsert_character_metadata(CharacterMetadataUpsert {
                    profile_id: "character-order-profile".to_string(),
                    speaker_name: speaker_name.to_string(),
                    display_name_th: None,
                    gender: "unknown".to_string(),
                    honorific_usage: None,
                    first_seen_source: None,
                    first_seen_line: None,
                    bio_th: None,
                    personality_th: None,
                    analysis_confidence: None,
                    analysis_source: None,
                    evidence_count: Some(evidence_count),
                    extract_source: "parser_auto".to_string(),
                    user_verified: false,
                })
                .expect("insert character metadata");
        }

        let speaker_names = cache
            .list_character_metadata("character-order-profile")
            .expect("list character metadata")
            .into_iter()
            .map(|row| row.speaker_name)
            .collect::<Vec<_>>();

        assert_eq!(speaker_names, ["High", "Middle", "Alpha", "Beta"]);
    }

    #[test]
    fn a_damaged_database_is_kept_aside_and_replaced_but_a_busy_folder_is_not() {
        let folder = std::env::temp_dir().join(format!("kotone_damaged_db_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let db_path = folder.join("translation_cache.db");
        let (created, set_aside) = TranslationCache::open_or_replace_damaged(&db_path).unwrap();
        drop(created);
        assert_eq!(set_aside, None, "a missing database is simply created");
        std::fs::write(&db_path, vec![b'x'; 8192]).unwrap();

        let (replaced, set_aside) = TranslationCache::open_or_replace_damaged(&db_path).unwrap();
        let usable = replaced.get_schema_version().unwrap();
        drop(replaced);
        let set_aside = set_aside.expect("the damaged file is kept");
        let kept = std::fs::read(&set_aside).unwrap();
        // A folder in the database's place cannot be opened, and nothing may be moved for it.
        let folder_path = folder.join("a folder");
        std::fs::create_dir_all(&folder_path).unwrap();
        let refused = TranslationCache::open_or_replace_damaged(&folder_path).is_err();
        let folder_kept = folder_path.is_dir();
        let _ = std::fs::remove_dir_all(&folder);

        assert!(usable > 0);
        assert_eq!(kept, vec![b'x'; 8192]);
        assert!(refused && folder_kept);
    }

    #[test]
    fn character_notes_shown_to_the_user_use_plain_words() {
        for speaker_name in ["Shimokitzawa", "Angel", "Voice", "\"Cheerful Man\""] {
            let bio = parser_character_bio(speaker_name);
            assert!(bio.contains(speaker_name), "{bio}");
            for note in [bio.as_str(), parser_character_personality(speaker_name)] {
                for internal_word in ["parser", "AI review", "bio", "label"] {
                    assert!(!note.contains(internal_word), "{note}");
                }
            }
        }
    }

    #[test]
    fn a_characters_gender_follows_sentence_endings_not_words_that_contain_them() {
        let gender = |lines: &[&str]| {
            let (mut male, mut female) = (0, 0);
            for line in lines {
                match gendered_speech(line) {
                    Some(GenderedSpeech::Male) => male += 1,
                    Some(GenderedSpeech::Female) => female += 1,
                    None => {}
                }
            }
            proposed_gender(male, female)
        };

        for line in [
            "行くぜ！",
            "任せるぜ",
            "そこだぞっ！",
            "いくぞー！　ついてこい",
        ] {
            assert_eq!(gender(&[line]), "male", "{line}");
        }
        for line in [
            "そうかしら",
            "行くわよ！",
            "いいのよ、別に。",
            "きれいだわね",
        ] {
            assert_eq!(gender(&[line]), "female", "{line}");
        }
        for line in [
            "どのような ご用件でしょう。",
            "夢のような話だ",
            "構わねえ。",
            "そのように伝えます",
            "どうぞ、こちらへ。",
            "なぜ？",
            "Good morning!",
        ] {
            assert_eq!(gender(&[line]), "unknown", "{line}");
        }
        assert_eq!(
            gender(&["行くぞ", "急ぐぞ！", "やるぜ", "いいのよ"]),
            "male",
            "one line in another voice does not decide"
        );
        assert_eq!(gender(&["行くぞ", "いいのよ"]), "unknown");
    }
}
