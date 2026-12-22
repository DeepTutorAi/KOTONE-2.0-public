# Overlay Layout Engine — Q9

> [!CAUTION]
> ### 🛑 ประกาศยกเลิกระบบ OVERLAY (OVERLAY REJECTION NOTICE)
> ระบบแสดงผลข้อความทับซ้อนโปร่งใส (Overlay) **จัดเป็นระบบเก่าที่ถูกยกเลิกการใช้งานแล้วโดยสมบูรณ์ และไม่มีความจำเป็นต้องพัฒนาหรือเรียกใช้งานระบบนี้โดยเด็ดขาด!** โครงการพัฒนาเปลี่ยนผ่านไปใช้ระบบ Static Patching และ Game Bridge ทดแทนทั้งหมดแล้ว ห้ามพัฒนาระบบ Overlay ต่อเด็ดขาด!



**Status:** 🟡 Implemented — Frontend integration complete, runtime verification pending
**Evidence level:** Compile ✅ | Unit test ✅ (12 tests) | Frontend wired ✅ | OS integration ❌

## Architecture

```
Frontend (main.js)
  │
  ├─ updateWindowAlignment() — called every 200ms
  │   ├─ get_window_state() → window availability check
  │   ├─ compute_overlay_position() → Tauri command
  │   │   └─ overlay::layout::OverlayLayoutEngine::compute_position()
  │   │       ├─ Score 6 candidate slots
  │   │       ├─ Apply hysteresis & manual pin
  │   │       └─ Return best position
  │   ├─ setPosition() + setSize() with DPI scaling
  │   └─ Smooth CSS transition (or reduced-motion)
  │
  └─ toggleOverlayPin() — manual pin/unpin
      └─ compute_overlay_position(unpin: true/false)
```

## Placement Slots

| Slot | Priority | Description |
|------|----------|-------------|
| `BelowSource` | 1 (default) | Below the source dialogue bounding box |
| `AboveSource` | 2 | Above the source dialogue bounding box |
| `RightOfSource` | 3 | Right of the source dialogue |
| `LeftOfSource` | 4 | Left of the source dialogue |
| `BottomCenter` | 5 (fallback) | Subtitle dock at bottom of game window |
| `TopCenter` | 6 (fallback) | Top-center safe area |

## Scoring Penalties

| Penalty | Weight | Description |
|---------|--------|-------------|
| Source overlap | 1000.0 | Overlap with source dialogue text |
| Exclusion overlap | 800.0 × importance | Overlap with excluded game UI regions |
| Overflow | 500.0 | Position outside valid bounds |
| Movement | 50.0 | Excessive movement from previous position |
| Center obstruction | 300.0 | Obstructing center 40% of game window |
| Edge margin | 100.0 | Too close to window/monitor edges |

## Key Features

### Manual Pin
- User clicks 📍 to pin current position
- Pinned position takes priority over all auto-placement
- Click 📌 to unpin → resumes auto-placement

### Hysteresis
- Position changes < 10px in any axis are filtered out
- Stable positions are preferred over jitter

### Smooth Transitions
- CSS `cubic-bezier(0.4, 0, 0.2, 1)` transitions
- `prefers-reduced-motion: reduce` → instant (0ms transitions)
- Transition duration configurable per layout result

### Clamp to Bounds
- Overlay always stays within game window or monitor bounds
- Shrinks overlay dimensions when window is too small

### No Stale Results
- Generation IDs prevent old layout results from overwriting newer ones
- Translated text is cached and passed to layout engine each frame

## Tests (12)

| Test | Coverage |
|------|----------|
| `test_placement_below_source` | Basic placement scoring |
| `test_no_source_fallback` | No source rect → fallback placement |
| `test_clamp_to_small_window` | Small window clamping |
| `test_manual_pin_overrides` | Pin beats auto-placement |
| `test_clear_pin_restores_auto` | Unpin restores auto |
| `test_hysteresis_keeps_position` | Small movements filtered |
| `test_excluded_region_penalty` | Exclusion zone scoring |
| `test_rect_overlap` | Overlap detection |
| `test_rect_no_overlap` | Non-overlap detection |
| `test_thai_text_detection` | Thai character detection |
| `test_cjk_detection` | CJK character detection |
| `test_mixed_script_detection` | Mixed script detection |

## Known Limitations (see KNOWN_LIMITATIONS.md)

1. Thai text measurement uses estimation, not Canvas/DOM glyph measurement
2. Source dialogue bounding box not yet extracted from OCR
3. Click-through, focus behavior, edit mode not OS-verified