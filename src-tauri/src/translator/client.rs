use crate::translator::compute_backend::ComputeBackendKind;
use crate::translator::schema::{TranslationResult, PROMPT_VERSION, STRUCTURED_TRANSLATION_PROMPT};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const INFERENCE_TIMEOUT_SECS: u64 = 30;
const BATCH_TRANSLATION_TIMEOUT_SECS: u64 = 180;
const SINGLE_TRANSLATION_MAX_TOKENS: usize = 512;
/// CPU request budget: prompt processing headroom plus the requested output generated
/// at a slow-CPU rate.
const CPU_REQUEST_BASE_TIMEOUT_SECS: u64 = 60;
const CPU_MIN_OUTPUT_TOKENS_PER_SEC: u64 = 4;
const RAW_RESPONSE_EXCERPT_CHARS: usize = 200;
/// Over-counts on purpose: tokenizers average more than two UTF-8 bytes per token for
/// Latin, Thai and Japanese text.
const PROMPT_BYTES_PER_TOKEN_ESTIMATE: usize = 2;
const CHAT_TEMPLATE_OVERHEAD_TOKENS: usize = 64;
/// Version of the K4 batch prompt and request content, stored with every K4 unit
/// result except those accepted from the single-unit fallback request. Increment when
/// BATCH_TRANSLATION_PROMPT or the batch request changes.
pub const K4_PROMPT_VERSION: u32 = 2;
/// Version stored with a K4 unit result accepted from the single-unit fallback request,
/// which sends STRUCTURED_TRANSLATION_PROMPT without speaker or scene context. Offset
/// by 1000 from that prompt's PROMPT_VERSION so it follows changes to that prompt and
/// never equals a K4_PROMPT_VERSION.
pub const K4_UNIT_FALLBACK_PROMPT_VERSION: u32 = 1_000 + PROMPT_VERSION;
pub(crate) const BATCH_TRANSLATION_PROMPT: &str = r#"You are a professional visual novel translator.

Batch mode: translate every item into natural Thai game text. Return only one JSON object with this exact shape:
{
  "translations": [
    { "id": "same id from input", "translation": "Thai translation only" }
  ]
}

Input:
- "items": the lines to translate, in story order. "speaker" is the character who says the line and matches a glossary "name"; an item without a speaker is narration, a choice, or dialogue whose speaker is unknown.
- "context": earlier lines of the same scene with their accepted Thai translations, for reference only.
- "glossary": characters with their Thai name, gender and honorific usage.
- An item with "rejected_translation" was translated before and failed the automatic check described in "problem". Return a corrected translation that fixes that problem.

Rules:
- Preserve every input id exactly.
- Return exactly one translation for every input item, with no extra ids. Never translate or return the context lines.
- Keep placeholders and KOTONE_TOKEN_* markers unchanged, each exactly once and in the original order.
- Write character names in Thai script and spell each name the same way every time. Use the glossary Thai names exactly.
- Keep each speaker's pronouns and polite particles consistent with the speaker's glossary gender: a male speaker uses ผม and ครับ, a female speaker uses ฉัน and ค่ะ, and a speaker of unknown gender uses neutral wording without gendered pronouns or particles.
- Express honorific usage with natural Thai forms of address instead of transliterating honorifics.
- If text is already Thai, return it unchanged.
- Do not add explanations, markdown, notes, code fences, or reasoning."#;
// Streaming chat-test requests need much more headroom than a single bounded
// translation call — see send_chat_test_message for why.
const CHAT_TEST_STREAM_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Deserialize)]
struct BatchTranslationResponse {
    translations: Vec<BatchTranslationItem>,
}

#[derive(Debug, Deserialize)]
struct BatchTranslationItem {
    id: String,
    translation: String,
}

/// Why a model request failed. `Transport` means the local server refused or dropped
/// the connection, so the runtime may have stopped; every other failure, including a
/// timeout from a slow but running model, is `Failed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslationRequestError {
    Transport(String),
    Failed(String),
}

