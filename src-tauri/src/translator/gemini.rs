//! Whole-game translation through the Gemini API with the user's own key.
//!
//! One request carries many lines, because Google counts requests: a free key gets only a few per
//! minute and per day for each model. When a model has no request left today, the next one in
//! [`GEMINI_MODELS`] takes over.

use super::client::{BatchContextLine, BatchGlossaryEntry, BatchTranslationInput};
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

pub const GEMINI_API_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
/// Version of the prompt and request content below, stored with every line they translated.
/// Increment when GEMINI_PROMPT or the request changes.
pub const GEMINI_PROMPT_VERSION: u32 = 2_001;
/// A large answer with some thinking before it takes up to a few minutes.
const REQUEST_TIMEOUT_SECS: u64 = 300;
const CONNECT_TIMEOUT_SECS: u64 = 15;
const ERROR_EXCERPT_CHARS: usize = 300;

const GEMINI_PROMPT: &str = r#"You are a professional game translator. You translate the script of a story game into natural Thai for Thai players.

Input (JSON):
- "scenes": parts of the script in story order. "items" are the lines to translate, in the order the player reads them. "context", when present, holds the lines just before them with their Thai translations, for reference only.
- An item's "speaker" is the character who says the line and matches a glossary "name". An item without a speaker is narration, a choice, a sign, or dialogue whose speaker has to be inferred from the scene.
- "glossary": characters with their Thai name, gender and honorific usage.
- An item with "rejected_translation" was translated before and failed the automatic check described in "problem". Write a corrected translation.

Output: one JSON object {"translations":[{"id":"u1","translation":"..."}]} with exactly one entry for every item id, in the input order. Never return context lines.

Rules:
- Translate meaning, tone and character voice the way a Thai visual novel is written, not word for word. Consecutive lines often continue one sentence, so read the whole scene before translating it. Do not merge or split lines.
- Keep placeholders and KOTONE_TOKEN_* markers unchanged, each exactly once and in their original order. They are formatting codes: keep each beside the words it belongs to.
- Use the glossary Thai names exactly. Write other names in Thai script and spell each the same way every time.
- A male speaker never uses ค่ะ or คะ, and a female speaker never uses ครับ. Choose pronouns that suit the speaker's age, mood and relationship (ผม, ฉัน, เรา, ข้า, หนู and so on) and keep them the same between the same two people. When the gender is unknown, use neutral wording.
- Keep a line about as long as the original, because message boxes are small.
- If a line is already Thai, return it unchanged.
- A translation holds only what the player reads: no notes, explanations or romanization."#;

/// A Gemini model and how it is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeminiModel {
    pub model_id: &'static str,
    pub display_name: &'static str,
    /// The least thinking the model accepts: thinking slows every request down, and translation
    /// gains little from more of it.
    thinking_level: &'static str,
}

/// The models in the order they are used.
pub const GEMINI_MODELS: [GeminiModel; 4] = [
    GeminiModel {
        model_id: "gemini-4-hydrogen",
        display_name: "Gemini 4 Hydrogen",
        thinking_level: "LOW",
    },
    GeminiModel {
        model_id: "gemini-3.8-flash",
        display_name: "Gemini 3.8 Flash",
        thinking_level: "LOW",
    },
    GeminiModel {
        model_id: "gemini-3.7-flash",
        display_name: "Gemini 3.7 Flash",
        thinking_level: "LOW",
    },
    GeminiModel {
        model_id: "gemini-3.5-flash-lite",
        display_name: "Gemini 3.5 Flash-Lite",
        thinking_level: "MINIMAL",
    },
];

/// Lines of one source file in the order the player reads them, with the lines just before.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeminiScene {
    pub previous_lines: Vec<BatchContextLine>,
    pub items: Vec<BatchTranslationInput>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeminiRequest {
    pub scenes: Vec<GeminiScene>,
    pub glossary: Vec<BatchGlossaryEntry>,
}

impl GeminiRequest {
    fn items(&self) -> impl Iterator<Item = &BatchTranslationInput> {
        self.scenes.iter().flat_map(|scene| &scene.items)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeminiAnswer {
    /// Translations by line ID. A line the answer left out is missing.
    pub translations: HashMap<String, String>,
    /// True when the answer ended before its last line, because it got too long.
    pub cut_short: bool,
    /// The model that answered.
    pub model_id: String,
}

/// Why one request got no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeminiError {
    /// The key is wrong, was blocked, or may not use the service.
    KeyRejected(String),
    /// The key's project pays in advance and has nothing left.
    NoCredit(String),
    /// The model has no request left today.
    DailyLimit(String),
    /// Too many requests just now, or the model is overloaded.
    Busy {
        retry_after: Option<Duration>,
        /// Requests the key may send each minute, when Google names the limit.
        per_minute: Option<usize>,
        detail: String,
    },
    /// The key is not offered this model.
    ModelUnavailable(String),
    /// Google does not answer about these lines.
    Blocked(String),
    Offline(String),
    /// An answer that holds no translation, or a request Google does not accept.
    Unusable(String),
    Cancelled,
}

#[derive(Debug, Deserialize)]
struct AnswerLine {
    id: String,
    translation: String,
}

#[derive(Clone)]
pub struct GeminiClient {
    client: Client,
    api_url: String,
    api_key: String,
}

impl GeminiClient {
    pub fn new(api_url: &str, api_key: &str) -> Result<Self, String> {
        let client = Client::builder()
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .build()
            .map_err(|error| format!("The HTTP client could not be set up: {error}"))?;
        Ok(Self {
            client,
            api_url: api_url.trim_end_matches('/').to_string(),
            api_key: api_key.trim().to_string(),
        })
    }

