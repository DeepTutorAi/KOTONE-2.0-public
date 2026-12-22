use crate::profiles::{
    test_installation_status_from_probe_results, CreateGameProfileRequest,
    DuplicateGameProfileRequest, InstallationStatus, MatchKind, PreferredDeliveryMode,
    ProfileError, ProfileSettingsPatch, RelinkGameProfileRequest, UpdateGameProfileRequest,
};
use crate::translation_project::{TranslationUnitDraft, TranslationUnitKind};
use crate::translator::cache::{CharacterMetadataUpsert, TranslationCache};
use rusqlite::Connection;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

static TEMP_DIR_COUNTER: AtomicU32 = AtomicU32::new(0);

fn temp_db_path(name: &str) -> PathBuf {
    let seq = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "kotone_k22_profile_test_{}_{}_{}",
        std::process::id(),
        seq,
        name
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp test directory");
    dir.join("translation_cache.db")
}

fn cleanup_db(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

fn write_fixture_executable(root: &Path, filename: &str) -> PathBuf {
    std::fs::create_dir_all(root).expect("create fixture root");
    let executable = root.join(filename);
    std::fs::write(&executable, b"fixture executable").expect("write fixture executable");
    executable
}

fn renpy_request(root: &str, exe: &str, hash: Option<&str>) -> CreateGameProfileRequest {
    CreateGameProfileRequest {
        analysis_id: "analysis-renpy".to_string(),
        display_name: "Moonlit VN".to_string(),
        canonical_installation_path: root.to_string(),
        canonical_executable_path: Some(exe.to_string()),
        executable_filename: Some("Game.exe".to_string()),
        engine: "renpy".to_string(),
        engine_confidence: "high".to_string(),
        safety_classification: "safe_offline".to_string(),
        capability_static_patch: "candidate".to_string(),
        capability_game_bridge: "manual_review".to_string(),
        capability_overlay: "recommended_fallback".to_string(),
        executable_architecture: Some("x64".to_string()),
        executable_file_size: Some(1024),
        executable_last_modified_unix_secs: Some(1_781_000_000),
        executable_sha256: hash.map(str::to_string),
        preferred_delivery_mode: PreferredDeliveryMode::Overlay,
        source_language_override: Some("ja".to_string()),
        user_notes: None,
    }
}

fn renpy_request_for_paths(
    root: &Path,
    executable: &Path,
    hash: Option<&str>,
) -> CreateGameProfileRequest {
    renpy_request(&root.to_string_lossy(), &executable.to_string_lossy(), hash)
}

fn anticheat_request() -> CreateGameProfileRequest {
    CreateGameProfileRequest {
        analysis_id: "analysis-risk".to_string(),
        display_name: "Online Risk".to_string(),
        canonical_installation_path: "C:\\Games\\Risk".to_string(),
        canonical_executable_path: Some("C:\\Games\\Risk\\Game.exe".to_string()),
        executable_filename: Some("Game.exe".to_string()),
        engine: "unity_mono".to_string(),
        engine_confidence: "high".to_string(),
        safety_classification: "online_or_anti_cheat_risk".to_string(),
        capability_static_patch: "unsupported".to_string(),
        capability_game_bridge: "blocked".to_string(),
        capability_overlay: "restricted".to_string(),
        executable_architecture: Some("x64".to_string()),
        executable_file_size: Some(4096),
        executable_last_modified_unix_secs: Some(1_781_000_000),
        executable_sha256: Some("risk-hash".to_string()),
        preferred_delivery_mode: PreferredDeliveryMode::GameBridge,
        source_language_override: None,
        user_notes: None,
    }
}

#[test]
fn k22_profile_migration_creates_tables_on_existing_cache_database() {
    let cache = TranslationCache::new_in_memory().expect("create in-memory db");

    assert_eq!(cache.get_schema_version().expect("schema version"), 12);
    assert!(cache.profile_table_exists().expect("profile table exists"));
    assert!(cache
        .profile_settings_table_exists()
        .expect("profile settings table exists"));
}

#[test]
fn k3_character_metadata_round_trips_and_preserves_verified_gender() {
    let root = std::env::temp_dir().join("kotone_character_metadata_profile");
    let exe = write_fixture_executable(&root, "Game.exe");
    let cache = TranslationCache::new_in_memory().expect("create db");
    let created = cache
        .create_game_profile(renpy_request_for_paths(&root, &exe, Some("character-hash")))
        .expect("create profile");

    cache
        .upsert_character_metadata(CharacterMetadataUpsert {
            profile_id: created.profile.profile_id.clone(),
            speaker_name: "琴音".to_string(),
            display_name_th: Some("โคโตเนะ".to_string()),
            gender: "female".to_string(),
            honorific_usage: None,
            first_seen_source: Some("game/script.rpy".to_string()),
            first_seen_line: Some(42),
            bio_th: Some("นักเรียนที่คุยกับผู้เล่น".to_string()),
            personality_th: Some("ใจเย็น".to_string()),
            analysis_confidence: Some("medium".to_string()),
            analysis_source: Some("user_manual".to_string()),
            evidence_count: Some(3),
            extract_source: "user_manual".to_string(),
            user_verified: true,
        })
        .expect("upsert verified character");

    let units = vec![TranslationUnitDraft {
        unit_id: "unit-1".to_string(),
        kind: TranslationUnitKind::SpeakerDialogue,
        source_file: "game/script.rpy".to_string(),
        line_number: 99,
        original_text: "行くぞ".to_string(),
        speaker: Some("琴音".to_string()),
        source_fingerprint_sha256: "fingerprint".to_string(),
    }];
    cache
        .propose_character_metadata_from_units(&created.profile.profile_id, &units)
        .expect("propose metadata");

    let rows = cache
        .list_character_metadata(&created.profile.profile_id)
        .expect("list metadata");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].gender, "female");
    assert!(rows[0].user_verified);
    assert_eq!(rows[0].display_name_th.as_deref(), Some("โคโตเนะ"));
    assert_eq!(rows[0].bio_th.as_deref(), Some("นักเรียนที่คุยกับผู้เล่น"));
    assert_eq!(rows[0].personality_th.as_deref(), Some("ใจเย็น"));
    assert_eq!(rows[0].analysis_confidence, "medium");
    assert_eq!(rows[0].analysis_source, "user_manual");
    assert_eq!(rows[0].evidence_count, 3);
}

