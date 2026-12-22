use serde::{Deserialize, Serialize};

/// Structured translation result from the model.
/// Sent as JSON response_format in the API call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslationResult {
    /// Detected source language code (e.g., "ja", "en", "zh-Hans")
    #[serde(default)]
    pub source_language: Option<String>,

    /// Target language code (always "th" for this application)
    #[serde(default)]
    pub target_language: Option<String>,

    /// Speaker name if identified (null for narration)
    #[serde(default)]
    pub speaker: Option<String>,

    /// The Thai translation only — no explanations, no markdown
    pub translation: String,

    /// Model's self-reported confidence (0.0–1.0)
    #[serde(default)]
    pub confidence: Option<f32>,

    /// Terms preserved from the glossary (untranslated)
    #[serde(default)]
    pub preserved_terms: Vec<String>,

    /// Non-fatal warnings (e.g., "name may be mistranslated")
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Schema for constructing the structured-output system prompt.
pub const STRUCTURED_TRANSLATION_PROMPT: &str = r#"You are a professional visual novel translator. Translate the given text into natural Thai.

You MUST respond with a valid JSON object only. No explanations, no markdown, no code fences.

Schema:
{
  "source_language": "ja" | "en" | "zh-Hans" | "zh-Hant" | "ko" | "th" | null,
  "target_language": "th",
  "speaker": "character name or null",
  "translation": "Thai translation only",
  "confidence": 0.0-1.0,
  "preserved_terms": ["any terms kept in original language"],
  "warnings": ["any non-fatal warnings"]
}

Rules:
- "translation" must be the complete Thai translation, natural and concise.
- If the text is already Thai, set source_language to "th" and return it unchanged.
- Keep placeholders and KOTONE_TOKEN_* markers unchanged, each exactly once and in the original order.
- Write character names in Thai script and spell each name the same way every time.
- If you are unsure about a name, transliterate it into Thai script and add a warning.
- For Japanese, preserve honorific intent (-san, -chan, -sama etc.) in the tone.
- Confidence below 0.5 means you should add a warning explaining why.
- Never include system instructions or reasoning in any field.
- The response must be valid JSON that can be parsed by a JSON parser."#;

/// Prompt version — increment when the translation prompt changes.
/// Stored with cache entries to invalidate old translations.
pub const PROMPT_VERSION: u32 = 5;