    /// Sends one request to `model`.
    pub async fn translate(
        &self,
        model: &GeminiModel,
        request: &GeminiRequest,
        cancel_token: &CancellationToken,
    ) -> Result<GeminiAnswer, GeminiError> {
        let (body, line_by_alias) = request_body(model, request);
        let answer = self.generate(model, &body, cancel_token).await?;
        read_answer(model, &answer, &line_by_alias)
    }

    /// Whether the key can translate. Asks the cheapest model for one word, because listing the
    /// models works even for a key whose project may not generate anything.
    pub async fn check_key(&self) -> Result<(), GeminiStop> {
        let model = GEMINI_MODELS[GEMINI_MODELS.len() - 1];
        let body = json!({
            "contents": [{ "role": "user", "parts": [{ "text": "Reply with the word OK." }] }],
            "generationConfig": { "thinkingConfig": { "thinkingLevel": model.thinking_level } },
        });
        match self
            .generate(&model, &body, &CancellationToken::new())
            .await
        {
            Err(GeminiError::KeyRejected(detail)) => Err(GeminiStop::KeyRejected(detail)),
            Err(GeminiError::NoCredit(detail)) => Err(GeminiStop::NoCredit(detail)),
            Err(GeminiError::Offline(detail)) => Err(GeminiStop::Offline(detail)),
            Err(GeminiError::Unusable(detail)) => Err(GeminiStop::Busy(detail)),
            // A model that is busy, used up for today or not offered says nothing against the key:
            // a translation goes on to the next model.
            _ => Ok(()),
        }
    }

    async fn generate(
        &self,
        model: &GeminiModel,
        body: &Value,
        cancel_token: &CancellationToken,
    ) -> Result<Value, GeminiError> {
        let exchange = async {
            let response = self
                .client
                .post(format!(
                    "{}/models/{}:generateContent",
                    self.api_url, model.model_id
                ))
                // A header, never the address: addresses end up in logs.
                .header("x-goog-api-key", &self.api_key)
                .json(body)
                .send()
                .await
                .map_err(|error| GeminiError::Offline(self.without_key(&error.to_string())))?;
            let status = response.status();
            let text = response
                .text()
                .await
                .map_err(|error| GeminiError::Offline(self.without_key(&error.to_string())))?;
            Ok((status, text))
        };
        let (status, text) = tokio::select! {
            _ = cancel_token.cancelled() => return Err(GeminiError::Cancelled),
            result = exchange => result?,
        };
        if !status.is_success() {
            return Err(error_from_response(status, &self.without_key(&text)));
        }
        serde_json::from_str(&text).map_err(|error| {
            GeminiError::Unusable(format!("The answer is not valid JSON: {error}"))
        })
    }

    fn without_key(&self, text: &str) -> String {
        if self.api_key.is_empty() {
            return text.to_string();
        }
        text.replace(&self.api_key, "[key]")
    }
}

/// The request for `model` and the line ID behind each short ID it uses.
fn request_body(model: &GeminiModel, request: &GeminiRequest) -> (Value, HashMap<String, String>) {
    let mut line_by_alias = HashMap::new();
    let scenes = request
        .scenes
        .iter()
        .map(|scene| {
            let items = scene
                .items
                .iter()
                .map(|line| {
                    let alias = format!("u{}", line_by_alias.len() + 1);
                    let mut item = json!({ "id": alias, "text": line.text });
                    if let Some(speaker) = &line.speaker {
                        item["speaker"] = json!(speaker);
                    }
                    if let Some(rejected) = &line.rejected {
                        item["rejected_translation"] = json!(rejected.translation);
                        item["problem"] = json!(rejected.problem);
                    }
                    line_by_alias.insert(alias, line.id.clone());
                    item
                })
                .collect::<Vec<_>>();
            let mut scene_payload = json!({ "items": items });
            if !scene.previous_lines.is_empty() {
                scene_payload["context"] = json!(scene.previous_lines);
            }
            scene_payload
        })
        .collect::<Vec<_>>();
    let mut payload = json!({ "target_language": "th", "scenes": scenes });
    if !request.glossary.is_empty() {
        payload["glossary"] = json!(request.glossary);
    }
    let body = json!({
        "systemInstruction": { "parts": [{ "text": GEMINI_PROMPT }] },
        "contents": [{ "role": "user", "parts": [{ "text": payload.to_string() }] }],
        "generationConfig": {
            "responseMimeType": "application/json",
            "responseJsonSchema": {
                "type": "object",
                "properties": {
                    "translations": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "translation": { "type": "string" },
                            },
                            "required": ["id", "translation"],
                        },
                    },
                },
                "required": ["translations"],
            },
            "thinkingConfig": { "thinkingLevel": model.thinking_level },
        },
    });
    (body, line_by_alias)
}