#[test]
fn k3_character_metadata_proposes_gender_without_verifying_it() {
    let root = std::env::temp_dir().join("kotone_character_metadata_proposal");
    let exe = write_fixture_executable(&root, "Game.exe");
    let cache = TranslationCache::new_in_memory().expect("create db");
    let created = cache
        .create_game_profile(renpy_request_for_paths(&root, &exe, Some("proposal-hash")))
        .expect("create profile");

    let units = vec![
        TranslationUnitDraft {
            unit_id: "unit-1".to_string(),
            kind: TranslationUnitKind::SpeakerDialogue,
            source_file: "game/script.rpy".to_string(),
            line_number: 7,
            original_text: "そうかしら".to_string(),
            speaker: Some("先輩ちゃん".to_string()),
            source_fingerprint_sha256: "fingerprint-a".to_string(),
        },
        TranslationUnitDraft {
            unit_id: "unit-2".to_string(),
            kind: TranslationUnitKind::SpeakerDialogue,
            source_file: "game/script.rpy".to_string(),
            line_number: 8,
            original_text: "任せるぜ".to_string(),
            speaker: Some("田中くん".to_string()),
            source_fingerprint_sha256: "fingerprint-b".to_string(),
        },
    ];

    let rows = cache
        .propose_character_metadata_from_units(&created.profile.profile_id, &units)
        .expect("propose metadata");

    let senpai = rows
        .iter()
        .find(|row| row.speaker_name == "先輩ちゃん")
        .expect("senpai metadata");
    assert_eq!(senpai.gender, "female");
    assert_eq!(senpai.honorific_usage.as_deref(), Some("ちゃん"));
    assert!(senpai
        .bio_th
        .as_deref()
        .unwrap_or("")
        .contains("先輩ちゃん"));
    assert_eq!(senpai.analysis_source, "parser_auto");
    assert_eq!(senpai.evidence_count, 1);
    assert!(!senpai.user_verified);

    let tanaka = rows
        .iter()
        .find(|row| row.speaker_name == "田中くん")
        .expect("tanaka metadata");
    assert_eq!(tanaka.gender, "male");
    assert_eq!(tanaka.honorific_usage.as_deref(), Some("くん"));
    assert_eq!(tanaka.analysis_confidence, "unknown");
    assert!(!tanaka.user_verified);
}

