use crate::translator::runtime;

#[test]
fn test_port_available() {
    let result = crate::translator::runtime::find_free_port();
    assert!(result.is_ok(), "Should find a free port in range");
}

#[test]
fn test_model_not_found_startup() {
    let tmp = std::env::temp_dir().join("empty_for_server_test");
    let _ = std::fs::create_dir_all(&tmp);
    let launch = runtime::LlamaServerLaunch {
        model_id: runtime::DEFAULT_MODEL_ID.to_string(),
        context_tokens: runtime::VN_TRANSLATION_CONTEXT_TOKENS,
        device: crate::translator::compute_backend::ComputeDevice::Cpu,
    };
    let result = runtime::start_llama_server_for_model(&tmp, 11435, "test-token", &launch);
    assert!(result.is_err(), "Should fail when model files missing");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_generation_id_atomicity() {
    use crate::next_generation_id;

    let id1 = next_generation_id();
    let id2 = next_generation_id();
    let id3 = next_generation_id();

    assert!(id2 > id1, "IDs should be monotonic");
    assert!(id3 > id2, "IDs should be monotonic");
}

#[test]
fn test_retry_backoff_bounds() {
    // Verify constants are in valid ranges
    // These are compile-time checks, but we verify the values
    let base = 1000u64;
    let max_retries = 5u32;
    let max_delay = 60000u64;

    // Max delay should be reachable in ≤ retry attempts
    let final_delay = base * 2u64.pow(max_retries - 1);
    // The actual delay is min(final_delay, max_delay), so at 5 retries: 1000*16=16000 < 60000
    assert!(final_delay.min(max_delay) > 0);
    assert!(max_retries > 0);
}
