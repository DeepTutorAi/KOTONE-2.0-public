use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

const OPENAI_MODELS_ENDPOINT: &str = "https://api.openai.com/v1/models";
const GEMINI_MODELS_ENDPOINT: &str =
    "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1";
const DEEPSEEK_MODELS_ENDPOINT: &str = "https://api.deepseek.com/models";
const QWEN_MODELS_ENDPOINT: &str = "https://dashscope.aliyuncs.com/compatible-mode/v1/models";
const CLAUDE_MODELS_ENDPOINT: &str = "https://api.anthropic.com/v1/models";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const OPENAI_CURATED_MODELS: &[(&str, &str)] = &[
    ("gpt-5.4", "GPT-5.4"),
    ("gpt-5.4-mini", "GPT-5.4 Mini"),
    ("gpt-5.4-nano", "GPT-5.4 Nano"),
];
const GEMINI_CURATED_MODELS: &[(&str, &str)] = &[
    ("gemini-3.5-flash", "Gemini 3.5 Flash"),
    ("gemini-3.1-flash-lite", "Gemini 3.1 Flash-Lite"),
    ("gemini-3-flash-preview", "Gemini 3 Flash Preview"),
    ("gemini-3.1-pro-preview", "Gemini 3.1 Pro Preview"),
];
const DEEPSEEK_CURATED_MODELS: &[(&str, &str)] = &[
    ("deepseek-v4-pro", "DeepSeek V4 Pro"),
    ("deepseek-v4-flash", "DeepSeek V4 Flash"),
];
const QWEN_CURATED_MODELS: &[(&str, &str)] = &[
    ("qwen3.7-max", "Qwen3.7 Max"),
    ("qwen3.7-plus", "Qwen3.7 Plus"),
    ("qwen3.6-flash", "Qwen3.6 Flash"),
    ("qwen3.6-plus", "Qwen3.6 Plus"),
    ("qwen3.5-plus", "Qwen3.5 Plus"),
    ("qwen3.5-flash", "Qwen3.5 Flash"),
];
const CLAUDE_CURATED_MODELS: &[(&str, &str)] = &[
    ("claude-sonnet-5", "Claude Sonnet 5"),
    ("claude-haiku-4-5", "Claude Haiku 4.5"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudProviderKind {
    Openai,
    Gemini,
    Deepseek,
    Qwen,
    Claude,
}

impl CloudProviderKind {
    /// All providers with a real key-test/chat-test implementation today
    /// (K3_Part_3.md §12.2 / §13). Extend this when a new provider gains one.
    pub const ALL: [CloudProviderKind; 5] = [
        Self::Openai,
        Self::Gemini,
        Self::Deepseek,
        Self::Qwen,
        Self::Claude,
    ];

    fn model_list_url(self) -> &'static str {
        match self {
            Self::Openai => OPENAI_MODELS_ENDPOINT,
            Self::Gemini => GEMINI_MODELS_ENDPOINT,
            Self::Deepseek => DEEPSEEK_MODELS_ENDPOINT,
            Self::Qwen => QWEN_MODELS_ENDPOINT,
            Self::Claude => CLAUDE_MODELS_ENDPOINT,
        }
    }

    fn tested_endpoint_label(self) -> &'static str {
        match self {
            Self::Openai => "GET /v1/models",
            Self::Gemini => "GET /v1beta/models",
            Self::Deepseek => "GET /models",
            Self::Qwen => "GET /compatible-mode/v1/models",
            Self::Claude => "GET /v1/models",
        }
    }

    /// Endpoint used for the real interactive Chat Test (K3_Part_3.md §14). All three
    /// providers use the universal OpenAI-compatible `chat/completions` shape here
    /// (Gemini via its openai-compat base, distinct from the native model-list endpoint
    /// above) — see §14.2.1 for why this is a deliberate implementation simplification.
    fn chat_completions_url(self) -> &'static str {
        match self {
            Self::Openai => "https://api.openai.com/v1/chat/completions",
            Self::Gemini => {
                "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions"
            }
            Self::Deepseek => "https://api.deepseek.com/chat/completions",
            Self::Qwen => "https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions",
            Self::Claude => "https://api.anthropic.com/v1/messages",
        }
    }

    /// Stable key used as the Windows Credential Manager target suffix
    /// (K3_Part_3.md §13.1) — never displayed to the user.
    pub fn credential_key(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Gemini => "gemini",
            Self::Deepseek => "deepseek",
            Self::Qwen => "qwen",
            Self::Claude => "claude",
        }
    }

    pub fn display_label(self) -> &'static str {
        match self {
            Self::Openai => "OpenAI",
            Self::Gemini => "Gemini",
            Self::Deepseek => "DeepSeek",
            Self::Qwen => "Qwen",
            Self::Claude => "Claude",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CuratedCloudModelDescriptor {
    pub provider_kind: CloudProviderKind,
    pub model_id: String,
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CuratedCloudProviderCatalog {
    pub provider_kind: CloudProviderKind,
    pub provider_label: String,
    pub models: Vec<CuratedCloudModelDescriptor>,
}

fn curated_model_pairs(
    provider_kind: CloudProviderKind,
) -> &'static [(&'static str, &'static str)] {
    match provider_kind {
        CloudProviderKind::Openai => OPENAI_CURATED_MODELS,
        CloudProviderKind::Gemini => GEMINI_CURATED_MODELS,
        CloudProviderKind::Deepseek => DEEPSEEK_CURATED_MODELS,
        CloudProviderKind::Qwen => QWEN_CURATED_MODELS,
        CloudProviderKind::Claude => CLAUDE_CURATED_MODELS,
    }
}

pub fn curated_cloud_models(provider_kind: CloudProviderKind) -> Vec<CuratedCloudModelDescriptor> {
    curated_model_pairs(provider_kind)
        .iter()
        .map(|(model_id, display_name)| CuratedCloudModelDescriptor {
            provider_kind,
            model_id: (*model_id).to_string(),
            display_name: (*display_name).to_string(),
        })
        .collect()
}

pub fn curated_cloud_model_catalog() -> Vec<CuratedCloudProviderCatalog> {
    CloudProviderKind::ALL
        .into_iter()
        .map(|provider_kind| CuratedCloudProviderCatalog {
            provider_kind,
            provider_label: provider_kind.display_label().to_string(),
            models: curated_cloud_models(provider_kind),
        })
        .collect()
}

pub fn curated_cloud_model_ids(provider_kind: CloudProviderKind) -> Vec<String> {
    curated_model_pairs(provider_kind)
        .iter()
        .map(|(model_id, _)| (*model_id).to_string())
        .collect()
}

pub fn find_curated_cloud_model(
    provider_kind: CloudProviderKind,
    model_id: &str,
) -> Option<CuratedCloudModelDescriptor> {
    let requested = model_id.trim();
    curated_cloud_models(provider_kind)
        .into_iter()
        .find(|model| model.model_id == requested)
}

pub fn apply_curated_available_models(result: &mut CloudProviderKeyTestResult) {
    if result.auth_status == CloudProviderAuthStatus::Passed {
        let curated_ids = curated_cloud_model_ids(result.provider_kind);
        result.usage_summary = Some(format!(
            "{} curated K3 cloud model(s); provider model-list response used for key validation only.",
            curated_ids.len()
        ));
        result.available_model_ids = curated_ids;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudProviderAuthStatus {
    NotTested,
    Passed,
    /// The provider rejected the key (HTTP 401 or 403).
    Failed,
    /// The check failed for a reason that does not prove the key is wrong.
    Unverified,
    RateLimited,
    ProviderUnreachable,
}

#[derive(Debug, Clone, Serialize)]
pub struct CloudProviderKeyTestResult {
    pub provider_kind: CloudProviderKind,
    pub auth_status: CloudProviderAuthStatus,
    pub reachable: bool,
    pub tested_endpoint_or_model: String,
    pub latency_ms: u128,
    pub usage_summary: Option<String>,
    pub sanitized_error_code: Option<String>,
    pub sanitized_error_message: Option<String>,
    pub key_fingerprint: String,
    /// Model IDs shown by Kotone after validation. For the Model & Runtime UI
    /// this is the curated K3 brief list; provider model-list calls are used
    /// only to validate that the key is usable.
    pub available_model_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloudProviderKeyTestError {
    pub code: String,
    pub message: String,
    pub provider_kind: Option<CloudProviderKind>,
    pub key_fingerprint: Option<String>,
}

impl CloudProviderKeyTestError {
    fn invalid_request(message: &str) -> Self {
        Self {
            code: "cloud_key_test_invalid_request".to_string(),
            message: message.to_string(),
            provider_kind: None,
            key_fingerprint: None,
        }
    }
}

pub async fn test_cloud_provider_key(
    provider_kind: CloudProviderKind,
    api_key: &str,
) -> Result<CloudProviderKeyTestResult, CloudProviderKeyTestError> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(CloudProviderKeyTestError::invalid_request(
            "API key is required for this provider smoke test.",
        ));
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| CloudProviderKeyTestError::invalid_request("HTTP client setup failed."))?;

    test_cloud_provider_key_with_client(
        &client,
        provider_kind,
        key,
        provider_kind.model_list_url(),
        provider_kind.tested_endpoint_label(),
    )
    .await
}

async fn test_cloud_provider_key_with_client(
    client: &reqwest::Client,
    provider_kind: CloudProviderKind,
    api_key: &str,
    endpoint_url: &str,
    endpoint_label: &str,
) -> Result<CloudProviderKeyTestResult, CloudProviderKeyTestError> {
    let key_fingerprint = key_fingerprint(api_key);
    let started_at = Instant::now();
    let response = match provider_kind {
        CloudProviderKind::Openai | CloudProviderKind::Deepseek | CloudProviderKind::Qwen => {
            client.get(endpoint_url).bearer_auth(api_key).send().await
        }
        CloudProviderKind::Gemini => {
            client
                .get(endpoint_url)
                .header("x-goog-api-key", api_key)
                .send()
                .await
        }
        CloudProviderKind::Claude => {
            client
                .get(endpoint_url)
                .header("x-api-key", api_key)
                .header("anthropic-version", ANTHROPIC_VERSION)
                .send()
                .await
        }
    };
    let latency_ms = started_at.elapsed().as_millis();

    let response = match response {
        Ok(response) => response,
        Err(error) => {
            return Ok(CloudProviderKeyTestResult {
                provider_kind,
                auth_status: CloudProviderAuthStatus::ProviderUnreachable,
                reachable: false,
                tested_endpoint_or_model: endpoint_label.to_string(),
                latency_ms,
                usage_summary: None,
                sanitized_error_code: Some("network_failure".to_string()),
                sanitized_error_message: Some(sanitize_error_message(&error.to_string(), api_key)),
                key_fingerprint,
                available_model_ids: Vec::new(),
            });
        }
    };

    let status = response.status();
    let body_text = response.text().await.unwrap_or_default();
    let parsed_body = serde_json::from_str::<Value>(&body_text).ok();

    if status.is_success() {
        let malformed = parsed_body
            .as_ref()
            .map(|body| !model_list_has_entries(provider_kind, body))
            .unwrap_or(true);
        if malformed {
            return Ok(CloudProviderKeyTestResult {
                provider_kind,
                auth_status: CloudProviderAuthStatus::Unverified,
                reachable: true,
                tested_endpoint_or_model: endpoint_label.to_string(),
                latency_ms,
                usage_summary: None,
                sanitized_error_code: Some("malformed_provider_response".to_string()),
                sanitized_error_message: Some(
                    "Provider response did not contain a recognizable model list.".to_string(),
                ),
                key_fingerprint,
                available_model_ids: Vec::new(),
            });
        }

        return Ok(CloudProviderKeyTestResult {
            provider_kind,
            auth_status: CloudProviderAuthStatus::Passed,
            reachable: true,
            tested_endpoint_or_model: endpoint_label.to_string(),
            latency_ms,
            usage_summary: model_list_usage_summary(provider_kind, parsed_body.as_ref()),
            sanitized_error_code: None,
            sanitized_error_message: None,
            key_fingerprint,
            available_model_ids: parsed_body
                .as_ref()
                .map(|body| extract_available_model_ids(provider_kind, body))
                .unwrap_or_default(),
        });
    }

    let (auth_status, code) = match status.as_u16() {
        401 | 403 => (CloudProviderAuthStatus::Failed, "unauthorized_or_forbidden"),
        429 => (CloudProviderAuthStatus::RateLimited, "rate_limited"),
        500..=599 => (
            CloudProviderAuthStatus::ProviderUnreachable,
            "provider_unreachable",
        ),
        _ => (CloudProviderAuthStatus::Unverified, "provider_error"),
    };

    Ok(CloudProviderKeyTestResult {
        provider_kind,
        auth_status,
        reachable: status.as_u16() < 500,
        tested_endpoint_or_model: endpoint_label.to_string(),
        latency_ms,
        usage_summary: None,
        sanitized_error_code: Some(code.to_string()),
        sanitized_error_message: Some(provider_error_message(
            parsed_body.as_ref(),
            &body_text,
            api_key,
        )),
        key_fingerprint,
        available_model_ids: Vec::new(),
    })
}

/// Extracts the real model IDs an account can access from a successful model-list
/// response body. Never returns a hardcoded/static catalog entry — only what the
/// provider itself reported for this key (K3_Part_3.md §12.2). Deduplicated, sorted,
/// and capped to a sane UI size.
fn extract_available_model_ids(provider_kind: CloudProviderKind, body: &Value) -> Vec<String> {
    const MAX_MODELS: usize = 50;

    let mut ids: Vec<String> = match provider_kind {
        CloudProviderKind::Openai
        | CloudProviderKind::Deepseek
        | CloudProviderKind::Qwen
        | CloudProviderKind::Claude => body
            .get("data")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("id").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        CloudProviderKind::Gemini => body
            .get("models")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("name").and_then(Value::as_str))
                    .map(|name| name.strip_prefix("models/").unwrap_or(name).to_string())
                    .collect()
            })
            .unwrap_or_default(),
    };

    ids.sort();
    ids.dedup();
    ids.truncate(MAX_MODELS);
    ids
}