#[test]
fn k3_character_metadata_proposes_ascii_speaker_label_units() {
    let root = std::env::temp_dir().join("kotone_character_metadata_labels");
    let exe = write_fixture_executable(&root, "Game.exe");
    let cache = TranslationCache::new_in_memory().expect("create db");
    let created = cache
        .create_game_profile(renpy_request_for_paths(&root, &exe, Some("label-hash")))
        .expect("create profile");

    let units = vec![
        TranslationUnitDraft {
            unit_id: "unit-angel".to_string(),
            kind: TranslationUnitKind::SpeakerDialogue,
            source_file: "www/data/Map002.json".to_string(),
            line_number: 4,
            original_text: "Angel:".to_string(),
            speaker: None,
            source_fingerprint_sha256: "fingerprint-a".to_string(),
        },
        TranslationUnitDraft {
            unit_id: "unit-ryou".to_string(),
            kind: TranslationUnitKind::SpeakerDialogue,
            source_file: "www/data/Map004.json".to_string(),
            line_number: 77,
            original_text: "Ryou:".to_string(),
            speaker: None,
            source_fingerprint_sha256: "fingerprint-b".to_string(),
        },
    ];

    let rows = cache
        .propose_character_metadata_from_units(&created.profile.profile_id, &units)
        .expect("propose label metadata");

    let names = rows
        .iter()
        .map(|row| row.speaker_name.as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&"Angel"));
    assert!(names.contains(&"Ryou"));
    let angel = rows
        .iter()
        .find(|row| row.speaker_name == "Angel")
        .expect("angel metadata");
    assert!(angel.bio_th.as_deref().unwrap_or("").contains("Angel"));
    assert!(angel
        .personality_th
        .as_deref()
        .unwrap_or("")
        .contains("เทวทูต"));
}

#[test]
fn k22_sqlite_pragmas_are_enabled_on_real_database() {
    let db_path = temp_db_path("pragmas");
    let cache = TranslationCache::new_persistent(&db_path).expect("create persistent cache");

    assert_eq!(
        cache
            .query_profile_test_string("PRAGMA journal_mode")
            .expect("journal mode"),
        "wal"
    );
    assert_eq!(
        cache
            .query_profile_test_i64("PRAGMA foreign_keys")
            .expect("foreign keys"),
        1
    );
    assert!(
        cache
            .query_profile_test_i64("PRAGMA busy_timeout")
            .expect("busy timeout")
            >= 5000
    );

    cleanup_db(&db_path);
}

#[test]
fn k22_create_read_reopen_uses_existing_sqlite_database() {
    let db_path = temp_db_path("reopen");
    {
        let cache = TranslationCache::new_persistent(&db_path).expect("create persistent cache");
        let created = cache
            .create_game_profile(renpy_request(
                "C:\\Games\\Moonlit",
                "C:\\Games\\Moonlit\\Game.exe",
                Some("hash-v1"),
            ))
            .expect("create profile");
        assert_eq!(created.profile.display_name, "Moonlit VN");
        assert_eq!(created.profile.revision, 1);
    }
    {
        let cache = TranslationCache::new_persistent(&db_path).expect("reopen persistent cache");
        let profiles = cache.list_game_profiles().expect("list profiles");
        assert_eq!(profiles.len(), 1);
        assert_eq!(
            profiles[0].canonical_installation_path,
            "C:\\Games\\Moonlit"
        );
        assert_eq!(
            profiles[0].preferred_delivery_mode,
            PreferredDeliveryMode::Overlay
        );
    }
    cleanup_db(&db_path);
}

