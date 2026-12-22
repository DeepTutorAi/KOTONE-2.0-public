# OCR Golden Fixtures — Q10

**Status:** 🟡 Implemented — Language-routing verified, image-based OCR pending
**Evidence level:** Compile ✅ | Unit test ✅ (26 fixtures + 5 normalizer) | Image OCR ❌

## Critical Bug Fixes

| Issue | Before | After |
|-------|--------|-------|
| Japanese classification | CJK+Hiragana → "mixed" | → `ja` |
| Pure Latin detection | Flagged as "mixed" | → pure script |
| Pure Hangul detection | Flagged as "mixed" | → `ko` |
| Pure Thai detection | Flagged as "mixed" | → `th` |
| Pure Cyrillic detection | Flagged as "mixed" | → `ru` |
| Vietnamese detection | Classified as generic Latin | → `vi` via diacritics |
| Chinese disambiguation | Unclear | → `zh-Hans` default |

## Fixture Matrix

| # | Fixture | Script | Language | Expected | Type |
|---|---------|--------|----------|----------|------|
| 1 | こんにちは、元気ですか？ | Hiragana+Katakana+CJK | ja | ja | Japanese horizontal |
| 2 | 私の名前は田中です。 | CJK+Hiragana+Katakana | ja | ja | Japanese with name |
| 3 | 今日はいい天気ですね。 | CJK+Hiragana | ja | ja | Japanese weather |
| 4 | 「大丈夫？」「うん、平気。」 | CJK+Hiragana+Katakana | ja | ja | Japanese dialogue |
| 5 | 縦書きテキストテスト | CJK+Katakana | ja | ja | Japanese vertical sim |
| 6 | 漢字とルビ | CJK+Hiragana | ja | ja | Ruby/furigana sim |
| 7 | 今天天气很好 | CJK only | zh-Hans | zh-Hans | Simplified Chinese |
| 8 | 今天天氣很好 | CJK only | zh-Hant | zh-Hant | Traditional Chinese |
| 9 | 안녕하세요, 반갑습니다 | Hangul only | ko | ko | Korean |
| 10 | Hello, how are you? | Latin only | en | en | English |
| 11 | สวัสดีครับ สบายดีไหม | Thai only | th | th | Thai passthrough |
| 12 | ภาษาไทยอ่านง่าย | Thai only | th | th | Thai passthrough 2 |
| 13 | Здравствуйте, как дела? | Cyrillic only | ru | ru | Russian Tier 1 |
| 14 | Xin chào, bạn khỏe không? | Latin-Ext (vi) | vi | vi | Vietnamese Tier 1 |
| 15 | 日本語とEnglishを混ぜる | CJK+Hira+Kata+Latin | ja | ja (mixed) | Mixed JP+EN |
| 16 | Hello 世界 你好 | Latin+CJK | mixed | mixed | Mixed CJK+Latin |
| 17 | 「山田」こんにちは | CJK+Hira+Kata | ja | ja | Speaker name box |
| 18 | 1. 選択肢A\n2. 選択肢B\n3. 選択肢C | CJK+Katakana+Latin | ja | ja | Choice menu |
| 19 | (transparent box sim) | Latin | en | en | Transparent box |
| 20 | (outline text sim) | Latin | en | en | Text with outline |
| 21 | (shadow text sim) | Latin | en | en | Text with shadow |
| 22 | (low contrast sim) | Latin | en | en | Low contrast |
| 23 | (over illustration sim) | Latin | en | en | Text over illustration |
| 24 | (empty) | None | unknown | unknown | Empty input |
| 25 | (whitespace only) | None | unknown | unknown | Whitespace only |
| 26 | (unknown script) | Other | unknown | unknown | Unknown script |

## Normalizer Tests (5)

| Test | Input | Expected |
|------|-------|----------|
| Japanese fullwidth space | `こんにちは\u{3000}世界` | Normalized spaces |
| Japanese quote cleaning | `「こんにちは」` | Clean quotes |
| Chinese quote replacement | `“你好”` | Normalized quotes |
| Whitespace trimming | `  hello  ` | `hello` |
| Multiple space collapse | `hello    world` | `hello world` |

## Detection vs OCR vs Translation Pipeline

```
1. OCR engine captures text from game window
   ↓
2. Language classifier detects script → primary language
   ↓
3. Normalizer cleans text (language-specific rules)
   ↓
4. Fixture comparison: expected script/language/confidence
   ↓
5. Translation route: ja/ko/zh → th, th → passthrough
   ↓
6. Production quality: human-reviewed output
```

## Safe Handling for Unknown/Low-Confidence Input

- Unknown script → `unknown` language, no translation attempted
- Mixed script without dominant language → `is_mixed_language = true`
- Empty/whitespace → `unknown`, no OCR cycle wasted
- Low confidence → warning returned, frontend shows fallback
- Manual source language selection supported via `--lang` parameter

## Pending

- Render actual PNG images for all 26 fixtures
- Run images through Windows OCR
- Measure confidence scores per fixture
- Define acceptable OCR error tolerance
- Implement OCR retry with different language configs
- Vision fallback for low-confidence results
