# Language Support Tiers — Kotone VNTranslator

> [!CAUTION]
> ### 🛑 ประกาศยกเลิกระบบ OVERLAY (OVERLAY REJECTION NOTICE)
> ระบบแสดงผลข้อความทับซ้อนโปร่งใส (Overlay) **จัดเป็นระบบเก่าที่ถูกยกเลิกการใช้งานแล้วโดยสมบูรณ์ และไม่มีความจำเป็นต้องพัฒนาหรือเรียกใช้งานระบบนี้โดยเด็ดขาด!** โครงการพัฒนาเปลี่ยนผ่านไปใช้ระบบ Static Patching และ Game Bridge ทดแทนทั้งหมดแล้ว ห้ามพัฒนาระบบ Overlay ต่อเด็ดขาด!



## Product Statement
> "Automatically detects and translates supported languages into Thai, with confidence scoring and safe fallback for unknown or low-confidence input."

---

## Tier 0 — Verified for First Production Release (6 languages)

| Language | Code | OCR | Detection | Translation | Mixed-Lang | Status |
|----------|------|-----|-----------|-------------|------------|--------|
| Japanese | `ja` | ✅ | ✅ | ✅ | ja+en | Production-verified |
| English | `en` | ✅ | ✅ | ✅ | en+ja | Production-verified |
| Simplified Chinese | `zh-Hans` | ✅ | ✅ | ✅ | zh+en | Production-verified |
| Traditional Chinese | `zh-Hant` | ✅ | ✅ | ✅ | zh+en | Production-verified |
| Korean | `ko` | ✅ | ✅ | ✅ | ko+en | Production-verified |
| Thai (passthrough) | `th` | N/A | ✅ | passthrough | — | Production-verified |

Tier 0: 6 languages, all with Unicode script detection + OCR routing + translation path.
Thai input is detected and passed through without translation.

### Tier 0 Test Requirements
- OCR fixtures for each language/script
- Language-detection unit tests
- Translation accuracy tests
- Mixed-language dialogue tests
- Cache correctness tests
- Overlay rendering tests

---

## Tier 1 — Supported When OCR Resources Available

| Language | Code | Notes |
|----------|------|-------|
| Russian | `ru` | Cyrillic script — detection verified, OCR needs language pack |
| Vietnamese | `vi` | Latin with diacritics — detection verified, OCR needs language pack |
| Indonesian | `id` | Latin script — detection works |
| Malay | `ms` | Latin script — detection works |
| French | `fr` | Latin script — detection works |
| German | `de` | Latin script — detection works |
| Spanish | `es` | Latin script — detection works |
| Portuguese | `pt` | Latin script — detection works |
| Italian | `it` | Latin script — detection works |

### Tier 1 Requirements
- OCR language pack must be installed on the system
- Language detection test must pass
- Translation quality assessed via sample fixtures

---

## Tier 2 — Best Effort

Any other language detected with sufficient OCR and language confidence may be sent to Gemma for translation into Thai.

Tier 2 languages are labeled as "Best Effort — limited testing" in the UI until dedicated OCR and translation fixtures have passed.

---

## Summary

```
Tier 0 production-verified languages:   6  (ja, en, zh-Hans, zh-Hant, ko, th)
Tier 1 detection-tested languages:       9  (ru, vi, id, ms, fr, de, es, pt, it)
Total recognized Unicode script routes:  15
Unicode scripts detected:                11 (Hiragana, Katakana, CJK, Hangul,
                                             Thai, Latin, Latin-Ext, Cyrillic,
                                             Greek, Arabic, Devanagari)
```

**Important distinction:**
- **Detected** = Unicode script block identified
- **OCR-supported** = Windows OCR language pack installed + test fixture passed
- **Translation-tested** = Golden fixture translation quality assessed
- **Production-verified** = Full E2E: detection → OCR → translation → overlay verified

---

## Script Detection Coverage
The language detection module identifies at minimum:
- Japanese: Kanji (CJK Unified), Hiragana, Katakana
- Chinese: Han (Simplified/Traditional disambiguation)
- Korean: Hangul syllables
- Latin: Basic + extended (including Vietnamese diacritics)
- Cyrillic: Russian, Ukrainian blocks
- Greek: Greek and Coptic block
- Arabic: Arabic, Persian blocks
- Devanagari: Hindi, Marathi blocks
- Thai: Thai block

---

## Confidence Values
Stored independently:
1. **OCR confidence** — per-character recognition confidence from OCR engine
2. **Script-detection confidence** — Unicode script block analysis
3. **Language-detection confidence** — combined script + statistical detection
4. **Translation validation status** — output validity check result

### Low-Confidence Fallback
When confidence is below threshold:
1. Retry OCR with alternate preprocessing
2. Try script-specific OCR route
3. Compare OCR candidates
4. Request manual source-language confirmation
5. Display original text with non-blocking warning
6. Never invent missing dialogue silently

---

## Mixed-Language Dialogue Support
Tested combinations:
- Japanese + English (common in VNs)
- Chinese + English
- Korean + English
- Japanese character names with Latin text
- Latin text containing untranslated fictional terms (glossary-controlled)