/// Result of a real interactive Chat Test message round trip (K3_Part_3.md §14.2).
/// Distinct from `CloudProviderKeyTestResult`: this performs an actual chat completion
/// with a user-chosen message and model, not just an auth/model-list smoke test.
#[derive(Debug, Clone, Serialize)]
pub struct CloudChatTestResult {
    pub provider_kind: CloudProviderKind,
    pub model_id: String,
    pub response_text: String,
    pub latency_ms: u128,
    pub key_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CloudChatTestError {
    pub code: String,
    pub message: String,
}

impl CloudChatTestError {
    fn invalid_request(message: &str) -> Self {
        Self {
            code: "cloud_chat_test_invalid_request".to_string(),
            message: message.to_string(),
        }
    }

    fn from_provider(code: &str, message: String) -> Self {
        Self {
            code: code.to_string(),
            message,
        }
    }
}

/// Sends one real chat-completion message to `provider_kind` using `model_id` (must be
/// one of Kotone's curated K3 model IDs for that provider), streaming
/// the reply token-by-token via `on_delta` as the provider actually generates it (real
/// SSE streaming, not a simulated typing effect) and returning the full assistant reply
/// once the stream ends. This is a live, billable provider call — callers must only
/// invoke it from an explicit user action (K3_Part_3.md §14.2), never automatically.
pub async fn send_cloud_chat_test_message(
    provider_kind: CloudProviderKind,
    api_key: &str,
    model_id: &str,
    message: &str,
    cancel_token: Option<&CancellationToken>,
    on_delta: impl FnMut(&str) + Send,
) -> Result<CloudChatTestResult, CloudChatTestError> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(CloudChatTestError::invalid_request(
            "No saved API key for this provider. Save a key first.",
        ));
    }
    let model = model_id.trim();
    if model.is_empty() {
        return Err(CloudChatTestError::invalid_request(
            "Select a model before sending a chat test message.",
        ));
    }
    if find_curated_cloud_model(provider_kind, model).is_none() {
        return Err(CloudChatTestError::invalid_request(
            "Selected cloud model is not in the curated K3 cloud catalog.",
        ));
    }
    let text = message.trim();
    if text.is_empty() {
        return Err(CloudChatTestError::invalid_request(
            "Message must not be empty.",
        ));
    }

    // Streaming generation can legitimately take much longer than the 15s smoke-test
    // timeout used elsewhere in this file — a generous per-request bound avoids a
    // slow-but-alive stream being killed mid-read and mis-reported by reqwest as a
    // generic body-decode error instead of a clear timeout.
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|_| CloudChatTestError::invalid_request("HTTP client setup failed."))?;

    match provider_kind {
        CloudProviderKind::Claude => {
            send_claude_messages_chat_test_message_with_client(
                &client,
                provider_kind,
                key,
                model,
                text,
                provider_kind.chat_completions_url(),
                cancel_token,
                on_delta,
            )
            .await
        }
        _ => {
            send_openai_compatible_chat_test_message_with_client(
                &client,
                provider_kind,
                key,
                model,
                text,
                provider_kind.chat_completions_url(),
                cancel_token,
                on_delta,
            )
            .await
        }
    }
}