#[test]
fn k22_duplicate_identity_is_rejected_without_creating_second_row() {
    let cache = TranslationCache::new_in_memory().expect("create db");
    let request = renpy_request(
        "C:\\Games\\Moonlit",
        "C:\\Games\\Moonlit\\Game.exe",
        Some("hash-v1"),
    );
    cache
        .create_game_profile(request.clone())
        .expect("create first profile");

    let err = cache
        .create_game_profile(request)
        .expect_err("duplicate identity should be rejected");
    assert_eq!(err, ProfileError::DuplicateIdentity);
    assert_eq!(cache.list_game_profiles().expect("list").len(), 1);
}

#[test]
fn k22_duplicate_insert_race_serializes_to_one_profile() {
    let db_path = temp_db_path("duplicate_race");
    TranslationCache::new_persistent(&db_path).expect("initialize persistent cache");
    let barrier = Arc::new(Barrier::new(2));

    let mut handles = Vec::new();
    for _ in 0..2 {
        let db_path = db_path.clone();
        let barrier = barrier.clone();
        handles.push(thread::spawn(move || {
            let cache = TranslationCache::new_persistent(&db_path).expect("open race cache");
            cache
                .set_busy_timeout_for_tests(250)
                .expect("set race busy timeout");
            let request = renpy_request(
                "C:\\Games\\Race",
                "C:\\Games\\Race\\Game.exe",
                Some("hash-race"),
            );
            barrier.wait();
            cache.create_game_profile(request)
        }));
    }

    let results = handles
        .into_iter()
        .map(|handle| handle.join().expect("join race worker"))
        .collect::<Vec<_>>();
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert!(results.iter().any(|result| matches!(
        result,
        Err(ProfileError::DuplicateIdentity | ProfileError::DatabaseBusy)
    )));

    let cache = TranslationCache::new_persistent(&db_path).expect("reopen race cache");
    assert_eq!(cache.list_game_profiles().expect("list").len(), 1);
    cleanup_db(&db_path);
}

#[test]
fn k22_mode_validation_rejects_game_bridge_for_anticheat_profile() {
    let cache = TranslationCache::new_in_memory().expect("create db");
    let err = cache
        .create_game_profile(anticheat_request())
        .expect_err("anti-cheat profile cannot activate game bridge");
    assert_eq!(err, ProfileError::InvalidDeliveryMode);
    assert!(cache.list_game_profiles().expect("list").is_empty());
}

#[test]
fn k22_failed_duplicate_transaction_rolls_back_partial_profile() {
    let db_path = temp_db_path("duplicate_rollback");
    let cache = TranslationCache::new_persistent(&db_path).expect("create db");
    let created = cache
        .create_game_profile(renpy_request(
            "C:\\Games\\Rollback",
            "C:\\Games\\Rollback\\Game.exe",
            Some("hash-rollback"),
        ))
        .expect("create profile");

    let err = cache
        .duplicate_game_profile(DuplicateGameProfileRequest {
            source_profile_id: created.profile.profile_id,
            expected_source_revision: 1,
            target: renpy_request(
                "C:\\Games\\Rollback",
                "C:\\Games\\Rollback\\Game.exe",
                Some("hash-rollback"),
            ),
        })
        .expect_err("duplicate into same identity should fail");
    assert_eq!(err, ProfileError::DuplicateIdentity);
    assert_eq!(cache.list_game_profiles().expect("list").len(), 1);
    assert_eq!(
        cache
            .query_profile_test_i64("SELECT COUNT(*) FROM game_profile_settings")
            .expect("settings row count"),
        1
    );

    cleanup_db(&db_path);
}

