# Clean-Machine E2E Installation Test Checklist (Q11)

> [!CAUTION]
> ### 🛑 ประกาศยกเลิกระบบ OVERLAY (OVERLAY REJECTION NOTICE)
> ระบบแสดงผลข้อความทับซ้อนโปร่งใส (Overlay) **จัดเป็นระบบเก่าที่ถูกยกเลิกการใช้งานแล้วโดยสมบูรณ์ และไม่มีความจำเป็นต้องพัฒนาหรือเรียกใช้งานระบบนี้โดยเด็ดขาด!** โครงการพัฒนาเปลี่ยนผ่านไปใช้ระบบ Static Patching และ Game Bridge ทดแทนทั้งหมดแล้ว ห้ามพัฒนาระบบ Overlay ต่อเด็ดขาด!



**Status: BLOCKED** — No clean Windows VM or equivalent isolated environment available for testing.

This document records the exact manual test procedure for validating the Tauri/NSIS installer on a clean Windows machine. Execute each scenario independently, recording PASS/FAIL with evidence.

---

## Prerequisites

- Windows 10/11 64-bit (clean install or VM snapshot)
- No Python, Rust, Visual Studio, or llama.cpp pre-installed
- Kotone release installer built from `cargo build --workspace --release` + `pnpm tauri build`

---

## Test Scenarios

### 1. Fresh Per-User Installation
- [ ] Run installer as standard user
- [ ] Verify files install to `%LOCALAPPDATA%\Kotone\`
- [ ] Verify no files written to `Program Files` or `System32`
- [ ] Result: _______

### 2. Launch from Start Menu
- [ ] Find "Kotone VNTranslator" in Start Menu
- [ ] Launch — application window appears
- [ ] Result: _______

### 3. Correct Executable and Shortcut Icon
- [ ] Desktop shortcut icon displays correctly
- [ ] Start Menu shortcut icon displays correctly
- [ ] Taskbar icon during runtime displays correctly
- [ ] Result: _______

### 4. Correct Setup Artwork
- [ ] Installer welcome page shows Kotone artwork
- [ ] Installer progress page shows Kotone artwork
- [ ] Result: _______

### 5. Splash Screen
- [ ] On first launch, splash screen appears
- [ ] Splash stages progress indicator works
- [ ] Splash fades out and reveals main UI
- [ ] Result: _______

### 6. Data Storage Outside Installation Directory
- [ ] SQLite database created at `%APPDATA%\Kotone\translation_cache.db`
- [ ] Model files stored at `%APPDATA%\Kotone\models\`
- [ ] Log files at `%APPDATA%\Kotone\logs\`
- [ ] Settings at `%APPDATA%\Kotone\settings.json`
- [ ] Result: _______

### 7. SQLite Initializes and Migrates
- [ ] First launch creates database
- [ ] Tables created (translations, corrections, dialogue_history)
- [ ] WAL mode enabled
- [ ] Foreign keys enabled
- [ ] Busy timeout set
- [ ] Result: _______

### 8. llama-server Starts Without Dev Dependencies
- [ ] llama-server.exe extracted from bundled zip
- [ ] Process starts without Python/Rust/VS
- [ ] Dynamic port assigned (not 8080)
- [ ] Session token generated
- [ ] Result: _______

### 9. Model Download Resumes After Interruption
- [ ] Start model download
- [ ] Kill application mid-download
- [ ] Restart application
- [ ] Download resumes from partial file
- [ ] Result: _______

### 10. Model SHA-256 Failure Rejected
- [ ] Corrupt model file (wrong checksum)
- [ ] Verification fails
- [ ] Corrupted file deleted/not used
- [ ] User gets actionable error message
- [ ] Result: _______

### 11. Valid Model Finalizes Atomically
- [ ] Download + verify successful
- [ ] Model moved to final location atomically
- [ ] No partial file left
- [ ] Result: _______

### 12. First Translation Completes
- [ ] Select game window
- [ ] OCR captures text
- [ ] Text appears in source display
- [ ] Translation appears in overlay
- [ ] Result: _______

### 13. Clean Shutdown (No Orphans)
- [ ] Close Kotone normally
- [ ] Verify no llama-server.exe process remains
- [ ] Verify no kotone.exe process remains
- [ ] Result: _______

### 14. Settings/Cache Preserved on Reopen
- [ ] Translate some text, save manual correction
- [ ] Close and reopen
- [ ] Previous settings restored
- [ ] Manual correction still present
- [ ] Cache hits work
- [ ] Result: _______

### 15. Repair Restores Missing Assets
- [ ] Delete an asset file (e.g., kotone_splash.png)
- [ ] Run repair/reinstall
- [ ] Missing file restored
- [ ] Application launches normally
- [ ] Result: _______

### 16. Upgrade Preserves Database
- [ ] Install older version, create data
- [ ] Install newer version
- [ ] Database intact
- [ ] User corrections preserved
- [ ] Cache preserved
- [ ] Result: _______

### 17. Uninstall Removes Program Files
- [ ] Run uninstaller
- [ ] Program files removed from `%LOCALAPPDATA%\Kotone\`
- [ ] Start Menu entry removed
- [ ] Desktop shortcut removed
- [ ] Result: _______

### 18. Uninstall Preserves User Data
- [ ] Uninstall with "keep user data" option
- [ ] `%APPDATA%\Kotone\` still exists
- [ ] Or: uninstall with "remove all" removes user data
- [ ] User choice respected
- [ ] Result: _______

### 19. Offline Launch
- [ ] Disconnect internet
- [ ] Launch with model already installed
- [ ] Translation works (no network needed)
- [ ] Result: _______

### 20. Missing Runtime Recovery
- [ ] Delete llama-server.exe
- [ ] Launch application
- [ ] Error message shown (not crash)
- [ ] Repair option offered
- [ ] Result: _______

---

## Build Verification (Pre-Install)

| Step | Command | Result |
|------|---------|--------|
| Rust release | `cargo build --workspace --release` | PASS |
| Tauri bundle | `pnpm tauri build` | ______ |
| NSIS output | Check `target/release/bundle/nsis/` | ______ |
| Installer exists | `*.exe` installer produced | ______ |

---

## Summary

- [ ] All 20 scenarios PASS
- [ ] At least 1 scenario FAILS (document below)
- [ ] BLOCKED: Cannot test (no VM)

**Failures:**

(Record each failure with screenshot/log evidence.)

---

**Tester:** ___________  
**Date:** ___________  
**Windows Version:** ___________  
**Installer Build:** ___________