fn openai_compatible_token_limit_key(provider_kind: CloudProviderKind) -> &'static str {
    match provider_kind {
        CloudProviderKind::Openai => "max_completion_tokens",
        CloudProviderKind::Gemini | CloudProviderKind::Deepseek | CloudProviderKind::Qwen => {
            "max_tokens"
        }
        CloudProviderKind::Claude => "max_tokens",
    }
}

fn openai_compatible_chat_test_payload(
    provider_kind: CloudProviderKind,
    model_id: &str,
    message: &str,
) -> Value {
    let mut payload = serde_json::json!({
        "model": model_id,
        "messages": [{ "role": "user", "content": message }],
        "stream": true,
    });
    payload[openai_compatible_token_limit_key(provider_kind)] = serde_json::json!(512);
    payload
}

async fn send_openai_compatible_chat_test_message_with_client(
    client: &reqwest::Client,
    provider_kind: CloudProviderKind,
    api_key: &str,
    model_id: &str,
    message: &str,
    endpoint_url: &str,
    cancel_token: Option<&CancellationToken>,
    on_delta: impl FnMut(&str) + Send,
) -> Result<CloudChatTestResult, CloudChatTestError> {
    let key_fingerprint_value = key_fingerprint(api_key);
    // Universal OpenAI-compatible chat/completions shape, streamed — see §14.2.1 for
    // why this is used for all three providers, including Gemini's openai-compat
    // endpoint.
    let payload = openai_compatible_chat_test_payload(provider_kind, model_id, message);

    let started_at = Instant::now();
    let request_future = client
        .post(endpoint_url)
        .bearer_auth(api_key)
        .json(&payload)
        .send();

    let response = if let Some(token) = cancel_token {
        tokio::select! {
            _ = token.cancelled() => {
                return Err(CloudChatTestError::from_provider(
                    "chat_test_cancelled",
                    "Chat test request cancelled.".to_string(),
                ));
            }
            result = request_future => result
        }
    } else {
        request_future.await
    };

    let response = match response {
        Ok(response) => response,
        Err(error) => {
            return Err(CloudChatTestError::from_provider(
                "network_failure",
                sanitize_error_message(&error.to_string(), api_key),
            ));
        }
    };

    let status = response.status();
    if !status.is_success() {
        let body_text = response.text().await.unwrap_or_default();
        let parsed_body = serde_json::from_str::<Value>(&body_text).ok();
        let code = match status.as_u16() {
            401 | 403 => "unauthorized_or_forbidden",
            429 => "rate_limited",
            500..=599 => "provider_unreachable",
            _ => "provider_error",
        };
        return Err(CloudChatTestError::from_provider(
            code,
            provider_error_message(parsed_body.as_ref(), &body_text, api_key),
        ));
    }

    let response_text =
        crate::sse_chat_stream::read_chat_completion_sse_stream(response, cancel_token, on_delta)
            .await
            .map_err(|error| {
                let code = if cancel_token.is_some_and(CancellationToken::is_cancelled) {
                    "chat_test_cancelled"
                } else {
                    "stream_read_failed"
                };
                CloudChatTestError::from_provider(code, sanitize_error_message(&error, api_key))
            })?;

    let latency_ms = started_at.elapsed().as_millis();

    if response_text.trim().is_empty() {
        return Err(CloudChatTestError::from_provider(
            "malformed_or_empty_response",
            "Provider stream did not contain a recognizable, non-empty chat completion."
                .to_string(),
        ));
    }

    Ok(CloudChatTestResult {
        provider_kind,
        model_id: model_id.to_string(),
        response_text,
        latency_ms,
        key_fingerprint: key_fingerprint_value,
    })
}

