# Test Matrix — Kotone VNTranslator v0.1.0

> [!CAUTION]
> ### 🛑 ประกาศยกเลิกระบบ OVERLAY (OVERLAY REJECTION NOTICE)
> ระบบแสดงผลข้อความทับซ้อนโปร่งใส (Overlay) **จัดเป็นระบบเก่าที่ถูกยกเลิกการใช้งานแล้วโดยสมบูรณ์ และไม่มีความจำเป็นต้องพัฒนาหรือเรียกใช้งานระบบนี้โดยเด็ดขาด!** โครงการพัฒนาเปลี่ยนผ่านไปใช้ระบบ Static Patching และ Game Bridge ทดแทนทั้งหมดแล้ว ห้ามพัฒนาระบบ Overlay ต่อเด็ดขาด!



**Generated:** 2026-06-11
**Total Tests:** 57 (unit) + 0 (integration) + 0 (E2E) + 0 (soak)

---

## Unit Tests

| # | Test Name | Module | Category | Status |
|---|-----------|--------|----------|--------|
| 1 | `test_clean_japanese_text_braces_and_newlines` | normalizer | Text Normalization | ✅ |
| 2 | `test_clean_japanese_text_special_characters` | normalizer | Text Normalization | ✅ |
| 3 | `test_clean_english_text` | normalizer | Text Normalization | ✅ |
| 4 | `test_clean_korean_text` | normalizer | Text Normalization | ✅ |
| 5 | `test_clean_chinese_text` | normalizer | Text Normalization | ✅ |
| 6 | `test_clean_thai_text` | normalizer | Text Normalization | ✅ |
| 7 | `test_clean_unknown_language` | normalizer | Text Normalization | ✅ |
| 8 | `test_translation_cache_lifecycle` | cache | Database | ✅ |
| 9 | `test_translation_cache_persistent_lifecycle` | cache | Database | ✅ |
| 10 | `test_versioned_cache_key_isolation` | cache (inline) | Database | ✅ |
| 11 | `test_manual_correction_overrides_cache` | cache (inline) | Database | ✅ |
| 12 | `test_dialogue_history_recording` | cache (inline) | Database | ✅ |
| 13 | `test_schema_migration_idempotent` | cache (inline) | Database | ✅ |
| 14 | `test_mock_translation_client_structured` | client | Translation | ✅ |
| 15 | `test_translate_text_simple_wrapper` | client | Translation | ✅ |
| 16 | `test_check_port_available_no_server` | process | Process Supervision | ✅ |
| 17 | `test_model_not_found_startup` | process | Process Supervision | ✅ |
| 18 | `test_generation_id_atomicity` | process | Pipeline | ✅ |
| 19 | `test_stale_generation_rejection` | process | Pipeline | ✅ |
| 20 | `test_shutdown_function_compiles` | process | Process Supervision | ✅ |
| 21 | `test_retry_backoff_bounds` | process | Resilience | ✅ |
| 22 | `test_model_manifest_checksum_empty_file` | manifest | Model Acquisition | ✅ |
| 23 | `test_model_manifest_checksum_known_content` | manifest | Model Acquisition | ✅ |
| 24 | `test_model_manifest_checksum_file_not_found` | manifest | Model Acquisition | ✅ |
| 25 | `test_check_disk_space_directory` | manifest | Model Acquisition | ✅ |
| 26 | `test_check_disk_space_excessive` | manifest | Model Acquisition | ✅ |
| 27 | `test_model_path_is_correct` | manifest | Model Acquisition | ✅ |
| 28 | `test_check_runtime_status_no_files` | manifest | Model Acquisition | ✅ |
| 29 | `test_partial_download_cleanup_logic` | manifest | Model Acquisition | ✅ |
| 30 | `test_capture_invalid_hwnd` | ocr | Screen Capture | ✅ |
| 31 | `test_ocr_empty_buffer` | ocr | OCR | ✅ |
| 32 | `test_ocr_empty_buffer_with_lang` | ocr | OCR | ✅ |
| 33 | `test_get_window_rect_empty_title` | overlay | Window Tracking | ✅ |
| 34 | `test_get_window_rect_non_existent_window` | overlay | Window Tracking | ✅ |
| 35 | `test_detect_japanese` | language (inline) | Language Detection | ✅ |
| 36 | `test_detect_japanese_kanji_kana` | language (inline) | Language Detection | ✅ |
| 37 | `test_detect_english` | language (inline) | Language Detection | ✅ |
| 38 | `test_detect_korean` | language (inline) | Language Detection | ✅ |
| 39 | `test_detect_chinese_simplified` | language (inline) | Language Detection | ✅ |
| 40 | `test_detect_thai_passthrough` | language (inline) | Language Detection | ✅ |
| 41 | `test_detect_mixed_japanese_english` | language (inline) | Language Detection | ✅ |
| 42 | `test_detect_mixed_korean_english` | language (inline) | Language Detection | ✅ |
| 43 | `test_detect_empty_text` | language (inline) | Language Detection | ✅ |
| 44 | `test_detect_russian` | language (inline) | Language Detection | ✅ |
| 45 | `test_ocr_language_tag_mapping` | language (inline) | Language Detection | ✅ |
| 46-53 | `test_validate_empty_*` through `test_markdown_*` | reliability | Output Validation | ✅ |

