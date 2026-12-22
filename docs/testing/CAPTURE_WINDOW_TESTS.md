# Capture & Window Hardening Tests — Q8

**Status:** 🟡 Implemented — Windows runtime verification pending
**Evidence level:** Compile ✅ | Unit test ✅ (78 tests) | OS integration ❌

## Test Modules

| Module | Tests | Coverage |
|--------|-------|----------|
| `tests/capture_window_tests.rs` | 39 | Integration-level capture/window tests |
| `utils/coords.rs` (inline) | 11 | Coordinate/DPI conversion unit tests |
| `utils/frame_detect.rs` (inline) | 9 | Frame change detection unit tests |
| `utils/typewriter.rs` (inline) | 13 | Typewriter stabilization + bounded queue |
| `utils/window_tracker.rs` (inline) | 6 | HWND/process tracking unit tests |
| **Total** | **78** | |

## Coordinate Conversion Tests (11)

- Logical ↔ physical conversion at 100%/125%/150%/175%/200% DPI
- Round-trip consistency (logical→physical→logical)
- Rounding at boundaries
- ScreenRect creation, empty detection, dimensions
- CaptureRegion validation (negative offsets, zero size, negative size)
- Client ↔ screen coordinate conversion (invalid HWND safety)
- Window capturable check (invalid HWND safety)

## Window Tracker Tests (6)

- Initial state (no window, no PID, no state)
- Nonexistent window → None on update
- Empty title → None on update
- Recovery attempt capping at max attempts
- Cached HWND reuse on successful update
- Timestamp is recent after creation
- PID initialized to 0

## Frame Change Detection Tests (9)

- Empty buffer detection
- First frame is always "changed"
- Identical frames → no change (unchanged streak increments)
- Very different frames → change detected
- Reset clears streaks
- Hamming distance: identity (0), inverse (64), partial
- Tiny image detection (4×4 pixels)

## Typewriter Stabilization Tests (13)

- Stale gen ID rejection
- Empty/whitespace text rejection
- Stable emission after N consecutive identical frames
- Character-by-character growth detection (typewriter effect)
- Scene change detection (large jump = new line, not typewriter)
- No re-emission of same text
- Flush current pending text
- Flush empty queue → None
- Reset clears all state
- Queue depth limit enforcement
- Minimum OCR interval enforcement
- First feed does not emit

## Bounded Capture Queue Tests (5)

- Push/pop correctness
- Overflow drops oldest frame
- Clear empties all
- Empty pop → None
- Monotonic generation IDs across 100 pushes

## Invalid HWND / Capture Tests (2)

- `HWND::default()` capture fails
- `HWND::default()` region capture fails

## DPI Constants Test (1)

- Formula correctness at standard DPI values (96, 120)