async fn send_claude_messages_chat_test_message_with_client(
    client: &reqwest::Client,
    provider_kind: CloudProviderKind,
    api_key: &str,
    model_id: &str,
    message: &str,
    endpoint_url: &str,
    cancel_token: Option<&CancellationToken>,
    on_delta: impl FnMut(&str) + Send,
) -> Result<CloudChatTestResult, CloudChatTestError> {
    let key_fingerprint_value = key_fingerprint(api_key);
    let payload = serde_json::json!({
        "model": model_id,
        "messages": [{ "role": "user", "content": message }],
        "max_tokens": 512,
        "stream": true,
    });

    let started_at = Instant::now();
    let request_future = client
        .post(endpoint_url)
        .header("x-api-key", api_key)
        .header("anthropic-version", ANTHROPIC_VERSION)
        .json(&payload)
        .send();

    let response = if let Some(token) = cancel_token {
        tokio::select! {
            _ = token.cancelled() => {
                return Err(CloudChatTestError::from_provider(
                    "chat_test_cancelled",
                    "Chat test request cancelled.".to_string(),
                ));
            }
            result = request_future => result
        }
    } else {
        request_future.await
    };

    let response = match response {
        Ok(response) => response,
        Err(error) => {
            return Err(CloudChatTestError::from_provider(
                "network_failure",
                sanitize_error_message(&error.to_string(), api_key),
            ));
        }
    };

    let status = response.status();
    if !status.is_success() {
        let body_text = response.text().await.unwrap_or_default();
        let parsed_body = serde_json::from_str::<Value>(&body_text).ok();
        let code = match status.as_u16() {
            401 | 403 => "unauthorized_or_forbidden",
            429 => "rate_limited",
            500..=599 => "provider_unreachable",
            _ => "provider_error",
        };
        return Err(CloudChatTestError::from_provider(
            code,
            provider_error_message(parsed_body.as_ref(), &body_text, api_key),
        ));
    }

    let response_text =
        crate::sse_chat_stream::read_claude_messages_sse_stream(response, cancel_token, on_delta)
            .await
            .map_err(|error| {
                let code = if cancel_token.is_some_and(CancellationToken::is_cancelled) {
                    "chat_test_cancelled"
                } else {
                    "stream_read_failed"
                };
                CloudChatTestError::from_provider(code, sanitize_error_message(&error, api_key))
            })?;

    let latency_ms = started_at.elapsed().as_millis();

    if response_text.trim().is_empty() {
        return Err(CloudChatTestError::from_provider(
            "malformed_or_empty_response",
            "Provider stream did not contain a recognizable, non-empty chat completion."
                .to_string(),
        ));
    }

    Ok(CloudChatTestResult {
        provider_kind,
        model_id: model_id.to_string(),
        response_text,
        latency_ms,
        key_fingerprint: key_fingerprint_value,
    })
}