impl std::fmt::Display for TranslationRequestError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(message) | Self::Failed(message) => formatter.write_str(message),
        }
    }
}

impl From<String> for TranslationRequestError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl From<TranslationRequestError> for String {
    fn from(error: TranslationRequestError) -> Self {
        error.to_string()
    }
}

/// One line of a batch request. With `rejected` it is a repair request: an earlier
/// output of this line and the check it failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchTranslationInput {
    pub id: String,
    pub speaker: Option<String>,
    pub text: String,
    pub rejected: Option<RejectedTranslation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedTranslation {
    pub translation: String,
    pub problem: String,
}

/// Read-only material sent with a batch: earlier lines of the scene, oldest first, and
/// the characters who speak in the batch or in those lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchTranslationContext {
    pub previous_lines: Vec<BatchContextLine>,
    pub glossary: Vec<BatchGlossaryEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchContextLine {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchGlossaryEntry {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thai_name: Option<String>,
    pub gender: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub honorific_usage: Option<String>,
}

#[derive(Clone)]
pub struct TranslationClient {
    client: Client,
    url: String,
    model: String,
    session_token: String,
    compute_backend: ComputeBackendKind,
}

impl TranslationClient {
    /// Uses the short GPU request timeouts until `with_compute_backend` says otherwise.
    pub fn new(url: String, model: String, session_token: String) -> Self {
        Self {
            client: Client::builder()
                .timeout(Duration::from_secs(INFERENCE_TIMEOUT_SECS))
                .connect_timeout(Duration::from_secs(10))
                .build()
                .expect("Failed to build translation HTTP client"),
            url,
            model,
            session_token,
            compute_backend: ComputeBackendKind::Gpu,
        }
    }

    pub fn with_compute_backend(mut self, compute_backend: ComputeBackendKind) -> Self {
        self.compute_backend = compute_backend;
        self
    }

    /// GPU requests keep `gpu_timeout_secs`; CPU requests get time scaled to the
    /// requested output size.
    fn request_timeout(&self, gpu_timeout_secs: u64, max_output_tokens: usize) -> Duration {
        match self.compute_backend {
            ComputeBackendKind::Gpu => Duration::from_secs(gpu_timeout_secs),
            ComputeBackendKind::Cpu => Duration::from_secs(
                CPU_REQUEST_BASE_TIMEOUT_SECS
                    + (max_output_tokens as u64).div_ceil(CPU_MIN_OUTPUT_TOKENS_PER_SEC),
            ),
        }
    }

    /// Single-unit translation for the K4 fallback. Returns the model text without
    /// output checks: the caller validates it with the same frozen-output validator
    /// used for batch results.
    pub async fn translate_text(
        &self,
        text: &str,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<String, TranslationRequestError> {
        Ok(self
            .request_structured_translation(text, cancel_token)
            .await?
            .translation)
    }

    async fn request_structured_translation(
        &self,
        text: &str,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<TranslationResult, TranslationRequestError> {
        if let Some(token) = cancel_token {
            if token.is_cancelled() {
                return Err("Translation request cancelled (stale job)"
                    .to_string()
                    .into());
            }
        }

        let payload = structured_translation_payload(&self.model, text);
        let timeout = self.request_timeout(INFERENCE_TIMEOUT_SECS, SINGLE_TRANSLATION_MAX_TOKENS);

        let request_future = self
            .client
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.session_token))
            .timeout(timeout)
            .json(&payload)
            .send();

        let send_error = |error| {
            request_send_error(
                error,
                "Translation timed out — the model may be overloaded. Try again.",
                "Translation request failed",
            )
        };
        let response = if let Some(token) = cancel_token {
            tokio::select! {
                _ = token.cancelled() => {
                    return Err("Translation request cancelled (stale job)".to_string().into());
                }
                result = request_future => result.map_err(send_error)?,
            }
        } else {
            request_future.await.map_err(send_error)?
        };

        if response.status() == 200 {
            let json_body = response_json_with_timeout(
                response,
                timeout,
                cancel_token,
                "Translation response body timed out — the model may be overloaded. Try again.",
                "Translation response body cancelled (stale job)",
            )
            .await?;
            let raw_content = json_body["choices"][0]["message"]["content"]
                .as_str()
                .ok_or_else(|| "Invalid JSON structure in response: missing content".to_string())?;
            if raw_content.trim().is_empty() {
                return Err(
                    "Translation output is empty; the local model returned no final content"
                        .to_string()
                        .into(),
                );
            }

            // Parse the structured JSON from the model output
            serde_json::from_str(raw_content).map_err(|e| {
                format!(
                    "Failed to parse structured translation output: {}. Raw response excerpt: {}",
                    e,
                    raw_response_excerpt(raw_content)
                )
                .into()
            })
        } else if response.status() == 503 {
            Err("llama-server is still loading the model. Please wait."
                .to_string()
                .into())
        } else {
            Err(format!("Translation HTTP error: {}", response.status()).into())
        }
    }

    /// Translates `items` in one request. The context is trimmed, oldest lines first,
    /// so that the request fits `context_tokens`, the context the server was launched with.
    pub async fn translate_batch_texts(
        &self,
        items: &[BatchTranslationInput],
        context: &BatchTranslationContext,
        context_tokens: u32,
        cancel_token: Option<&CancellationToken>,
    ) -> Result<std::collections::HashMap<String, String>, TranslationRequestError> {
        if items.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        if let Some(token) = cancel_token {
            if token.is_cancelled() {
                return Err("Batch translation request cancelled (stale job)"
                    .to_string()
                    .into());
            }
        }

        let mut original_id_by_alias = std::collections::HashMap::with_capacity(items.len());
        let mut item_payload = Vec::with_capacity(items.len());
        for (
            index,
            BatchTranslationInput {
                id,
                speaker,
                text,
                rejected,
            },
        ) in items.iter().enumerate()
        {
            let alias = format!("u{}", index + 1);
            original_id_by_alias.insert(alias.clone(), id.clone());
            let mut item = json!({ "id": alias, "text": text });
            if let Some(speaker) = speaker {
                item["speaker"] = json!(speaker);
            }
            if let Some(rejected) = rejected {
                item["rejected_translation"] = json!(rejected.translation);
                item["problem"] = json!(rejected.problem);
            }
            item_payload.push(item);
        }
        let response_token_budget = batch_response_token_budget(items);
        let user_content = batch_user_content(
            &item_payload,
            context,
            context_tokens,
            response_token_budget,
        );
        let timeout = self.request_timeout(BATCH_TRANSLATION_TIMEOUT_SECS, response_token_budget);
        let payload = json!({
            "model": &self.model,
            "messages": [
                {
                    "role": "system",
                    "content": BATCH_TRANSLATION_PROMPT
                },
                {
                    "role": "user",
                    "content": user_content
                }
            ],
            "stream": false,
            "temperature": 0.2,
            "max_tokens": response_token_budget,
            "options": {
                "num_ctx": 8192
            },
            "chat_template_kwargs": {
                "enable_thinking": false
            },
            "response_format": {
                "type": "json_object"
            }
        });

        let request_future = self
            .client
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.session_token))
            .timeout(timeout)
            .json(&payload)
            .send();

        let send_error = |error| {
            request_send_error(
                error,
                "Batch translation timed out — the model may be overloaded. Try again.",
                "Batch translation request failed",
            )
        };
        let response = if let Some(token) = cancel_token {
            tokio::select! {
                _ = token.cancelled() => {
                    return Err("Batch translation request cancelled (stale job)".to_string().into());
                }
                result = request_future => result.map_err(send_error)?,
            }
        } else {
            request_future.await.map_err(send_error)?
        };

        let status = response.status();
        if status == 503 {
            return Err("llama-server is still loading the model. Please wait."
                .to_string()
                .into());
        }
        if status != 200 {
            return Err(format!("Batch translation HTTP error: {}", status).into());
        }

        let json_body = response_json_with_timeout(
            response,
            timeout,
            cancel_token,
            "Batch translation response body timed out — the model may be overloaded. Try again.",
            "Batch translation response body cancelled (stale job)",
        )
        .await?;
        let raw_content = json_body["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| {
                "Invalid JSON structure in batch response: missing content".to_string()
            })?;
        if raw_content.trim().is_empty() {
            return Err("Batch translation output is empty".to_string().into());
        }
        Ok(parse_batch_translations(
            raw_content,
            &original_id_by_alias,
        )?)
    }

    /// Sends a raw chat message to the currently loaded local runtime for the
    /// interactive Chat Test page (K3_Part_3.md §14.1), streaming the reply
    /// token-by-token via `on_delta` as the model actually generates it (real SSE
    /// streaming, not a simulated typing effect). Deliberately does NOT force the
    /// structured-translation system prompt or JSON output format used by
    /// `translate_text` — this is a plain chat completion, used only to prove
    /// the local model is running and can respond to an arbitrary message.
    pub async fn send_chat_test_message(
        &self,
        message: &str,
        cancel_token: Option<&CancellationToken>,
        on_delta: impl FnMut(&str) + Send,
    ) -> Result<String, String> {
        if let Some(token) = cancel_token {
            if token.is_cancelled() {
                return Err("Chat test request cancelled (stale job)".to_string());
            }
        }

        let payload = json!({
            "model": &self.model,
            "messages": [
                {
                    "role": "user",
                    "content": message
                }
            ],
            "stream": true,
            "temperature": 0.3,
            "max_tokens": 512,
            "chat_template_kwargs": {
                "enable_thinking": false
            }
        });

        // Streaming generation can legitimately take far longer than the client's
        // default translation timeout (INFERENCE_TIMEOUT_SECS, 30s) — local hardware
        // may take minutes to generate up to max_tokens. Override with a generous
        // per-request timeout so a slow-but-alive stream isn't killed mid-read and
        // mis-reported by reqwest as a generic body-decode error (a known reqwest
        // behavior: request-level timeouts firing during body streaming surface as
        // "error decoding response body" rather than a clear timeout message).
        let request_future = self
            .client
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.session_token))
            .timeout(CHAT_TEST_STREAM_TIMEOUT)
            .json(&payload)
            .send();

        let response = if let Some(token) = cancel_token {
            tokio::select! {
                _ = token.cancelled() => {
                    return Err("Chat test request cancelled (stale job)".to_string());
                }
                result = request_future => {
                    result.map_err(|e| {
                        if e.is_timeout() {
                            "Chat test timed out — the model may be overloaded. Try again.".to_string()
                        } else {
                            format!("Chat test request failed: {}", e)
                        }
                    })?
                }
            }
        } else {
            request_future.await.map_err(|e| {
                if e.is_timeout() {
                    "Chat test timed out — the model may be overloaded. Try again.".to_string()
                } else {
                    format!("Chat test request failed: {}", e)
                }
            })?
        };

        let status = response.status();
        if status == 503 {
            return Err("llama-server is still loading the model. Please wait.".to_string());
        }
        if status != 200 {
            return Err(format!("Chat test HTTP error: {}", status));
        }

        let full_text = crate::sse_chat_stream::read_chat_completion_sse_stream(
            response,
            cancel_token,
            on_delta,
        )
        .await?;

        if full_text.trim().is_empty() {
            return Err(
                "Chat test response is empty; the local model returned no content".to_string(),
            );
        }
        Ok(full_text)
    }
}