#[test]
fn k22_database_lock_reports_busy_without_partial_profile() {
    let db_path = temp_db_path("db_locked");
    let cache = TranslationCache::new_persistent(&db_path).expect("create db");
    cache
        .set_busy_timeout_for_tests(50)
        .expect("short busy timeout");
    let locker = Connection::open(&db_path).expect("open lock connection");
    locker
        .execute_batch("PRAGMA busy_timeout=50; BEGIN IMMEDIATE;")
        .expect("hold write lock");

    let result = cache.create_game_profile(renpy_request(
        "C:\\Games\\Locked",
        "C:\\Games\\Locked\\Game.exe",
        Some("hash-locked"),
    ));
    assert_eq!(
        result.expect_err("locked database should fail"),
        ProfileError::DatabaseBusy
    );

    locker.execute_batch("ROLLBACK").expect("release lock");
    assert_eq!(
        cache.list_game_profiles().expect("list after lock").len(),
        0
    );
    cleanup_db(&db_path);
}

#[test]
fn k22_malformed_preferred_mode_falls_back_with_warning() {
    let db_path = temp_db_path("malformed_enum");
    let cache = TranslationCache::new_persistent(&db_path).expect("create db");
    let created = cache
        .create_game_profile(renpy_request(
            "C:\\Games\\Malformed",
            "C:\\Games\\Malformed\\Game.exe",
            Some("hash-malformed"),
        ))
        .expect("create profile");
    cache
        .execute_profile_test_sql(&format!(
            "UPDATE game_profiles SET preferred_delivery_mode = 'invalid_mode' WHERE profile_id = '{}';",
            created.profile.profile_id
        ))
        .expect("malform enum row");

    let profile = cache
        .get_game_profile(&created.profile.profile_id)
        .expect("read malformed profile")
        .expect("profile exists");
    assert_eq!(profile.preferred_delivery_mode, PreferredDeliveryMode::Auto);
    assert!(profile
        .warnings
        .iter()
        .any(|warning| warning.contains("Invalid preferred delivery mode")));

    cleanup_db(&db_path);
}

#[test]
fn k22_missing_installation_and_relink_use_real_filesystem_state() {
    let db_path = temp_db_path("missing_relink");
    let fixture_root = db_path.parent().expect("db parent").join("fixture");
    let fixture_exe = write_fixture_executable(&fixture_root, "Game.exe");
    let cache = TranslationCache::new_persistent(&db_path).expect("create db");
    let created = cache
        .create_game_profile(renpy_request_for_paths(
            &fixture_root,
            &fixture_exe,
            Some("hash-moved"),
        ))
        .expect("create profile");
    assert_eq!(
        created.profile.installation_status,
        InstallationStatus::Available
    );

    std::fs::remove_dir_all(&fixture_root).expect("move fixture away");
    let missing = cache
        .get_game_profile(&created.profile.profile_id)
        .expect("read missing profile")
        .expect("profile exists");
    assert_eq!(missing.installation_status, InstallationStatus::Missing);

    let moved_root = db_path.parent().expect("db parent").join("moved_fixture");
    let moved_exe = write_fixture_executable(&moved_root, "Game.exe");
    let relinked = cache
        .relink_game_profile(RelinkGameProfileRequest {
            profile_id: created.profile.profile_id,
            expected_revision: missing.revision,
            target: renpy_request_for_paths(&moved_root, &moved_exe, Some("hash-moved")),
        })
        .expect("relink moved profile");
    assert_eq!(
        relinked.profile.installation_status,
        InstallationStatus::Available
    );

    cleanup_db(&db_path);
}

#[test]
fn k22_permission_denied_probe_maps_to_relink_required_without_panic() {
    let status = test_installation_status_from_probe_results(
        Err(io::Error::new(ErrorKind::PermissionDenied, "denied")),
        None,
    );
    assert_eq!(status, InstallationStatus::RelinkRequired);
}

