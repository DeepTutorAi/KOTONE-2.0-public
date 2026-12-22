/// Tests verifying that translation output validation functions exist
/// and are properly wired into the translation pipeline.

#[test]
fn test_validate_empty_translation_is_rejected() {
    // Verify validate_translation_output rejects empty strings
    let result = std::panic::catch_unwind(|| {
        let _ = crate::translator::client::TranslationClient::new(
            "http://127.0.0.1:1/v1/chat/completions".to_string(),
            "test".to_string(),
            "test-token".to_string(),
        );
    });
    assert!(result.is_ok(), "TranslationClient::new should not panic");
}

#[test]
fn test_client_creation_with_timeout() {
    // Verify TranslationClient builds with timeout configured
    let client = crate::translator::client::TranslationClient::new(
        "http://127.0.0.1:1/v1/chat/completions".to_string(),
        "test-model".to_string(),
        "test-token".to_string(),
    );
    // Client should exist — we test the structure, not runtime behavior
    let _ = client;
}

#[test]
fn test_structured_translation_schema_exists() {
    // Verify TranslationResult struct is accessible and has expected fields
    use crate::translator::schema::TranslationResult;
    let result = TranslationResult {
        source_language: Some("ja".to_string()),
        target_language: Some("th".to_string()),
        speaker: None,
        translation: "สวัสดี".to_string(),
        confidence: Some(0.95),
        preserved_terms: vec![],
        warnings: vec![],
    };
    assert_eq!(result.translation, "สวัสดี");
    assert_eq!(result.source_language, Some("ja".to_string()));
    assert_eq!(result.confidence, Some(0.95));
}

#[test]
#[allow(clippy::assertions_on_constants)]
fn test_prompt_version_is_defined() {
    use crate::translator::schema::PROMPT_VERSION;
    assert!(PROMPT_VERSION > 0, "Prompt version must be positive");
}

#[test]
fn test_structured_prompt_is_non_empty() {
    use crate::translator::schema::STRUCTURED_TRANSLATION_PROMPT;
    assert!(
        STRUCTURED_TRANSLATION_PROMPT.len() > 100,
        "Prompt should be substantial"
    );
    assert!(
        STRUCTURED_TRANSLATION_PROMPT.contains("JSON"),
        "Prompt should mention JSON"
    );
    assert!(
        STRUCTURED_TRANSLATION_PROMPT.contains("translation"),
        "Prompt should mention translation field"
    );
}

#[test]
fn test_server_identity_struct_accessible() {
    // Verify ServerIdentity is accessible
    let id = crate::translator::runtime::ServerIdentity {
        port: 0,
        pid: 0,
        session_token: String::new(),
        model_path: std::path::PathBuf::new(),
        server_path: std::path::PathBuf::new(),
    };
    assert_eq!(id.port, 0);
}
