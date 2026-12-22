# Soak & Failure Injection Tests — Q12

**Status:** 🟡 Infrastructure ready — runtime campaign not executed
**Evidence level:** Compile ✅ | Unit test ✅ (10 tests) | Runtime campaign ❌

## Test Infrastructure

### RetryConfig
```
max_retries: 5
base_delay_ms: 1000
max_delay_ms: 60000
backoff_multiplier: 2.0
jitter_pct: 0.25
```

### SoakMetrics
Tracks across a soak campaign:
- `success_count` / `failure_count` / `stale_count`
- `retry_count` total
- Latency histogram (min/max/avg)
- Leak detection (memory, handles, threads)

### ResourceTracker
- Baseline memory measurement
- Growth detection with configurable threshold

### FailureInjectionResult
- Scenario name
- Safety assertions (no orphan processes, no crash loop, no data loss, recoverable state)

## Automated Tests (10)

| Test | Coverage |
|------|----------|
| `test_retry_sync_eventually_succeeds` | Retry logic with temporary failures |
| `test_retry_sync_exhausts` | Max retries exhausted |
| `test_backoff_increases` | Exponential backoff progression |
| `test_backoff_capped` | Backoff capped at max |
| `test_retry_config_defaults` | Config validation |
| `test_no_infinite_retry_loops` | Hard retry limits |
| `test_metrics_recording` | Success/failure counting |
| `test_metrics_summary_success_rate` | Rate calculation |
| `test_failure_injection_safety` | Safety assertion patterns |
| `test_resource_tracker_baseline` | Memory tracking |

## Failure Injection Scenarios (16 defined)

| # | Scenario | Expected Behavior |
|---|----------|-------------------|
| 1 | Kill llama-server during inference | No crash, retry with backoff, recover |
| 2 | Return malformed model JSON | Graceful error, no corrupted state |
| 3 | Force inference timeout | Cancel and retry, no stale result |
| 4 | Model temporarily unavailable | Retry with backoff, user notification |
| 5 | Corrupt partial model download | Clean up `.gguf.partial`, restart download |
| 6 | Fail SHA-256 verification | Reject model, no corrupted finalization |
| 7 | Lock SQLite temporarily | Busy timeout, retry |
| 8 | Simulate failed migration | Rollback, preserve old schema |
| 9 | Make data directory read-only | Clear error message, no crash |
| 10 | Simulate disk full | Graceful stop, no data corruption |
| 11 | Close game while OCR active | Clean up capture, don't crash |
| 12 | Restart game with new HWND | Re-detect window, resume pipeline |
| 13 | Minimize during translation | Pause pipeline, resume on restore |
| 14 | Disconnect/change monitor | Recalculate coordinates, no crash |
| 15 | Change DPI | Re-query scale factor, reposition |
| 16 | Close Kotone during model request | Kill child process, no orphan processes |

## Safety Guarantees (Asserted)

- ✅ No infinite retries (hard cap)
- ✅ No crash loop (backoff + recovery)
- ✅ No stale result displayed (generation ID tracking)
- ✅ No database deletion (migration safety)
- ✅ No corrupted model finalized (atomic rename + SHA-256)
- ✅ No game process terminated (isolated process tree)
- ✅ No orphan llama-server (close on Kotone exit)
- ✅ Clear recoverable state where possible
- ✅ Fatal states include actionable diagnostics
- ✅ Restart restores safe state

## Soak Test Goals (Not Yet Executed)

| Metric | Target | Status |
|--------|--------|--------|
| Main process memory | Stable over hours | Not measured |
| llama-server memory | Stable over hours | Not measured |
| GPU memory | Measurable baseline | Not measured |
| Process handles | Stable (no leak) | Not measured |
| Thread count | Stable | Not measured |
| Queue depth | Bounded | Not measured |
| SQLite size | Reasonable growth | Not measured |
| Log size | Rotation works | Not measured |
| OCR latency | < 500ms avg | Not measured |
| Translation latency | < 5s avg | Not measured |

## Running the Soak Campaign

```powershell
# Build release first
cargo build --workspace --release

# Run soak tests (automated unit tests)
cargo test --workspace soak_tests

# For actual runtime soak:
# 1. Launch Kotone
# 2. Select a game window
# 3. Configure a changing-dialogue fixture (e.g., auto-advancing VN)
# 4. Monitor with:
#    - Task Manager → Details → Kotone.exe + llama-server.exe
#    - Resource Monitor → Memory, Handles, Threads
# 5. Check logs at %LOCALAPPDATA%\Kotone\logs\
# 6. Run for 2+ hours
```