fn batch_response_token_budget(items: &[BatchTranslationInput]) -> usize {
    let estimated = items
        .iter()
        .map(|item| {
            let chars = item.text.chars().count();
            (chars / 2).clamp(64, 384)
        })
        .sum::<usize>()
        + 256;
    estimated.clamp(512, 2048)
}

fn estimated_prompt_tokens(text: &str) -> usize {
    text.len().div_ceil(PROMPT_BYTES_PER_TOKEN_ESTIMATE)
}

/// Builds the batch user message. Context lines are dropped oldest first until the
/// estimated prompt plus the response budget fits `context_tokens`; items and the
/// glossary are always sent.
fn batch_user_content(
    item_payload: &[serde_json::Value],
    context: &BatchTranslationContext,
    context_tokens: u32,
    response_token_budget: usize,
) -> String {
    let available_tokens = (context_tokens as usize).saturating_sub(
        estimated_prompt_tokens(BATCH_TRANSLATION_PROMPT)
            + CHAT_TEMPLATE_OVERHEAD_TOKENS
            + response_token_budget,
    );
    let mut first_kept_line = 0;
    loop {
        let previous_lines = &context.previous_lines[first_kept_line..];
        let mut user_payload = json!({
            "target_language": "th",
            "items": item_payload,
            "output_contract": {
                "type": "json_object",
                "schema": {
                    "translations": [
                        { "id": "same id from input", "translation": "Thai translation only" }
                    ]
                }
            }
        });
        if !previous_lines.is_empty() {
            user_payload["context"] = json!(previous_lines);
        }
        if !context.glossary.is_empty() {
            user_payload["glossary"] = json!(context.glossary);
        }
        let content = user_payload.to_string();
        if previous_lines.is_empty() || estimated_prompt_tokens(&content) <= available_tokens {
            return content;
        }
        first_kept_line += 1;
    }
}

