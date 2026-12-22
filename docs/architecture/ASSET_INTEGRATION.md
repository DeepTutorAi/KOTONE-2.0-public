# Asset Integration — Kotone VNTranslator

> [!CAUTION]
> ### 🛑 ประกาศยกเลิกระบบ OVERLAY (OVERLAY REJECTION NOTICE)
> ระบบแสดงผลข้อความทับซ้อนโปร่งใส (Overlay) **จัดเป็นระบบเก่าที่ถูกยกเลิกการใช้งานแล้วโดยสมบูรณ์ และไม่มีความจำเป็นต้องพัฒนาหรือเรียกใช้งานระบบนี้โดยเด็ดขาด!** โครงการพัฒนาเปลี่ยนผ่านไปใช้ระบบ Static Patching และ Game Bridge ทดแทนทั้งหมดแล้ว ห้ามพัฒนาระบบ Overlay ต่อเด็ดขาด!



> Generated: 2026-06-11  
> Character: Kotone  
> GUI Framework: Tauri v2 (Rust + HTML/CSS/JS)  
> Installer: NSIS (via Tauri v2 bundler)

---

## 1. Discovered Asset Directory Structure

```
assets/
├── branding/                              (empty — reserved)
├── character/                             (empty — reserved)
├── fonts/                                 (empty — reserved)
├── icons/
│   ├── app/
│   │   ├── kotone_app.ico                 App icon (multi-resolution: 16,24,32,48,64,128,256)
│   │   ├── kotone_app_16.png
│   │   ├── kotone_app_24.png
│   │   ├── kotone_app_32.png
│   │   ├── kotone_app_48.png
│   │   ├── kotone_app_64.png
│   │   ├── kotone_app_128.png
│   │   └── kotone_app_256.png
│   └── tray/                              (empty — reserved)
├── installer/                             (empty — reserved)
├── onboarding/                            (empty — reserved)
├── splash/                                (empty — reserved)
├── manifest.json                          Asset manifest
├── kotone_app.png                         App branding
├── kotone_dashboard_portrait.png          Dashboard portrait
├── kotone_empty_no_game.png               No-game state
├── kotone_model_installing.png            Model setup
├── kotone_setup_welcome_1920x1080.png     Installer welcome
├── kotone_splash_1920x1080.png            Splash screen
├── kotone_status_error.png                Error status
├── kotone_status_idle.png                 Idle status
├── kotone_status_scanning.png             Scanning status
├── kotone_status_success.png              Success status
└── kotone_status_translating.png          Translating status
```

## 2. Artwork Files and Their Assignments

| File | Screen / State | Description |
|------|---------------|-------------|
| `kotone_app.png` | About page, welcome panel, fallback | Application branding |
| `kotone_dashboard_portrait.png` | Main dashboard, welcome panel | Kotone portrait (secondary to controls) |
| `kotone_empty_no_game.png` | No game selected | Shown when no game window is configured |
| `kotone_model_installing.png` | Model installation / download / repair | AI runtime setup overlay |
| `kotone_setup_welcome_1920x1080.png` | Installer welcome page | NSIS sidebar image |
| `kotone_splash_1920x1080.png` | Application startup | Splash screen during init |
| `kotone_status_error.png` | Error state | Recoverable or fatal errors |
| `kotone_status_idle.png` | Idle state | Game selected, system ready |
| `kotone_status_scanning.png` | Scanning state | OCR / text detection active |
| `kotone_status_success.png` | Success state | Short-lived confirmation |
| `kotone_status_translating.png` | Translating state | Model inference active |

## 3. Application State Mapping

```
STARTING           → Splash screen (kotone_splash_1920x1080.png)
SPLASH             → Splash screen (during startup sequence)
NO_GAME            → kotone_empty_no_game.png
IDLE               → kotone_status_idle.png
SCANNING           → kotone_status_scanning.png
TRANSLATING        → kotone_status_translating.png
SUCCESS            → kotone_status_success.png (auto-returns to IDLE after 800ms)
ERROR              → kotone_status_error.png (auto-returns to IDLE after 2s)
MODEL_INSTALLING   → kotone_model_installing.png
```

## 4. Executable Icon Configuration

