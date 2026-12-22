# Repair Plan — Kotone VNTranslator

> [!CAUTION]
> ### 🛑 ประกาศยกเลิกระบบ OVERLAY (OVERLAY REJECTION NOTICE)
> ระบบแสดงผลข้อความทับซ้อนโปร่งใส (Overlay) **จัดเป็นระบบเก่าที่ถูกยกเลิกการใช้งานแล้วโดยสมบูรณ์ และไม่มีความจำเป็นต้องพัฒนาหรือเรียกใช้งานระบบนี้โดยเด็ดขาด!** โครงการพัฒนาเปลี่ยนผ่านไปใช้ระบบ Static Patching และ Game Bridge ทดแทนทั้งหมดแล้ว ห้ามพัฒนาระบบ Overlay ต่อเด็ดขาด!



> Based on `docs/WAVE_0_05_AUDIT.md` dated 2026-06-11.

## Status After Blocker Resolution (Q0-pre)

### Resolved Blockers
- [x] Model download URL → pinned Gemma 4 E2B GGUF from Unsloth
- [x] `localhost` → `127.0.0.1` binding
- [x] `num_ctx: 2048` added to translation payload
- [x] Model manifest created (`docs/MODEL_MANIFEST.md`)
- [x] SHA-256 checksum placeholder in place (needs real measurement)
- [x] `.partial` download pattern implemented
- [x] License files created under `licenses/`
- [x] Legacy stub `run_ocr_on_buffer` removed
- [x] llama.cpp confirmed as production runtime
- [x] Language support tiers documented (`docs/LANGUAGE_TIERS.md`)
- [x] Architecture documented (`docs/ARCHITECTURE.md`)
- [x] Memory claim (1.5 GB) removed from documentation

---

## Phase Q Implementation Steps

### Q0 — Baseline Confirmation ✅
- [x] `cargo check` — PASS
- [ ] `cargo fmt -- --check`
- [ ] `cargo clippy -- -D warnings`
- [ ] `cargo test` — PASS (9 tests)
- [ ] `cargo build --release` — PASS

### Q1 — Model Manifest & Acquisition
- [x] Model manifest document
- [x] Pinned download URL
- [x] SHA-256 verification function
- [ ] `.partial` download with resume support
- [ ] Free-disk-space validation
- [ ] HTTP timeout + retry with backoff
- [ ] Atomic rename after verification
- [ ] Unit tests for download + checksum
- [ ] Failure-injection tests

### Q2 — llama.cpp Process Supervision
- [x] `--host 127.0.0.1` argument
- [ ] Pinned llama.cpp release bundled
- [ ] Health check endpoint
- [ ] Startup timeout
- [ ] Inference timeout
- [ ] Request cancellation
- [ ] Stale-result rejection
- [ ] Bounded restart with backoff
- [ ] Prevent duplicate instances
- [ ] CPU/GPU backend selection
- [ ] Fallback from GPU to CPU

### Q3 — Translation Vertical Slice
- [ ] End-to-end Japanese → Thai pipeline
- [ ] Language detection integration
- [ ] Cache with version-aware keys
- [ ] Output validation
- [ ] Structured translation schema
- [ ] Integration test

### Q4 — Tier 0 Language Coverage
- [ ] Japanese OCR + translate
- [ ] English OCR + translate
- [ ] Simplified Chinese OCR + translate
- [ ] Traditional Chinese OCR + translate
- [ ] Korean OCR + translate
- [ ] Thai passthrough detection
- [ ] Mixed-language tests

### Q5 — Installer Integration
- [ ] NSIS installer customization
- [ ] Bundle llama.cpp runtime
- [ ] First-run model download flow
- [ ] License display during install
- [ ] User data preservation option
- [ ] Clean uninstall

### Q6 — Reliability Testing
- [ ] Model-host crash recovery
- [ ] Interrupted download recovery
- [ ] Corrupted model detection
- [ ] CPU fallback
- [ ] Database lock handling
- [ ] Application restart recovery
- [ ] Game restart handling
- [ ] Stale-result cancellation verification
- [ ] Multi-hour soak test
- [ ] Memory measurement documentation

---

## Remaining Technical Debt (from Audit)

| Priority | Item | Status |
|----------|------|--------|
| P1 | Model URL fixed | ✅ |
| P1 | 127.0.0.1 binding | ✅ |
| P1 | num_ctx:2048 in payload | ✅ |
| P1 | Model checksum verification | PARTIAL (function ready, needs real hash) |
| P1 | Resumable downloads | PARTIAL (.partial pattern, no resume logic) |
| P2 | Generation IDs + stale rejection | ❌ |
| P2 | Cancellation tokens | ❌ |
| P2 | Translation output validation | ❌ |
| P2 | Language detection module | ❌ |
| P2 | OCR confidence scoring | ❌ |
| P3 | Versioned DB migrations | ❌ |
| P3 | WAL mode, busy timeout, FK | ❌ |
| P3 | Expanded cache keys | ❌ |
| P4 | Tracing/logging init | ❌ |
| P4 | Health checks | ❌ |
| P4 | Crash recovery | ❌ |
| P4 | DB integrity check | ❌ |
| P5 | Frame debouncing | ❌ |
| P5 | Overlay collision avoidance | ❌ |
| P5 | Multi-monitor handling | ❌ |
| P6 | Test coverage expansion | ❌ |
| P7 | License files | ✅ |
| P7 | Release docs | ✅ |