fn read_answer(
    model: &GeminiModel,
    answer: &Value,
    line_by_alias: &HashMap<String, String>,
) -> Result<GeminiAnswer, GeminiError> {
    if let Some(reason) = answer["promptFeedback"]["blockReason"].as_str() {
        return Err(GeminiError::Blocked(reason.to_string()));
    }
    let candidate = &answer["candidates"][0];
    let finish_reason = candidate["finishReason"].as_str().unwrap_or_default();
    let text = candidate["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["thought"] != json!(true))
        .filter_map(|part| part["text"].as_str())
        .collect::<String>();
    let (lines, whole) = read_lines(&text);
    if lines.is_empty() {
        return Err(match finish_reason {
            "SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" => {
                GeminiError::Blocked(finish_reason.to_string())
            }
            _ => GeminiError::Unusable(format!(
                "The answer holds no translation (finish reason \"{finish_reason}\"): {}",
                excerpt(&text)
            )),
        });
    }
    let mut translations = HashMap::with_capacity(lines.len());
    for line in lines {
        // An ID Kotone did not ask for, a repeated one or an empty text says nothing usable.
        if let Some(line_id) = line_by_alias.get(&line.id) {
            if !line.translation.trim().is_empty() {
                translations
                    .entry(line_id.clone())
                    .or_insert(line.translation);
            }
        }
    }
    Ok(GeminiAnswer {
        translations,
        cut_short: !whole || matches!(finish_reason, "MAX_TOKENS" | "CONTINUATION"),
        model_id: model.model_id.to_string(),
    })
}

/// The translated lines of an answer and whether it was read to its end. An answer that was cut
/// short still gives the lines before the cut.
fn read_lines(text: &str) -> (Vec<AnswerLine>, bool) {
    #[derive(Deserialize)]
    struct Answer {
        translations: Vec<AnswerLine>,
    }
    if let Ok(answer) = serde_json::from_str::<Answer>(text) {
        return (answer.translations, true);
    }
    let mut lines = Vec::new();
    let mut rest = text.split_once('[').map_or("", |(_, rest)| rest);
    loop {
        rest = rest.trim_start_matches(|ch: char| ch == ',' || ch.is_whitespace());
        let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<AnswerLine>();
        let Some(Ok(line)) = stream.next() else {
            return (lines, false);
        };
        let read = stream.byte_offset();
        lines.push(line);
        rest = &rest[read..];
    }
}

fn error_from_response(status: StatusCode, body: &str) -> GeminiError {
    let body = serde_json::from_str::<Value>(body)
        .unwrap_or_else(|_| json!({ "error": { "message": body } }));
    // Some answers wrap the error in a list.
    let error = body.get(0).unwrap_or(&body)["error"].clone();
    let detail = format!(
        "HTTP {}: {}",
        status.as_u16(),
        excerpt(error["message"].as_str().unwrap_or_default())
    );
    let reason_is = |wanted: &str| {
        error["details"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|entry| entry["reason"] == wanted)
    };
    match status.as_u16() {
        400 if reason_is("API_KEY_INVALID") || error["status"] == "FAILED_PRECONDITION" => {
            GeminiError::KeyRejected(detail)
        }
        401 | 403 => GeminiError::KeyRejected(detail),
        402 => GeminiError::NoCredit(detail),
        404 => GeminiError::ModelUnavailable(detail),
        429 => limit_error(&error, detail),
        408 | 500..=599 => GeminiError::Busy {
            retry_after: None,
            per_minute: None,
            detail,
        },
        _ => GeminiError::Unusable(detail),
    }
}

/// Which limit an HTTP 429 is about. Google names it in `QuotaFailure`; without that entry the
/// limit counts as a short one.
fn limit_error(error: &Value, detail: String) -> GeminiError {
    let details = error["details"].as_array().cloned().unwrap_or_default();
    let violations = details
        .iter()
        .filter_map(|entry| entry["violations"].as_array())
        .flatten()
        .collect::<Vec<_>>();
    let limit_of = |violation: &Value| match &violation["quotaValue"] {
        Value::String(value) => value.parse::<usize>().ok(),
        value => value.as_u64().map(|value| value as usize),
    };
    let named = |period: &str| {
        violations.iter().copied().find(|violation| {
            violation["quotaId"]
                .as_str()
                .is_some_and(|id| id.contains(period))
        })
    };
    if violations
        .iter()
        .any(|violation| limit_of(violation) == Some(0))
    {
        return GeminiError::ModelUnavailable(detail);
    }
    if named("PerDay").is_some() {
        return GeminiError::DailyLimit(detail);
    }
    GeminiError::Busy {
        retry_after: details
            .iter()
            .find_map(|entry| entry["retryDelay"].as_str())
            .and_then(|delay| delay.trim_end_matches('s').parse::<f64>().ok())
            .filter(|seconds| seconds.is_finite() && *seconds >= 0.0)
            .map(Duration::from_secs_f64),
        // A limit on tokens says nothing about how many requests fit into a minute.
        per_minute: named("RequestsPerMinute").and_then(limit_of),
        detail,
    }
}

fn excerpt(text: &str) -> String {
    text.trim().chars().take(ERROR_EXCERPT_CHARS).collect()
}

/// Waits between tries while a model is busy, and while there is no connection.
const BUSY_WAITS_SECS: [u64; 4] = [10, 20, 40, 60];
const OFFLINE_WAITS_SECS: [u64; 4] = [3, 10, 30, 60];
/// No single wait is longer, whatever Google asks for: a longer one means the model is not
/// available now, and the next model is.
const LONGEST_WAIT_SECS: u64 = 90;
const MINUTE_SECS: u64 = 60;

/// Why the translation cannot go on now. Every line translated so far is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeminiStop {
    KeyRejected(String),
    NoCredit(String),
    /// No model has a request left today.
    DailyLimit(String),
    /// Every model stayed overloaded or is not offered to the key.
    Busy(String),
    Offline(String),
    Cancelled,
}