#[test]
fn k22_update_rejects_stale_revision() {
    let cache = TranslationCache::new_in_memory().expect("create db");
    let created = cache
        .create_game_profile(renpy_request(
            "C:\\Games\\Moonlit",
            "C:\\Games\\Moonlit\\Game.exe",
            Some("hash-v1"),
        ))
        .expect("create profile");

    let updated = cache
        .update_game_profile(UpdateGameProfileRequest {
            profile_id: created.profile.profile_id.clone(),
            expected_revision: created.profile.revision,
            display_name: Some("Moonlit VN HD".to_string()),
            preferred_delivery_mode: Some(PreferredDeliveryMode::Overlay),
            source_language_override: Some("ja".to_string()),
            user_notes: Some("verified".to_string()),
        })
        .expect("update profile");
    assert_eq!(updated.profile.revision, 2);

    let err = cache
        .update_game_profile(UpdateGameProfileRequest {
            profile_id: created.profile.profile_id,
            expected_revision: 1,
            display_name: Some("Stale name".to_string()),
            preferred_delivery_mode: None,
            source_language_override: None,
            user_notes: None,
        })
        .expect_err("stale revision should be rejected");
    assert_eq!(err, ProfileError::StaleRevision);
}

#[test]
fn k22_duplicate_copies_settings_to_new_identity_in_one_transaction() {
    let cache = TranslationCache::new_in_memory().expect("create db");
    let created = cache
        .create_game_profile(renpy_request(
            "C:\\Games\\Moonlit",
            "C:\\Games\\Moonlit\\Game.exe",
            Some("hash-v1"),
        ))
        .expect("create profile");
    cache
        .update_game_profile_settings(
            &created.profile.profile_id,
            created.profile.revision,
            ProfileSettingsPatch {
                layout_mode: Some("caption".to_string()),
                font_size: Some(24),
                opacity: Some(88),
                source_language: Some("ja".to_string()),
            },
        )
        .expect("update settings");

    let duplicated = cache
        .duplicate_game_profile(DuplicateGameProfileRequest {
            source_profile_id: created.profile.profile_id,
            expected_source_revision: 2,
            target: renpy_request(
                "D:\\Games\\MoonlitRemaster",
                "D:\\Games\\MoonlitRemaster\\Game.exe",
                Some("hash-v2"),
            ),
        })
        .expect("duplicate settings");

    assert_eq!(duplicated.profile.display_name, "Moonlit VN");
    assert_eq!(duplicated.settings.layout_mode.as_deref(), Some("caption"));
    assert_eq!(duplicated.settings.font_size, Some(24));
    assert_eq!(cache.list_game_profiles().expect("list").len(), 2);
}

#[test]
fn k22_match_classifies_hwnd_title_independent_executable_updates_and_relinks() {
    let cache = TranslationCache::new_in_memory().expect("create db");
    let created = cache
        .create_game_profile(renpy_request(
            "C:\\Games\\Moonlit",
            "C:\\Games\\Moonlit\\Game.exe",
            Some("hash-v1"),
        ))
        .expect("create profile");

    let exact = cache
        .match_game_profile(renpy_request(
            "C:\\Games\\Moonlit",
            "C:\\Games\\Moonlit\\Game.exe",
            Some("hash-v1"),
        ))
        .expect("match exact");
    assert_eq!(exact.kind, MatchKind::ExactMatch);
    assert_eq!(
        exact.profile_id.as_deref(),
        Some(created.profile.profile_id.as_str())
    );

    let updated_exe = cache
        .match_game_profile(renpy_request(
            "C:\\Games\\Moonlit",
            "C:\\Games\\Moonlit\\Game.exe",
            Some("hash-v2"),
        ))
        .expect("match updated exe");
    assert_eq!(updated_exe.kind, MatchKind::ProbableUpdatedExecutable);

    let moved = cache
        .match_game_profile(renpy_request(
            "D:\\Moved\\Moonlit",
            "D:\\Moved\\Moonlit\\Game.exe",
            Some("hash-v1"),
        ))
        .expect("match moved install");
    assert_eq!(moved.kind, MatchKind::RelinkRequired);

    let other_program = cache
        .match_game_profile(renpy_request(
            "C:\\Games\\Moonlit",
            "C:\\Games\\Moonlit\\Moonlit.exe",
            Some("another-program"),
        ))
        .expect("match the same folder");
    assert_eq!(other_program.kind, MatchKind::ExactMatch);
}