fn model_list_has_entries(provider_kind: CloudProviderKind, body: &Value) -> bool {
    match provider_kind {
        CloudProviderKind::Openai
        | CloudProviderKind::Deepseek
        | CloudProviderKind::Qwen
        | CloudProviderKind::Claude => body
            .get("data")
            .and_then(Value::as_array)
            .map(|items| items.iter().any(|item| item.get("id").is_some()))
            .unwrap_or(false),
        CloudProviderKind::Gemini => body
            .get("models")
            .and_then(Value::as_array)
            .map(|items| items.iter().any(|item| item.get("name").is_some()))
            .unwrap_or(false),
    }
}

fn model_list_usage_summary(
    provider_kind: CloudProviderKind,
    body: Option<&Value>,
) -> Option<String> {
    let count = match provider_kind {
        CloudProviderKind::Openai
        | CloudProviderKind::Deepseek
        | CloudProviderKind::Qwen
        | CloudProviderKind::Claude => body?.get("data").and_then(Value::as_array).map(Vec::len)?,
        CloudProviderKind::Gemini => body?
            .get("models")
            .and_then(Value::as_array)
            .map(Vec::len)?,
    };
    Some(format!("model_list_count={}", count))
}

fn provider_error_message(body: Option<&Value>, raw_body: &str, api_key: &str) -> String {
    let message = body
        .and_then(|value| {
            value
                .pointer("/error/message")
                .or_else(|| value.get("message"))
        })
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            if raw_body.trim().is_empty() {
                "Provider returned an error without a response body."
            } else {
                "Provider returned an error response."
            }
        });
    sanitize_error_message(message, api_key)
}

pub fn key_fingerprint(api_key: &str) -> String {
    let trimmed = api_key.trim();
    masked_key_label(trimmed)
}

fn masked_key_label(api_key: &str) -> String {
    let chars: Vec<char> = api_key.chars().collect();
    format!("...{}", take_last_chars(&chars, 3))
}