/// Parses a batch reply, accepting one Markdown code fence around the JSON object.
fn parse_batch_translations(
    raw_content: &str,
    original_id_by_alias: &std::collections::HashMap<String, String>,
) -> Result<std::collections::HashMap<String, String>, String> {
    let parsed: BatchTranslationResponse = serde_json::from_str(without_code_fence(raw_content))
        .map_err(|e| {
            format!(
                "Failed to parse batch translation output: {}. Raw response excerpt: {}",
                e,
                raw_response_excerpt(raw_content)
            )
        })?;

    let mut results = std::collections::HashMap::with_capacity(original_id_by_alias.len());
    for item in parsed.translations {
        let Some(original_id) = original_id_by_alias.get(item.id.as_str()) else {
            return Err(format!(
                "Batch translation returned unexpected id '{}' [BATCH_TRANSLATION_EXTRA_ID]",
                item.id
            ));
        };
        if item.translation.trim().is_empty() {
            return Err(format!(
                "Batch translation returned empty text for '{}' [BATCH_TRANSLATION_EMPTY]",
                item.id
            ));
        }
        results.insert(original_id.clone(), item.translation);
    }
    if results.len() != original_id_by_alias.len() {
        return Err(format!(
            "Batch translation returned {}/{} requested translations [BATCH_TRANSLATION_MISSING]",
            results.len(),
            original_id_by_alias.len()
        ));
    }
    Ok(results)
}