/// What one batch of lines came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeminiOutcome {
    Answered(GeminiAnswer),
    /// Google does not answer about these lines, so they need to be asked in smaller parts.
    Blocked(String),
    /// No model gave a usable answer.
    Unusable(String),
}

/// What the user should know while a batch is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeminiNotice {
    /// The minute's requests are used up, or the model is overloaded.
    Waiting { seconds: u64 },
    /// There is no connection; it is tried again.
    Reconnecting { seconds: u64 },
    /// The next model takes over.
    ModelChanged { model: GeminiModel },
}

/// A model that still takes requests.
struct OpenModel {
    model: GeminiModel,
    /// Requests it takes each minute, once Google named the limit.
    per_minute: Option<usize>,
    /// When it was last asked, oldest first.
    sent: VecDeque<Instant>,
}

/// Sends batches to the first model that still takes requests.
pub struct GeminiTranslator {
    client: GeminiClient,
    /// The first choice comes first. The last one stays even when it has nothing left.
    models: Vec<OpenModel>,
    /// Length of one second of waiting; shorter in tests.
    second: Duration,
}

impl GeminiTranslator {
    pub fn new(client: GeminiClient) -> Self {
        Self {
            client,
            models: GEMINI_MODELS
                .iter()
                .map(|&model| OpenModel {
                    model,
                    per_minute: None,
                    sent: VecDeque::new(),
                })
                .collect(),
            second: Duration::from_secs(1),
        }
    }

    /// The model the next batch goes to.
    pub fn model(&self) -> GeminiModel {
        self.models[0].model
    }

    /// Translates one batch. Waits out short limits, goes on to the next model when one has
    /// nothing left, and stops only when no model can answer.
    pub async fn translate(
        &mut self,
        request: &GeminiRequest,
        cancel_token: &CancellationToken,
        notify: &mut (dyn FnMut(GeminiNotice) + Send),
    ) -> Result<GeminiOutcome, GeminiStop> {
        if request.items().next().is_none() {
            return Ok(GeminiOutcome::Answered(GeminiAnswer::default()));
        }
        // Another model than the first is asked when the first gave no usable answer to this batch;
        // the next batch starts with the first again.
        let mut at = 0;
        let (mut busy, mut offline, mut unusable) = (0, 0, 0);
        loop {
            self.wait_for_the_minute(at, cancel_token, notify).await?;
            let open = &mut self.models[at];
            open.sent.push_back(Instant::now());
            let error = match self
                .client
                .translate(&open.model, request, cancel_token)
                .await
            {
                Ok(answer) => return Ok(GeminiOutcome::Answered(answer)),
                Err(error) => error,
            };
            // Why this model takes no more requests.
            let closed = match error {
                GeminiError::Cancelled => return Err(GeminiStop::Cancelled),
                GeminiError::KeyRejected(detail) => return Err(GeminiStop::KeyRejected(detail)),
                GeminiError::NoCredit(detail) => return Err(GeminiStop::NoCredit(detail)),
                GeminiError::Blocked(reason) => return Ok(GeminiOutcome::Blocked(reason)),
                GeminiError::Offline(detail) => {
                    let Some(&seconds) = OFFLINE_WAITS_SECS.get(offline) else {
                        return Err(GeminiStop::Offline(detail));
                    };
                    offline += 1;
                    notify(GeminiNotice::Reconnecting { seconds });
                    self.wait(seconds, cancel_token).await?;
                    continue;
                }
                GeminiError::Busy {
                    retry_after,
                    per_minute,
                    detail,
                } => {
                    open.per_minute = per_minute.or(open.per_minute);
                    let asked = retry_after.map(|wait| wait.as_secs() + 1);
                    let wait = BUSY_WAITS_SECS
                        .get(busy)
                        .map(|&usual| asked.unwrap_or(usual))
                        .filter(|&seconds| seconds <= LONGEST_WAIT_SECS);
                    busy += 1;
                    if let Some(seconds) = wait {
                        notify(GeminiNotice::Waiting { seconds });
                        self.wait(seconds, cancel_token).await?;
                        continue;
                    }
                    GeminiStop::Busy(detail)
                }
                GeminiError::DailyLimit(detail) => GeminiStop::DailyLimit(detail),
                GeminiError::ModelUnavailable(detail) => GeminiStop::Busy(detail),
                GeminiError::Unusable(detail) => {
                    // The same model rarely fails twice in a row; another one may do better.
                    unusable += 1;
                    if unusable > 1 {
                        if at + 1 == self.models.len() {
                            return Ok(GeminiOutcome::Unusable(detail));
                        }
                        at += 1;
                        self.tell_model(at, notify);
                    }
                    continue;
                }
            };
            busy = 0;
            if self.models.len() == 1 {
                return Err(closed);
            }
            self.models.remove(at);
            if at == self.models.len() {
                return Ok(GeminiOutcome::Unusable(
                    "No model gave a usable answer about these lines".to_string(),
                ));
            }
            self.tell_model(at, notify);
        }
    }

