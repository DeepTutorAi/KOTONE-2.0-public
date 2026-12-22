# Architecture — Kotone VNTranslator

> [!CAUTION]
> ### 🛑 ประกาศยกเลิกระบบ OVERLAY (OVERLAY REJECTION NOTICE)
> ระบบแสดงผลข้อความทับซ้อนโปร่งใส (Overlay) **จัดเป็นระบบเก่าที่ถูกยกเลิกการใช้งานแล้วโดยสมบูรณ์ และไม่มีความจำเป็นต้องพัฒนาหรือเรียกใช้งานระบบนี้โดยเด็ดขาด!** โครงการพัฒนาเปลี่ยนผ่านไปใช้ระบบ Static Patching และ Game Bridge ทดแทนทั้งหมดแล้ว ห้ามพัฒนาระบบ Overlay ต่อเด็ดขาด!



## High-Level Architecture

```
┌─────────────────────────────────────────────────────────┐
│                    Kotone.exe                            │
│  ┌───────────────────────────────────────────────────┐  │
│  │              Tauri v2 Shell (Rust)                 │  │
│  │  ┌─────────┐ ┌──────────┐ ┌────────────────────┐  │  │
│  │  │ Capture │ │   OCR    │ │ Language Detection  │  │  │
│  │  │ (GDI)   │ │ (WinRT)  │ │ (Unicode Script)   │  │  │
│  │  └────┬────┘ └────┬─────┘ └─────────┬──────────┘  │  │
│  │       │           │                │               │  │
│  │       ▼           ▼                ▼               │  │
│  │  ┌─────────────────────────────────────────────┐   │  │
│  │  │            Pipeline Controller               │   │  │
│  │  │  (Generation IDs, Cancellation, Stale Check) │   │  │
│  │  └──────────────────┬──────────────────────────┘   │  │
│  │                     │                               │  │
│  │       ┌─────────────┼─────────────┐                │  │
│  │       ▼             ▼             ▼                │  │
│  │  ┌─────────┐  ┌───────────┐  ┌──────────┐        │  │
│  │  │  Cache  │  │ Translate │  │ Glossary │        │  │
│  │  │ (SQLite)│  │ (HTTP→LLM)│  │ (SQLite) │        │  │
│  │  └─────────┘  └─────┬─────┘  └──────────┘        │  │
│  │                      │                             │  │
│  │  ┌───────────────────┼───────────────────────┐    │  │
│  │  │         Overlay (HTML/CSS/JS)              │    │  │
│  │  │  (Glassmorphism, Click-Through, DPI-aware) │    │  │
│  │  └───────────────────────────────────────────┘    │  │
│  └───────────────────────────────────────────────────┘  │
│                         │                                │
│                    HTTP 127.0.0.1:11435                  │
│                         │                                │
│  ┌──────────────────────▼────────────────────────────┐  │
│  │          KotoneModelHost (llama-server.exe)        │  │
│  │  ┌──────────────────────────────────────────────┐ │  │
│  │  │     gemma-4-E2B-it-Q4_K_M.gguf                │ │  │
│  │  │     (Gemma 4 E2B, Q4_K_M, ~3.11 GB)          │ │  │
│  │  └──────────────────────────────────────────────┘ │  │
│  │  Windows Job Object (KILL_ON_JOB_CLOSE)           │  │
│  └───────────────────────────────────────────────────┘  │
└─────────────────────────────────────────────────────────┘
```

## Module Map

| Module | Path | Responsibility |
|--------|------|---------------|
| `app_core` | `lib.rs` | Application state, Tauri commands, startup |
| `capture` | `utils/capture.rs` | GDI window screen capture → BGRA buffer |
| `normalizer` | `utils/normalizer.rs` | Japanese/Unicode text cleaning |
| `ocr` | `ocr/windows_ocr.rs` | Windows WinRT OCR with language routing |
| `language` | `language/` (planned) | Unicode script + language detection |
| `translator::cache` | `translator/cache.rs` | SQLite translation cache |
| `translator::client` | `translator/client.rs` | HTTP translation client → llama-server |
| `translator::runtime` | `translator/runtime.rs` | llama-server download, launch, lifecycle |
| `overlay` | `overlay/win_api.rs` | Click-through, window rect via Win32 |
| `overlay_ui` | `src/` (HTML/CSS/JS) | Glassmorphism overlay rendering |

## Data Flow

```
Game Window → Capture (GDI BitBlt) → BGRA Buffer
  → Windows OCR (language-routed) → Raw Text
  → Normalizer (clean) → Cleaned Text
  → Language Detection → {lang, confidence, scripts}
  → Cache Lookup (SQLite) → Hit/Miss
  → [Miss] Translate (HTTP → llama-server) → Thai Text
  → Output Validation → Validated Thai
  → Cache Write (SQLite) → Persist
  → Overlay Render (HTML/CSS) → Display
```

## Key Design Decisions

1. **Child-process model hosting** — llama-server.exe as separate process, managed via Windows Job Objects
2. **127.0.0.1 only** — Never bind to 0.0.0.0 or localhost (IPv6 risk)
3. **Generation IDs** — Every pipeline job gets a unique ID; stale results rejected
4. **SQLite for all persistence** — Cache, glossary, settings, history, sessions
5. **Versioned migrations** — Schema changes through explicit migration system
6. **Confidence scoring** — OCR confidence, script detection, language detection, translation validation — all tracked independently
7. **Tiered language support** — Tier 0 (tested), Tier 1 (OCR-dependent), Tier 2 (best-effort)

## Bounded Queues & Cancellation
- OCR queue: bounded channel, newest-dialogue priority
- Translation queue: single active, bounded pending
- All async operations use cancellation tokens
- Generation IDs prevent stale-result display

## Privacy & Security
- All inference on 127.0.0.1 only
- No screenshots persisted by default
- No text sent over internet
- Dialogue text in SQLite is local only
- No telemetry without opt-in