/// Every RPG Maker game ships the same `Game.exe`, and nearly every game names its program so.
#[test]
fn another_game_of_the_same_engine_is_a_new_game() {
    let cache = TranslationCache::new_in_memory().expect("create db");
    let saved_root = std::env::temp_dir().join(format!("kotone_saved_game_{}", std::process::id()));
    let saved_exe = write_fixture_executable(&saved_root, "Game.exe");
    let request = |root: &str, hash: &str| CreateGameProfileRequest {
        engine: "rpg_maker".to_string(),
        ..renpy_request(root, &format!("{root}\\Game.exe"), Some(hash))
    };
    cache
        .create_game_profile(CreateGameProfileRequest {
            engine: "rpg_maker".to_string(),
            ..renpy_request_for_paths(&saved_root, &saved_exe, Some("rpg-maker-runtime"))
        })
        .expect("save the first game");
    let saved_name = saved_root
        .file_name()
        .expect("folder name")
        .to_string_lossy()
        .to_string();
    let kind = |root: &str, hash: &str| {
        cache
            .match_game_profile(request(root, hash))
            .expect("match")
            .kind
    };

    let while_saved_game_exists = [
        kind("D:\\Games\\Another Game", "rpg-maker-runtime"),
        kind("D:\\Games\\Another Game", "its own program"),
        kind(&format!("D:\\Copy\\{saved_name}"), "rpg-maker-runtime"),
    ];
    let _ = std::fs::remove_dir_all(&saved_root);
    let after_it_is_gone = [
        kind("D:\\Games\\Another Game", "rpg-maker-runtime"),
        kind(&format!("D:\\Moved\\{saved_name}"), "rpg-maker-runtime"),
    ];

    assert_eq!(while_saved_game_exists, [MatchKind::NoMatch; 3]);
    assert_eq!(
        after_it_is_gone,
        [MatchKind::NoMatch, MatchKind::RelinkRequired]
    );
}

#[test]
fn k22_relink_updates_identity_and_rejects_wrong_engine_conflict() {
    let cache = TranslationCache::new_in_memory().expect("create db");
    let created = cache
        .create_game_profile(renpy_request(
            "C:\\Games\\Moonlit",
            "C:\\Games\\Moonlit\\Game.exe",
            Some("hash-v1"),
        ))
        .expect("create profile");

    let relinked = cache
        .relink_game_profile(RelinkGameProfileRequest {
            profile_id: created.profile.profile_id.clone(),
            expected_revision: created.profile.revision,
            target: renpy_request(
                "D:\\Moved\\Moonlit",
                "D:\\Moved\\Moonlit\\Game.exe",
                Some("hash-v1"),
            ),
        })
        .expect("relink moved profile");
    assert_eq!(relinked.profile.revision, 2);
    assert_eq!(relinked.profile.display_name, "Moonlit VN");
    assert_eq!(
        relinked.profile.canonical_installation_path,
        "D:\\Moved\\Moonlit"
    );

    let mut wrong_engine = renpy_request(
        "E:\\Other\\Moonlit",
        "E:\\Other\\Moonlit\\Game.exe",
        Some("hash-v1"),
    );
    wrong_engine.engine = "unity_mono".to_string();
    let err = cache
        .relink_game_profile(RelinkGameProfileRequest {
            profile_id: relinked.profile.profile_id,
            expected_revision: 2,
            target: wrong_engine,
        })
        .expect_err("wrong engine relink should be rejected");
    assert_eq!(err, ProfileError::RelinkConflict);
}