fn take_last_chars(chars: &[char], count: usize) -> String {
    chars
        .iter()
        .rev()
        .take(count)
        .copied()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

fn sanitize_error_message(message: &str, api_key: &str) -> String {
    let mut sanitized = message.replace(api_key, "[redacted-api-key]");
    let trimmed = api_key.trim();
    if !trimmed.is_empty() {
        let fragments = [
            trimmed.chars().take(8).collect::<String>(),
            trimmed.chars().rev().take(8).collect::<String>(),
        ];
        for fragment in fragments {
            if fragment.len() >= 4 {
                sanitized = sanitized.replace(&fragment, "[redacted-key-fragment]");
            }
        }
    }
    if sanitized.trim().is_empty() {
        "Provider request failed.".to_string()
    } else {
        sanitized
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mockito::Server;

    async fn run_mocked_smoke(
        provider_kind: CloudProviderKind,
        status: usize,
        body: &str,
    ) -> CloudProviderKeyTestResult {
        let mut server = Server::new_async().await;
        let path = match provider_kind {
            CloudProviderKind::Openai | CloudProviderKind::Deepseek | CloudProviderKind::Qwen => {
                "/models"
            }
            CloudProviderKind::Gemini => "/v1beta/models",
            CloudProviderKind::Claude => "/v1/models",
        };
        let _mock = server
            .mock("GET", path)
            .with_status(status)
            .with_header("content-type", "application/json")
            .with_body(body)
            .create_async()
            .await;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .expect("client");
        let endpoint = format!("{}{}", server.url(), path);

        test_cloud_provider_key_with_client(
            &client,
            provider_kind,
            "sk-test-secret-value",
            &endpoint,
            "GET /models",
        )
        .await
        .expect("smoke result")
    }

    #[tokio::test]
    async fn success_returns_sanitized_passed_status() {
        let result = run_mocked_smoke(
            CloudProviderKind::Openai,
            200,
            r#"{"object":"list","data":[{"id":"gpt-test","object":"model"}]}"#,
        )
        .await;

        assert_eq!(result.auth_status, CloudProviderAuthStatus::Passed);
        assert!(result.reachable);
        assert_eq!(result.usage_summary.as_deref(), Some("model_list_count=1"));
        assert!(!result.key_fingerprint.contains("secret"));
    }

    #[tokio::test]
    async fn invalid_key_maps_to_failed_without_secret_echo() {
        let result = run_mocked_smoke(
            CloudProviderKind::Deepseek,
            401,
            r#"{"error":{"message":"bad sk-test-secret-value"}}"#,
        )
        .await;

        assert_eq!(result.auth_status, CloudProviderAuthStatus::Failed);
        assert_eq!(
            result.sanitized_error_code.as_deref(),
            Some("unauthorized_or_forbidden")
        );
        let message = result.sanitized_error_message.expect("message");
        assert!(!message.contains("sk-test-secret-value"));
        assert!(message.contains("[redacted-api-key]"));
    }

    #[tokio::test]
    async fn rate_limit_maps_to_rate_limited() {
        let result = run_mocked_smoke(
            CloudProviderKind::Openai,
            429,
            r#"{"error":{"message":"too many requests"}}"#,
        )
        .await;

        assert_eq!(result.auth_status, CloudProviderAuthStatus::RateLimited);
        assert_eq!(result.sanitized_error_code.as_deref(), Some("rate_limited"));
    }

    #[tokio::test]
    async fn network_failure_maps_to_provider_unreachable() {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(30))
            .build()
            .expect("client");

        let result = test_cloud_provider_key_with_client(
            &client,
            CloudProviderKind::Gemini,
            "gemini-test-secret-value",
            "http://127.0.0.1:9/v1beta/models",
            "GET /v1beta/models",
        )
        .await
        .expect("result");

        assert_eq!(
            result.auth_status,
            CloudProviderAuthStatus::ProviderUnreachable
        );
        assert!(!result.reachable);
        assert_eq!(
            result.sanitized_error_code.as_deref(),
            Some("network_failure")
        );
    }

    #[tokio::test]
    async fn empty_model_list_is_unverified_not_failed() {
        let result = run_mocked_smoke(CloudProviderKind::Gemini, 200, r#"{"models":[]}"#).await;

        assert_eq!(result.auth_status, CloudProviderAuthStatus::Unverified);
        assert_eq!(
            result.sanitized_error_code.as_deref(),
            Some("malformed_provider_response")
        );
    }

    #[tokio::test]
    async fn malformed_json_and_non_auth_client_errors_are_unverified() {
        let malformed = run_mocked_smoke(CloudProviderKind::Openai, 200, "not json").await;
        assert_eq!(malformed.auth_status, CloudProviderAuthStatus::Unverified);

        for status in [400, 404, 409, 422] {
            let result = run_mocked_smoke(
                CloudProviderKind::Claude,
                status,
                r#"{"error":{"message":"endpoint moved"}}"#,
            )
            .await;
            assert_eq!(
                result.auth_status,
                CloudProviderAuthStatus::Unverified,
                "HTTP {status} does not prove the key is wrong"
            );
            assert_eq!(
                result.sanitized_error_code.as_deref(),
                Some("provider_error")
            );
        }
    }

    #[tokio::test]
    async fn only_unauthorized_and_forbidden_mark_the_key_failed() {
        for status in [401, 403] {
            let result = run_mocked_smoke(CloudProviderKind::Qwen, status, "{}").await;
            assert_eq!(result.auth_status, CloudProviderAuthStatus::Failed);
        }
        let rate_limited = run_mocked_smoke(CloudProviderKind::Qwen, 429, "{}").await;
        assert_eq!(
            rate_limited.auth_status,
            CloudProviderAuthStatus::RateLimited
        );
    }

    #[test]
    fn unverified_status_serializes_for_the_frontend() {
        assert_eq!(
            serde_json::to_value(CloudProviderAuthStatus::Unverified).unwrap(),
            serde_json::json!("unverified")
        );
    }

    #[test]
    fn key_fingerprint_shows_only_last_three_characters() {
        let fingerprint = key_fingerprint("sk-test-secret-value");

        assert_eq!(fingerprint, "...lue");
        assert!(!fingerprint.contains("sk-"));
        assert!(!fingerprint.contains("sha256"));
        assert!(!fingerprint.contains("secret"));
        assert!(!fingerprint.contains("sk-test-secret-value"));
    }

    #[test]
    fn openai_chat_test_payload_uses_max_completion_tokens() {
        let payload =
            openai_compatible_chat_test_payload(CloudProviderKind::Openai, "gpt-5.4", "hello");

        assert_eq!(payload["max_completion_tokens"], serde_json::json!(512));
        assert!(payload.get("max_tokens").is_none());
    }

    #[test]
    fn non_openai_compatible_payload_keeps_max_tokens() {
        let payload = openai_compatible_chat_test_payload(
            CloudProviderKind::Gemini,
            "gemini-3.1-flash-lite",
            "hello",
        );

        assert_eq!(payload["max_tokens"], serde_json::json!(512));
        assert!(payload.get("max_completion_tokens").is_none());
    }

    async fn run_mocked_chat(
        provider_kind: CloudProviderKind,
        status: usize,
        body: &str,
    ) -> Result<CloudChatTestResult, CloudChatTestError> {
        let mut server = Server::new_async().await;
        let path = "/chat/completions";
        let _mock = server
            .mock("POST", path)
            .with_status(status)
            .with_header("content-type", "application/json")
            .with_body(body)
            .create_async()
            .await;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .expect("client");
        let endpoint = format!("{}{}", server.url(), path);

        send_openai_compatible_chat_test_message_with_client(
            &client,
            provider_kind,
            "sk-test-secret-value",
            "test-model",
            "hello",
            &endpoint,
            None,
            |_| {},
        )
        .await
    }

    #[tokio::test]
    async fn chat_test_success_returns_response_text() {
        let result = run_mocked_chat(
            CloudProviderKind::Openai,
            200,
            concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Hi \"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"there!\"}}]}\n\n",
                "data: [DONE]\n\n",
            ),
        )
        .await
        .expect("chat result");

        assert_eq!(result.response_text, "Hi there!");
        assert_eq!(result.model_id, "test-model");
        assert!(!result.key_fingerprint.contains("secret"));
    }

    #[tokio::test]
    async fn chat_test_streams_deltas_to_callback() {
        let mut server = Server::new_async().await;
        let path = "/chat/completions";
        let _mock = server
            .mock("POST", path)
            .with_status(200)
            .with_body(concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"lo!\"}}]}\n\n",
                "data: [DONE]\n\n",
            ))
            .create_async()
            .await;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .expect("client");
        let endpoint = format!("{}{}", server.url(), path);

        let mut seen = Vec::new();
        let result = send_openai_compatible_chat_test_message_with_client(
            &client,
            CloudProviderKind::Openai,
            "sk-test-secret-value",
            "test-model",
            "hello",
            &endpoint,
            None,
            |delta| seen.push(delta.to_string()),
        )
        .await
        .expect("chat result");

        assert_eq!(result.response_text, "Hello!");
        assert_eq!(seen, vec!["Hel".to_string(), "lo!".to_string()]);
    }

    #[tokio::test]
    async fn claude_chat_test_uses_messages_stream_shape() {
        let mut server = Server::new_async().await;
        let path = "/v1/messages";
        let _mock = server
            .mock("POST", path)
            .with_status(200)
            .with_body(concat!(
                "event: content_block_delta\n",
                "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Bon\"}}\n\n",
                "event: content_block_delta\n",
                "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"jour\"}}\n\n",
                "event: message_stop\n",
                "data: {\"type\":\"message_stop\"}\n\n",
            ))
            .create_async()
            .await;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .expect("client");
        let endpoint = format!("{}{}", server.url(), path);

        let mut seen = Vec::new();
        let result = send_claude_messages_chat_test_message_with_client(
            &client,
            CloudProviderKind::Claude,
            "sk-ant-test-secret-value",
            "claude-haiku-4-5",
            "hello",
            &endpoint,
            None,
            |delta| seen.push(delta.to_string()),
        )
        .await
        .expect("chat result");

        assert_eq!(result.response_text, "Bonjour");
        assert_eq!(seen, vec!["Bon".to_string(), "jour".to_string()]);
    }

    #[tokio::test]
    async fn chat_test_unauthorized_is_sanitized_error() {
        let error = run_mocked_chat(
            CloudProviderKind::Deepseek,
            401,
            r#"{"error":{"message":"bad sk-test-secret-value"}}"#,
        )
        .await
        .expect_err("expected error");

        assert_eq!(error.code, "unauthorized_or_forbidden");
        assert!(!error.message.contains("sk-test-secret-value"));
    }

    #[tokio::test]
    async fn chat_test_empty_completion_is_rejected() {
        let error = run_mocked_chat(CloudProviderKind::Openai, 200, "data: [DONE]\n\n")
            .await
            .expect_err("expected error");

        assert_eq!(error.code, "malformed_or_empty_response");
    }

    #[tokio::test]
    async fn chat_test_rejects_empty_inputs_without_network_call() {
        let err = send_cloud_chat_test_message(
            CloudProviderKind::Openai,
            "",
            "model",
            "hi",
            None,
            |_| {},
        )
        .await
        .expect_err("empty key should be rejected");
        assert_eq!(err.code, "cloud_chat_test_invalid_request");

        let err = send_cloud_chat_test_message(
            CloudProviderKind::Openai,
            "sk-key",
            "",
            "hi",
            None,
            |_| {},
        )
        .await
        .expect_err("empty model should be rejected");
        assert_eq!(err.code, "cloud_chat_test_invalid_request");

        let err = send_cloud_chat_test_message(
            CloudProviderKind::Openai,
            "sk-key",
            "model",
            "",
            None,
            |_| {},
        )
        .await
        .expect_err("empty message should be rejected");
        assert_eq!(err.code, "cloud_chat_test_invalid_request");
    }

    #[test]
    fn extract_available_model_ids_parses_openai_and_deepseek_shape() {
        let body: Value = serde_json::from_str(
            r#"{"object":"list","data":[{"id":"gpt-5.4-mini"},{"id":"gpt-5.4-nano"},{"id":"gpt-5.4-mini"}]}"#,
        )
        .unwrap();

        let ids = extract_available_model_ids(CloudProviderKind::Openai, &body);

        assert_eq!(
            ids,
            vec!["gpt-5.4-mini".to_string(), "gpt-5.4-nano".to_string()]
        );
    }

    #[test]
    fn extract_available_model_ids_parses_qwen_and_claude_data_shape() {
        let body: Value = serde_json::from_str(
            r#"{"data":[{"id":"qwen3.7-plus"},{"id":"qwen3.6-flash"},{"id":"qwen3.7-plus"}]}"#,
        )
        .unwrap();

        let qwen_ids = extract_available_model_ids(CloudProviderKind::Qwen, &body);
        assert_eq!(
            qwen_ids,
            vec!["qwen3.6-flash".to_string(), "qwen3.7-plus".to_string()]
        );

        let body: Value = serde_json::from_str(
            r#"{"data":[{"id":"claude-sonnet-5"},{"id":"claude-haiku-4-5"}]}"#,
        )
        .unwrap();
        let claude_ids = extract_available_model_ids(CloudProviderKind::Claude, &body);
        assert_eq!(
            claude_ids,
            vec![
                "claude-haiku-4-5".to_string(),
                "claude-sonnet-5".to_string()
            ]
        );
    }

    #[test]
    fn extract_available_model_ids_strips_gemini_models_prefix() {
        let body: Value = serde_json::from_str(
            r#"{"models":[{"name":"models/gemini-3.1-flash-lite"},{"name":"models/gemini-3.5-flash"}]}"#,
        )
        .unwrap();

        let ids = extract_available_model_ids(CloudProviderKind::Gemini, &body);

        assert_eq!(
            ids,
            vec![
                "gemini-3.1-flash-lite".to_string(),
                "gemini-3.5-flash".to_string()
            ]
        );
    }

    #[test]
    fn curated_cloud_catalog_covers_k3_brief_models() {
        let catalog = curated_cloud_model_catalog();
        let total_models: usize = catalog.iter().map(|provider| provider.models.len()).sum();

        assert_eq!(catalog.len(), 5);
        assert_eq!(total_models, 17);
        assert!(find_curated_cloud_model(CloudProviderKind::Openai, "gpt-5.4").is_some());
        assert!(
            find_curated_cloud_model(CloudProviderKind::Gemini, "gemini-3.1-pro-preview").is_some()
        );
        assert!(find_curated_cloud_model(CloudProviderKind::Qwen, "qwen3.5-flash").is_some());
        assert!(find_curated_cloud_model(CloudProviderKind::Claude, "claude-haiku-4-5").is_some());
    }

    #[test]
    fn apply_curated_available_models_overrides_provider_noise() {
        let mut result = CloudProviderKeyTestResult {
            provider_kind: CloudProviderKind::Openai,
            auth_status: CloudProviderAuthStatus::Passed,
            reachable: true,
            tested_endpoint_or_model: "GET /v1/models".to_string(),
            latency_ms: 10,
            usage_summary: None,
            sanitized_error_code: None,
            sanitized_error_message: None,
            key_fingerprint: "...emo".to_string(),
            available_model_ids: vec!["provider-extra-model".to_string()],
        };

        apply_curated_available_models(&mut result);

        assert_eq!(
            result.available_model_ids,
            vec![
                "gpt-5.4".to_string(),
                "gpt-5.4-mini".to_string(),
                "gpt-5.4-nano".to_string()
            ]
        );
    }
}