## Coverage by System

| System | Tests | Coverage |
|--------|-------|----------|
| Text Normalization | 7 | ✅ Multi-language (ja, en, ko, zh, th, unknown) |
| Database (SQLite) | 5 | ✅ Versioned cache, corrections, history, migration idempotency |
| Translation Client | 2 | ✅ Structured output, mock HTTP |
| Process Supervision | 6 | ✅ Port check, startup, generation IDs, retry bounds |
| Model Acquisition | 8 | ✅ SHA-256, disk space, paths, runtime detection |
| Screen Capture | 1 | ✅ Invalid HWND |
| OCR | 2 | ✅ Empty buffer, language routing |
| Window Tracking | 2 | ✅ Empty title, nonexistent window |
| Language Detection | 11 | ✅ 6 languages + mixed + edge cases |
| Output Validation | 8 | ✅ Structure + contract verification |
| **Total** | **57** | |

## Tests Added in Q13 (Local AI Setup Window)

| # | Test Name | Module | Category | Status |
|---|-----------|--------|----------|--------|
| 54 | `setup_window_centers_inside_1366_work_area` | setup_window | Window Positioning | ✅ |
| 55 | `setup_window_uses_monitor_work_area_with_negative_coordinates` | setup_window | Window Positioning | ✅ |
| 56 | `setup_window_converts_dpi_scaled_work_area_to_logical_coordinates` | setup_window | Window Positioning | ✅ |
| 57 | `setup_window_shrinks_to_small_work_area_without_overflowing` | setup_window | Window Positioning | ✅ |

## Test Gaps (Requires Runtime Environment)

| Gap | Reason | Priority |
|-----|--------|----------|
| E2E: Japanese fixture → Thai overlay | Requires running llama-server + model | P1-post-Q6 |
| E2E: Multi-language pipeline | Requires all OCR language packs | P2 |
| Soak test: 2+ hours continuous | Requires runtime environment | P1-post-Q6 |
| Failure injection: kill llama-server mid-request | Requires runtime | P1-post-Q6 |
| Failure injection: corrupt model file | Requires actual model file | P2 |
| Failure injection: database lock | Requires concurrent access | P2 |
| DPI change test | Requires multi-monitor setup | P2 |
| Monitor disconnect test | Requires physical hardware | P2 |
| Real OCR accuracy test (Golden fixtures) | Requires reference images | P1-post-Q6 |

## Test Commands

```powershell
# All unit tests
cargo test

# Specific module
cargo test language_detection
cargo test cache_version
cargo test process_supervision

# With output
cargo test -- --nocapture

# Release build
cargo build --release
```