/// The text inside a ```json (or plain ```) fence that wraps the whole reply, or the
/// trimmed reply when it is not fenced.
fn without_code_fence(raw_content: &str) -> &str {
    let trimmed = raw_content.trim();
    let Some(fenced) = trimmed
        .strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
    else {
        return trimmed;
    };
    match fenced.get(..4) {
        Some(language) if language.eq_ignore_ascii_case("json") => fenced[4..].trim(),
        _ => fenced.trim(),
    }
}

/// A timeout stays a failure because a slow model is still running; a refused or
/// dropped connection is a transport error.
fn request_send_error(
    error: reqwest::Error,
    timeout_message: &str,
    failure_label: &str,
) -> TranslationRequestError {
    if error.is_timeout() {
        TranslationRequestError::Failed(timeout_message.to_string())
    } else if error.is_connect() || error.is_request() {
        TranslationRequestError::Transport(format!("{failure_label}: {error}"))
    } else {
        TranslationRequestError::Failed(format!("{failure_label}: {error}"))
    }
}

async fn response_json_with_timeout(
    response: reqwest::Response,
    timeout_duration: Duration,
    cancel_token: Option<&CancellationToken>,
    timeout_message: &'static str,
    cancel_message: &'static str,
) -> Result<serde_json::Value, TranslationRequestError> {
    let read_future = tokio::time::timeout(timeout_duration, response.bytes());
    let read_result = if let Some(token) = cancel_token {
        tokio::select! {
            _ = token.cancelled() => return Err(cancel_message.to_string().into()),
            result = read_future => result,
        }
    } else {
        read_future.await
    };
    let body = read_result
        .map_err(|_| timeout_message.to_string())?
        .map_err(|error| {
            if error.is_timeout() {
                TranslationRequestError::Failed(timeout_message.to_string())
            } else {
                TranslationRequestError::Transport(format!(
                    "Response body could not be read: {error}"
                ))
            }
        })?;
    serde_json::from_slice(&body).map_err(|error| {
        TranslationRequestError::Failed(format!("Response body is not valid JSON: {error}"))
    })
}