    fn tell_model(&self, at: usize, notify: &mut (dyn FnMut(GeminiNotice) + Send)) {
        notify(GeminiNotice::ModelChanged {
            model: self.models[at].model,
        });
    }

    /// Waits until a model takes another request, once its limit is known.
    async fn wait_for_the_minute(
        &mut self,
        at: usize,
        cancel_token: &CancellationToken,
        notify: &mut (dyn FnMut(GeminiNotice) + Send),
    ) -> Result<(), GeminiStop> {
        let minute = self.second * MINUTE_SECS as u32;
        let open = &mut self.models[at];
        while open.sent.front().is_some_and(|at| at.elapsed() >= minute) {
            open.sent.pop_front();
        }
        let Some(limit) = open.per_minute.filter(|&limit| limit > 0) else {
            return Ok(());
        };
        if open.sent.len() < limit {
            return Ok(());
        }
        let left = minute.saturating_sub(open.sent[open.sent.len() - limit].elapsed());
        let seconds = (left.as_secs_f64() / self.second.as_secs_f64()).ceil() as u64;
        notify(GeminiNotice::Waiting { seconds });
        self.wait(seconds, cancel_token).await
    }

    async fn wait(&self, seconds: u64, cancel_token: &CancellationToken) -> Result<(), GeminiStop> {
        tokio::select! {
            _ = cancel_token.cancelled() => Err(GeminiStop::Cancelled),
            _ = tokio::time::sleep(self.second * seconds as u32) => Ok(()),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::translator::client::RejectedTranslation;
    use std::sync::{Arc, Mutex};

    pub(crate) fn fast_translator(api_url: &str) -> GeminiTranslator {
        GeminiTranslator {
            second: Duration::from_millis(1),
            ..GeminiTranslator::new(GeminiClient::new(api_url, "test-key").expect("client"))
        }
    }

    fn line(id: &str, text: &str) -> BatchTranslationInput {
        BatchTranslationInput {
            id: id.to_string(),
            speaker: None,
            text: text.to_string(),
            rejected: None,
        }
    }

    fn request(lines: &[(&str, &str)]) -> GeminiRequest {
        GeminiRequest {
            scenes: vec![GeminiScene {
                previous_lines: Vec::new(),
                items: lines.iter().map(|(id, text)| line(id, text)).collect(),
            }],
            glossary: Vec::new(),
        }
    }

    fn answer_body(text: &str, finish_reason: &str) -> String {
        json!({
            "candidates": [{
                "content": { "role": "model", "parts": [
                    { "text": "Let me think.", "thought": true },
                    { "text": text },
                ] },
                "finishReason": finish_reason,
            }],
            "modelVersion": "test",
        })
        .to_string()
    }

    fn quota_body(quota_id: &str, value: &str, retry_delay: &str) -> String {
        json!({ "error": {
            "code": 429,
            "message": "You exceeded your current quota.",
            "status": "RESOURCE_EXHAUSTED",
            "details": [
                { "@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [
                    { "quotaMetric": "generate_content_free_tier_requests", "quotaId": quota_id, "quotaValue": value },
                ] },
                { "@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": retry_delay },
            ],
        } })
        .to_string()
    }

    /// Runs one batch and returns its outcome, the notices and the models that were asked.
    async fn run(
        replies: &'static [(u16, fn() -> String)],
    ) -> (
        Result<GeminiOutcome, GeminiStop>,
        Vec<GeminiNotice>,
        Vec<String>,
    ) {
        run_batches(1, replies).await
    }

    /// Runs `batches` batches one after the other, and returns the outcome of the last.
    async fn run_batches(
        batches: usize,
        replies: &'static [(u16, fn() -> String)],
    ) -> (
        Result<GeminiOutcome, GeminiStop>,
        Vec<GeminiNotice>,
        Vec<String>,
    ) {
        let mut server = mockito::Server::new_async().await;
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = asked.clone();
        let reply_index = Arc::new(Mutex::new(0usize));
        let status_index = reply_index.clone();
        let _mock = server
            .mock("POST", mockito::Matcher::Any)
            .match_header("x-goog-api-key", "test-key")
            .with_status_code_from_request(move |request| {
                seen.lock().unwrap().push(request.path().to_string());
                let index = *status_index.lock().unwrap();
                replies[index.min(replies.len() - 1)].0.into()
            })
            .with_body_from_request(move |_| {
                let mut index = reply_index.lock().unwrap();
                let body = replies[(*index).min(replies.len() - 1)].1();
                *index += 1;
                body.into_bytes()
            })
            .create_async()
            .await;
        let mut notices = Vec::new();
        let mut translator = fast_translator(&server.url());
        let mut outcome = Ok(GeminiOutcome::Answered(GeminiAnswer::default()));
        for _ in 0..batches {
            outcome = translator
                .translate(
                    &request(&[("line-a", "Hello."), ("line-b", "Bye.")]),
                    &CancellationToken::new(),
                    &mut |notice| notices.push(notice),
                )
                .await;
        }
        let asked = asked
            .lock()
            .unwrap()
            .iter()
            .map(|path| {
                path.trim_start_matches("/models/")
                    .trim_end_matches(":generateContent")
                    .to_string()
            })
            .collect();
        (outcome, notices, asked)
    }

    fn both_lines() -> String {
        answer_body(
            r#"{"translations":[{"id":"u1","translation":"สวัสดี"},{"id":"u2","translation":"ลาก่อน"}]}"#,
            "STOP",
        )
    }

    fn answered(model_id: &str) -> Result<GeminiOutcome, GeminiStop> {
        Ok(GeminiOutcome::Answered(GeminiAnswer {
            translations: HashMap::from([
                ("line-a".to_string(), "สวัสดี".to_string()),
                ("line-b".to_string(), "ลาก่อน".to_string()),
            ]),
            cut_short: false,
            model_id: model_id.to_string(),
        }))
    }

    #[test]
    fn a_request_carries_scenes_context_names_and_repairs() {
        let request = GeminiRequest {
            scenes: vec![
                GeminiScene {
                    previous_lines: vec![BatchContextLine {
                        speaker: Some("Mina".to_string()),
                        text: "Wait!".to_string(),
                        translation: Some("เดี๋ยวก่อน!".to_string()),
                    }],
                    items: vec![BatchTranslationInput {
                        speaker: Some("Ren".to_string()),
                        rejected: Some(RejectedTranslation {
                            translation: "Why?".to_string(),
                            problem: "It is not Thai.".to_string(),
                        }),
                        ..line("line-a", "Why?")
                    }],
                },
                GeminiScene {
                    previous_lines: Vec::new(),
                    items: vec![line("line-b", "The next map.")],
                },
            ],
            glossary: vec![BatchGlossaryEntry {
                name: "Ren".to_string(),
                thai_name: Some("เรน".to_string()),
                gender: "male".to_string(),
                honorific_usage: None,
            }],
        };

        let (body, line_by_alias) = request_body(&GEMINI_MODELS[0], &request);
        let payload: Value = serde_json::from_str(
            body["contents"][0]["parts"][0]["text"]
                .as_str()
                .expect("text"),
        )
        .expect("JSON payload");

        assert_eq!(
            payload["scenes"],
            json!([
                {
                    "context": [{ "speaker": "Mina", "text": "Wait!", "translation": "เดี๋ยวก่อน!" }],
                    "items": [{ "id": "u1", "speaker": "Ren", "text": "Why?", "rejected_translation": "Why?", "problem": "It is not Thai." }],
                },
                { "items": [{ "id": "u2", "text": "The next map." }] },
            ])
        );
        assert_eq!(payload["glossary"][0]["thai_name"], "เรน");
        assert_eq!(
            line_by_alias,
            HashMap::from([
                ("u1".to_string(), "line-a".to_string()),
                ("u2".to_string(), "line-b".to_string()),
            ])
        );
        assert_eq!(
            body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
            "LOW"
        );
        assert!(
            body["generationConfig"].get("temperature").is_none(),
            "newer models refuse or ignore it"
        );
    }

    #[test]
    fn an_answer_that_was_cut_short_gives_the_lines_before_the_cut() {
        let aliases = HashMap::from([
            ("u1".to_string(), "line-a".to_string()),
            ("u2".to_string(), "line-b".to_string()),
            ("u3".to_string(), "line-c".to_string()),
        ]);
        let cut = r#"{"translations": [ {"id":"u1","translation":"หนึ่ง [1]"}, {"id":"u2","translation":""}, {"id":"u9","translation":"ไม่ได้ขอ"}, {"id":"u3","transla"#;
        let answer: Value = serde_json::from_str(&answer_body(cut, "MAX_TOKENS")).expect("answer");

        let read = read_answer(&GEMINI_MODELS[0], &answer, &aliases).expect("lines");

        assert!(read.cut_short);
        assert_eq!(
            read.translations,
            HashMap::from([("line-a".to_string(), "หนึ่ง [1]".to_string())]),
            "an empty text and an unknown ID are left out"
        );
    }

    #[tokio::test]
    async fn the_first_model_answers_and_its_thoughts_are_not_read() {
        let (outcome, notices, asked) = run(&[(200, both_lines)]).await;

        assert_eq!(outcome, answered("gemini-4-hydrogen"));
        assert!(notices.is_empty());
        assert_eq!(asked, ["gemini-4-hydrogen"]);
    }

    #[tokio::test]
    async fn a_model_without_requests_left_today_gives_way_to_the_next() {
        fn daily() -> String {
            quota_body(
                "GenerateRequestsPerDayPerProjectPerModel-FreeTier",
                "25",
                "41s",
            )
        }
        fn not_offered() -> String {
            quota_body(
                "GenerateRequestsPerMinutePerProjectPerModel-FreeTier",
                "0",
                "41s",
            )
        }
        let (outcome, notices, asked) =
            run(&[(429, daily), (429, not_offered), (200, both_lines)]).await;

        assert_eq!(outcome, answered("gemini-3.7-flash"));
        assert_eq!(
            notices,
            [
                GeminiNotice::ModelChanged {
                    model: GEMINI_MODELS[1]
                },
                GeminiNotice::ModelChanged {
                    model: GEMINI_MODELS[2]
                },
            ]
        );
        assert_eq!(
            asked,
            ["gemini-4-hydrogen", "gemini-3.8-flash", "gemini-3.7-flash"]
        );

        let (stopped, _, asked) = run(&[(429, daily)]).await;
        assert!(
            matches!(stopped, Err(GeminiStop::DailyLimit(_))),
            "{stopped:?}"
        );
        assert_eq!(asked.len(), GEMINI_MODELS.len());
    }

    #[tokio::test]
    async fn a_limit_per_minute_is_waited_out_with_the_same_model() {
        fn minute() -> String {
            quota_body(
                "GenerateRequestsPerMinutePerProjectPerModel-FreeTier",
                "5",
                "12.5s",
            )
        }
        let (outcome, notices, asked) = run(&[(429, minute), (200, both_lines)]).await;

        assert_eq!(outcome, answered("gemini-4-hydrogen"));
        assert_eq!(notices, [GeminiNotice::Waiting { seconds: 13 }]);
        assert_eq!(asked.len(), 2);
    }

    #[tokio::test]
    async fn an_overloaded_model_gives_way_after_a_few_tries() {
        let (outcome, notices, asked) = run(&[
            (503, || "overloaded".to_string()),
            (503, || "overloaded".to_string()),
            (503, || "overloaded".to_string()),
            (503, || "overloaded".to_string()),
            (503, || "overloaded".to_string()),
            (200, both_lines),
        ])
        .await;

        assert_eq!(outcome, answered("gemini-3.8-flash"));
        assert_eq!(notices.len(), BUSY_WAITS_SECS.len() + 1);
        assert_eq!(asked.len(), BUSY_WAITS_SECS.len() + 2);
    }

    #[tokio::test]
    async fn a_model_that_failed_on_one_batch_only_is_asked_about_the_next() {
        fn useless() -> String {
            answer_body("I would rather not.", "OTHER")
        }
        let (outcome, notices, asked) = run_batches(
            2,
            &[
                (200, useless),
                (200, useless),
                (200, both_lines),
                (200, both_lines),
            ],
        )
        .await;

        assert_eq!(outcome, answered("gemini-4-hydrogen"));
        assert_eq!(
            notices,
            [GeminiNotice::ModelChanged {
                model: GEMINI_MODELS[1]
            }]
        );
        assert_eq!(
            asked,
            [
                "gemini-4-hydrogen",
                "gemini-4-hydrogen",
                "gemini-3.8-flash",
                "gemini-4-hydrogen",
            ]
        );
    }

    #[tokio::test]
    async fn a_batch_without_a_usable_answer_leaves_the_models_for_the_next() {
        fn useless() -> String {
            answer_body("I would rather not.", "OTHER")
        }
        let (outcome, _, asked) = run(&[(200, useless)]).await;

        assert!(
            matches!(outcome, Ok(GeminiOutcome::Unusable(_))),
            "{outcome:?}"
        );
        assert_eq!(asked.len(), GEMINI_MODELS.len() + 1);
    }

    #[tokio::test]
    async fn a_key_that_cannot_work_stops_at_once_with_the_reason() {
        // The answer Google gives for a project that pays in advance and has nothing left.
        fn no_credit() -> String {
            json!({ "error": { "code": 402, "message": "Your prepayment credits are depleted.", "status": "RESOURCE_EXHAUSTED" } }).to_string()
        }
        fn bad_key() -> String {
            json!({ "error": { "code": 400, "message": "API key not valid.", "status": "INVALID_ARGUMENT", "details": [{ "reason": "API_KEY_INVALID" }] } }).to_string()
        }
        fn refused() -> String {
            json!({ "error": { "code": 403, "message": "Your API key was reported as leaked.", "status": "PERMISSION_DENIED" } }).to_string()
        }

        let (credit, _, asked) = run(&[(402, no_credit)]).await;
        assert!(
            matches!(&credit, Err(GeminiStop::NoCredit(detail)) if detail.contains("depleted")),
            "{credit:?}"
        );
        assert_eq!(asked.len(), 1, "another model of the same key cannot help");
        for (status, stopped) in [
            (400, run(&[(400, bad_key)]).await.0),
            (403, run(&[(403, refused)]).await.0),
        ] {
            assert!(
                matches!(stopped, Err(GeminiStop::KeyRejected(_))),
                "{status}: {stopped:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_key_is_kept_when_it_can_translate_now_or_later() {
        async fn check(status: usize, body: String) -> Result<(), GeminiStop> {
            let mut server = mockito::Server::new_async().await;
            let _mock = server
                .mock("POST", "/models/gemini-3.5-flash-lite:generateContent")
                .match_header("x-goog-api-key", "my-key")
                .with_status(status)
                .with_body(body)
                .create_async()
                .await;
            GeminiClient::new(&server.url(), " my-key ")
                .expect("client")
                .check_key()
                .await
        }
        let error = |code: u16, status: &str| {
            json!({ "error": { "code": code, "message": "No.", "status": status } }).to_string()
        };

        assert_eq!(check(200, answer_body("OK", "STOP")).await, Ok(()));
        assert_eq!(check(503, error(503, "UNAVAILABLE")).await, Ok(()));
        assert_eq!(check(404, error(404, "NOT_FOUND")).await, Ok(()));
        assert_eq!(
            check(
                429,
                quota_body(
                    "GenerateRequestsPerDayPerProjectPerModel-FreeTier",
                    "25",
                    "9s"
                )
            )
            .await,
            Ok(())
        );
        assert!(matches!(
            check(402, error(402, "RESOURCE_EXHAUSTED")).await,
            Err(GeminiStop::NoCredit(_))
        ));
        assert!(matches!(
            check(403, error(403, "PERMISSION_DENIED")).await,
            Err(GeminiStop::KeyRejected(_))
        ));
    }

    #[tokio::test]
    async fn blocked_lines_are_reported_so_the_batch_can_be_split() {
        fn blocked() -> String {
            json!({ "promptFeedback": { "blockReason": "PROHIBITED_CONTENT" } }).to_string()
        }
        let (outcome, _, asked) = run(&[(200, blocked)]).await;

        assert_eq!(
            outcome,
            Ok(GeminiOutcome::Blocked("PROHIBITED_CONTENT".to_string()))
        );
        assert_eq!(asked.len(), 1);
    }

    #[tokio::test]
    async fn no_connection_is_tried_again_and_then_stops() {
        let closed_port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .expect("reserve a local port")
            .port();
        let mut notices = Vec::new();
        let stopped = fast_translator(&format!("http://127.0.0.1:{closed_port}"))
            .translate(
                &request(&[("line-a", "Hello.")]),
                &CancellationToken::new(),
                &mut |notice| notices.push(notice),
            )
            .await;

        assert!(
            matches!(&stopped, Err(GeminiStop::Offline(detail)) if !detail.contains("test-key")),
            "{stopped:?}"
        );
        assert_eq!(notices.len(), OFFLINE_WAITS_SECS.len());
    }

    #[tokio::test]
    async fn a_known_limit_per_minute_paces_the_next_requests() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("POST", mockito::Matcher::Any)
            .with_body(both_lines())
            .create_async()
            .await;
        let mut translator = fast_translator(&server.url());
        translator.models[0].per_minute = Some(2);
        let mut waits = 0;
        for _ in 0..3 {
            translator
                .translate(
                    &request(&[("line-a", "Hello."), ("line-b", "Bye.")]),
                    &CancellationToken::new(),
                    &mut |notice| {
                        waits += usize::from(matches!(notice, GeminiNotice::Waiting { .. }))
                    },
                )
                .await
                .expect("answer");
        }

        assert_eq!(waits, 1, "the third request in one minute has to wait");
    }
}