- **Source:** `assets/icons/app/kotone_app.ico` (9 embedded sizes)
- **Deployed to:** `src-tauri/icons/icon.ico`
- **PNG sizes deployed:**
  - `src-tauri/icons/32x32.png` (from `kotone_app_32.png`)
  - `src-tauri/icons/128x128.png` (from `kotone_app_128.png`)
  - `src-tauri/icons/128x128@2x.png` (from `kotone_app_256.png`)
  - `src-tauri/icons/icon.png` (from `kotone_app_256.png`)
- Applies to: main executable, taskbar, Alt+Tab, Windows Explorer, Start Menu, desktop shortcuts

## 5. Installer Integration

- **Technology:** NSIS (via Tauri v2 bundler, `currentUser` install mode)
- **Installer icon:** `src-tauri/icons/icon.ico`
- **Welcome image:** NSIS sidebar image generated from `kotone_setup_welcome_1920x1080.png`
  - Script: `src-tauri/nsis/prepare_assets.ps1`
  - Output: `src-tauri/nsis/generated/kotone_sidebar.bmp` (164×314, NSIS-compatible)
  - Aspect ratio preserved via smart crop
- **Bundled resources:** All artwork + manifest.json + licenses

## 6. Asset-Loading Strategy

- **Centralized resolver:** `src-tauri/src/assets/mod.rs` — `KotoneArtwork` enum
- **Manifest:** `assets/manifest.json` — machine-readable artwork registry
- **Frontend paths:** `src/main.js` — `ARTWORK` constant object (relative to frontend dist)
- **Preloaded at startup:** Splash, DashboardPortrait, StatusIdle
- **Lazy-loaded:** All other status artwork
- **Caching:** Browser-native image caching
- **Transitions:** 120ms opacity crossfade (CSS `--transition-smooth`)

## 7. Build-Time Validation

`src-tauri/build.rs` validates at compile time:

- App icon exists (`.ico`) — **release blocker**
- 32×32 PNG exists — **release blocker**
- All 11 artwork files — **warning only**
- `manifest.json` — **warning only**
- `.ico` magic bytes (must be `00 00 01 00`) — **release blocker**
- `.ico` contains at least one image — **release blocker**
- No path escapes `assets/` directory — **release blocker**

## 8. Missing-Asset Fallback Behavior

| Asset Type | Missing Behavior |
|------------|-----------------|
| App icon (.ico) | Release build fails |
| 32×32 PNG icon | Release build fails |
| Kotone artwork PNG | Build warning; runtime shows broken-image placeholder; translation continues |
| manifest.json | Build warning; enum-based resolver still works |

## 9. How to Add a Future Kotone Image

1. Place the PNG in `assets/`.
2. Add variant to `KotoneArtwork` enum in `src-tauri/src/assets/mod.rs`.
3. Add filename mapping in `KotoneArtwork::filename()`.
4. Add path to `artwork_files` array in `src-tauri/build.rs`.
5. Add entry to `assets/manifest.json`.
6. Add entry to `ARTWORK` object in `src/main.js`.
7. Add to `tauri.conf.json` → `bundle.resources`.
8. Wire up in the state machine if applicable.

## 10. How to Replace an Image Without Changing Code

Replace the file at `assets/<filename>.png` with a new image using the **exact same filename**. All references in the code use filename-based lookup.

For the app icon, replace `assets/icons/app/kotone_app.ico`, then copy to `src-tauri/icons/icon.ico`.

## 11. Responsive Layout Notes

- Status art: 48×48 px, scales to 36×36 at ≤360px width, hidden at ≤140px height
- Splash art: 96×96 px circle crop
- Setup art: 80×80 px circle crop
- All images use `object-fit: contain` to preserve aspect ratio
- Artwork backgrounds use CSS variables for theme-aware presentation

## 12. Theme Support

- **Dark:** `rgba(10,10,18,0.96)` backgrounds, white text, cyan accent
- **Light:** `rgba(240,240,248,0.7–0.94)` backgrounds, near-black text
- Artwork containers use `--artwork-bg`, `--artwork-shadow`, `--artwork-outline` tokens
- Kotone's colors are never altered dynamically

## 13. Build & Test Results

- `cargo fmt --all -- --check`: ✅ PASS
- `cargo check --workspace --all-targets`: ✅ PASS
- `cargo clippy --workspace --all-targets -- -D warnings`: ✅ PASS (0 warnings)
- `cargo test --workspace`: ✅ 58 passed, 0 failed
- `cargo build --workspace --release`: ✅ PASS
- All 11 artwork files validated at build time
- `.ico` validated: 9 embedded sizes, correct magic bytes