fn structured_translation_payload(model: &str, text: &str) -> serde_json::Value {
    json!({
        "model": model,
        "messages": [
            {
                "role": "system",
                "content": STRUCTURED_TRANSLATION_PROMPT
            },
            {
                "role": "user",
                "content": text
            }
        ],
        "stream": false,
        "temperature": 0.3,
        "max_tokens": SINGLE_TRANSLATION_MAX_TOKENS,
        "options": {
            "num_ctx": 2048
        },
        "chat_template_kwargs": {
            "enable_thinking": false
        },
        "response_format": {
            "type": "json_object"
        }
    })
}

/// Character-based so a cut never lands inside a multi-byte Thai or Japanese character.
fn raw_response_excerpt(raw_content: &str) -> String {
    raw_content
        .chars()
        .take(RAW_RESPONSE_EXCERPT_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token_validation;
    use crate::translation_project::{TranslationUnitDraft, TranslationUnitKind};

    #[test]
    fn single_unit_request_sends_frozen_rpg_maker_codes_as_tokens() {
        let unit = TranslationUnitDraft {
            unit_id: "unit_rpg_request".to_string(),
            kind: TranslationUnitKind::Narration,
            source_file: "www/data/Map001.json".to_string(),
            line_number: 1,
            original_text: "\\C[2]魔王城\\C[0]へ向かいますか？".to_string(),
            speaker: None,
            source_fingerprint_sha256: "source-fingerprint".to_string(),
        };
        let frozen = token_validation::freeze_translation_unit(&unit);

        let payload = structured_translation_payload("test-model", &frozen.frozen_text);
        let body = payload.to_string();

        assert_eq!(payload["messages"][1]["content"], frozen.frozen_text);
        assert!(!body.contains("C[2]") && !body.contains("C[0]"), "{body}");
        assert!(frozen
            .token_map
            .iter()
            .all(|entry| body.contains(&entry.token)));
    }

    #[test]
    fn prompts_carry_no_game_specific_glossary() {
        for prompt in [BATCH_TRANSLATION_PROMPT, STRUCTURED_TRANSLATION_PROMPT] {
            assert!(prompt.contains("Write character names in Thai script"));
            assert!(prompt.contains("KOTONE_TOKEN_* markers unchanged"));
            for game_specific in ["Shimokitazawa", "Ryou", "sheep", "proceed"] {
                assert!(!prompt.contains(game_specific), "{game_specific}");
            }
        }
    }

    #[test]
    fn request_timeouts_stay_short_on_gpu_and_scale_with_output_on_cpu() {
        let gpu = TranslationClient::new(
            "http://127.0.0.1:1/v1/chat/completions".to_string(),
            "test-model".to_string(),
            "test-token".to_string(),
        );
        let cpu = gpu.clone().with_compute_backend(ComputeBackendKind::Cpu);

        assert_eq!(
            gpu.request_timeout(INFERENCE_TIMEOUT_SECS, SINGLE_TRANSLATION_MAX_TOKENS),
            Duration::from_secs(INFERENCE_TIMEOUT_SECS)
        );
        assert_eq!(
            gpu.request_timeout(BATCH_TRANSLATION_TIMEOUT_SECS, 2048),
            Duration::from_secs(BATCH_TRANSLATION_TIMEOUT_SECS)
        );
        assert_eq!(
            cpu.request_timeout(INFERENCE_TIMEOUT_SECS, SINGLE_TRANSLATION_MAX_TOKENS),
            Duration::from_secs(CPU_REQUEST_BASE_TIMEOUT_SECS + 128)
        );
        let small_batch = cpu.request_timeout(BATCH_TRANSLATION_TIMEOUT_SECS, 512);
        let large_batch = cpu.request_timeout(BATCH_TRANSLATION_TIMEOUT_SECS, 2048);
        assert!(small_batch > Duration::from_secs(BATCH_TRANSLATION_TIMEOUT_SECS));
        assert_eq!(
            large_batch,
            Duration::from_secs(CPU_REQUEST_BASE_TIMEOUT_SECS + 512)
        );
    }

    fn test_client(url: String) -> TranslationClient {
        TranslationClient::new(url, "test-model".to_string(), "test-token".to_string())
    }

    fn batch_user_message(request: &mockito::Request) -> serde_json::Value {
        let body: serde_json::Value =
            serde_json::from_slice(request.body().expect("request body")).expect("JSON body");
        serde_json::from_str(
            body["messages"][1]["content"]
                .as_str()
                .expect("user message"),
        )
        .expect("JSON user message")
    }

    fn item_payload(text: &str) -> Vec<serde_json::Value> {
        vec![json!({ "id": "u1", "text": text })]
    }

    #[tokio::test]
    async fn batch_request_sends_speaker_context_glossary_and_repair_reason() {
        let mut server = mockito::Server::new_async().await;
        let reply =
            "```json\n{\"translations\":[{\"id\":\"u1\",\"translation\":\"ไปกันเถอะค่ะ\"}]}\n```";
        let mock = server
            .mock("POST", "/v1/chat/completions")
            .match_request(|request| {
                let user = batch_user_message(request);
                user["items"][0]["speaker"] == "อลิซ"
                    && user["items"][0]["text"] == "Let's go."
                    && user["items"][0]["rejected_translation"] == "Let's go."
                    && user["items"][0]["problem"] == "Output is identical to the source."
                    && user["context"][0]["speaker"] == "Bob"
                    && user["context"][0]["text"] == "Ready?"
                    && user["context"][0]["translation"] == "พร้อมไหม"
                    && user["glossary"][0]["name"] == "Alice"
                    && user["glossary"][0]["thai_name"] == "อลิซ"
                    && user["glossary"][0]["gender"] == "female"
            })
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(json!({ "choices": [{ "message": { "content": reply } }] }).to_string())
            .expect(1)
            .create_async()
            .await;
        let context = BatchTranslationContext {
            previous_lines: vec![BatchContextLine {
                speaker: Some("Bob".to_string()),
                text: "Ready?".to_string(),
                translation: Some("พร้อมไหม".to_string()),
            }],
            glossary: vec![BatchGlossaryEntry {
                name: "Alice".to_string(),
                thai_name: Some("อลิซ".to_string()),
                gender: "female".to_string(),
                honorific_usage: None,
            }],
        };
        let item = BatchTranslationInput {
            id: "unit_alice".to_string(),
            speaker: Some("อลิซ".to_string()),
            text: "Let's go.".to_string(),
            rejected: Some(RejectedTranslation {
                translation: "Let's go.".to_string(),
                problem: "Output is identical to the source.".to_string(),
            }),
        };

        let result = test_client(format!("{}/v1/chat/completions", server.url()))
            .translate_batch_texts(&[item], &context, 8_192, None)
            .await;

        assert_eq!(
            result,
            Ok(std::collections::HashMap::from([(
                "unit_alice".to_string(),
                "ไปกันเถอะค่ะ".to_string()
            )]))
        );
        mock.assert_async().await;
    }

    #[test]
    fn batch_without_context_sends_only_items() {
        let content = batch_user_content(
            &item_payload("Hello."),
            &BatchTranslationContext::default(),
            8_192,
            512,
        );
        let user: serde_json::Value = serde_json::from_str(&content).expect("JSON user message");

        assert_eq!(user["items"], json!([{ "id": "u1", "text": "Hello." }]));
        assert!(user.get("context").is_none());
        assert!(user.get("glossary").is_none());
    }

    #[test]
    fn batch_context_drops_oldest_lines_first_to_fit_the_launched_context() {
        let long_line = |label: &str| BatchContextLine {
            speaker: None,
            text: format!("{label}{}", "あ".repeat(1_000)),
            translation: None,
        };
        let context = BatchTranslationContext {
            previous_lines: vec![
                long_line("oldest"),
                long_line("middle"),
                long_line("newest"),
            ],
            glossary: Vec::new(),
        };
        let response_budget = 512;
        let fixed_tokens = estimated_prompt_tokens(BATCH_TRANSLATION_PROMPT)
            + CHAT_TEMPLATE_OVERHEAD_TOKENS
            + response_budget;
        let room_for_one_line = (fixed_tokens + 2_000) as u32;

        let kept: serde_json::Value = serde_json::from_str(&batch_user_content(
            &item_payload("Hello."),
            &context,
            room_for_one_line,
            response_budget,
        ))
        .expect("JSON user message");
        let no_room: serde_json::Value = serde_json::from_str(&batch_user_content(
            &item_payload("Hello."),
            &context,
            256,
            response_budget,
        ))
        .expect("JSON user message");

        let kept_lines = kept["context"].as_array().expect("context lines");
        assert_eq!(kept_lines.len(), 1);
        assert!(kept_lines[0]["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("newest")));
        assert!(no_room.get("context").is_none());
        assert_eq!(no_room["items"][0]["text"], "Hello.");
    }

    #[test]
    fn batch_reply_wrapped_in_one_code_fence_is_parsed() {
        let ids = std::collections::HashMap::from([("u1".to_string(), "unit".to_string())]);
        let json_reply = r#"{"translations":[{"id":"u1","translation":"สวัสดี"}]}"#;
        let expected = Ok(std::collections::HashMap::from([(
            "unit".to_string(),
            "สวัสดี".to_string(),
        )]));

        for reply in [
            json_reply.to_string(),
            format!("```json\n{json_reply}\n```"),
            format!("```JSON\n{json_reply}\n```"),
            format!("  ```\n{json_reply}\n```  "),
        ] {
            assert_eq!(parse_batch_translations(&reply, &ids), expected, "{reply}");
        }
        let unclosed = format!("```json\n{json_reply}");
        assert!(parse_batch_translations(&unclosed, &ids)
            .expect_err("unclosed fence")
            .starts_with("Failed to parse batch translation output"));
    }

    #[tokio::test]
    async fn refused_connection_is_a_transport_error_but_an_http_error_is_not() {
        let closed_port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("reserve a local port")
            .port();
        let mut server = mockito::Server::new_async().await;
        let mock = server
            .mock("POST", "/v1/chat/completions")
            .with_status(500)
            .expect(1)
            .create_async()
            .await;

        let refused = test_client(format!(
            "http://127.0.0.1:{closed_port}/v1/chat/completions"
        ))
        .translate_text("Hello.", None)
        .await;
        let http_error = test_client(format!("{}/v1/chat/completions", server.url()))
            .translate_text("Hello.", None)
            .await;

        assert!(
            matches!(refused, Err(TranslationRequestError::Transport(_))),
            "{refused:?}"
        );
        assert_eq!(
            http_error,
            Err(TranslationRequestError::Failed(
                "Translation HTTP error: 500 Internal Server Error".to_string()
            ))
        );
        mock.assert_async().await;
    }

    #[test]
    fn raw_response_excerpt_never_splits_a_multibyte_character() {
        let raw_content = format!("{{\"translation\":\"{}", "สวัสดี".repeat(100));

        let excerpt = raw_response_excerpt(&raw_content);

        assert_eq!(excerpt.chars().count(), RAW_RESPONSE_EXCERPT_CHARS);
        assert!(raw_content.starts_with(&excerpt));
    }
}
