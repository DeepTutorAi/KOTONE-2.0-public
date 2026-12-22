//! Shared parser for cloud/local chat-test Server-Sent Events (SSE) streams.
//! OpenAI-compatible providers use `data: {"choices":[{"delta":{"content":"..."}}]}`;
//! Claude Messages streams use `content_block_delta` events with `delta.text`.
//!
//! This performs REAL token-by-token streaming (not a simulated/fake typing effect):
//! `on_delta` is invoked once per incremental content fragment as the provider emits
//! it, mirroring how the underlying model actually generates text — the same
//! mechanism used by chat UIs and coding agents, as opposed to a single bounded
//! request/response.

use futures_util::StreamExt;
use reqwest::Response;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

const OUTPUT_LIMIT_MESSAGE: &str =
    "The reply was cut off because it reached the output length limit.";

/// Reads `response` as an OpenAI-compatible `chat/completions` SSE stream, invoking
/// `on_delta` with each non-empty content fragment as it arrives, and returns the
/// full accumulated text once the stream ends (`[DONE]` or connection close).
///
/// Malformed individual SSE lines are skipped rather than aborting the whole read,
/// since providers occasionally emit non-content control events (e.g. role-only
/// deltas) alongside content deltas. A reply cut off by the output limit
/// (`finish_reason: "length"`) or an error event is returned as an error.
pub async fn read_chat_completion_sse_stream(
    response: Response,
    cancel_token: Option<&CancellationToken>,
    on_delta: impl FnMut(&str) + Send,
) -> Result<String, String> {
    read_sse_reply(
        response,
        cancel_token,
        on_delta,
        ChatStreamFormat::ChatCompletions,
    )
    .await
}

/// Reads Anthropic Claude Messages API SSE streams, invoking `on_delta` for every
/// `content_block_delta` text fragment and returning the accumulated response. A reply
/// cut off by the output limit (`stop_reason: "max_tokens"`) or an error event is
/// returned as an error.
pub async fn read_claude_messages_sse_stream(
    response: Response,
    cancel_token: Option<&CancellationToken>,
    on_delta: impl FnMut(&str) + Send,
) -> Result<String, String> {
    read_sse_reply(
        response,
        cancel_token,
        on_delta,
        ChatStreamFormat::ClaudeMessages,
    )
    .await
}

async fn read_sse_reply(
    response: Response,
    cancel_token: Option<&CancellationToken>,
    mut on_delta: impl FnMut(&str) + Send,
    format: ChatStreamFormat,
) -> Result<String, String> {
    let mut stream = response.bytes_stream();
    let mut reply = ChatReplyStream::new(format);

    loop {
        let chunk_result = if let Some(token) = cancel_token {
            tokio::select! {
                _ = token.cancelled() => return Err("Chat stream cancelled".to_string()),
                chunk = stream.next() => chunk,
            }
        } else {
            stream.next().await
        };
        let Some(chunk_result) = chunk_result else {
            break;
        };

        let chunk = chunk_result.map_err(|e| {
            if e.is_timeout() {
                format.timeout_message().to_string()
            } else {
                format!("Stream read error: {e}")
            }
        })?;
        reply.push(&chunk, &mut on_delta)?;
    }

    reply.finish(&mut on_delta)
}

#[derive(Debug, Clone, Copy)]
enum ChatStreamFormat {
    ChatCompletions,
    ClaudeMessages,
}

impl ChatStreamFormat {
    fn timeout_message(self) -> &'static str {
        match self {
            Self::ChatCompletions => "Chat stream timed out — the model is taking longer than expected. Try again or check the runtime.",
            Self::ClaudeMessages => "Chat stream timed out — the model is taking longer than expected. Try again or check the provider.",
        }
    }

    /// The reply text in one SSE data payload, and the plain message when the payload
    /// ends the reply as a failure.
    fn read_payload(self, payload: &Value) -> (Option<&str>, Option<String>) {
        match self {
            Self::ChatCompletions => {
                if let Some(error) = payload.get("error") {
                    return (None, Some(provider_error_message(error)));
                }
                let choice = &payload["choices"][0];
                let cut_off = choice["finish_reason"].as_str() == Some("length");
                (
                    choice["delta"]["content"].as_str(),
                    cut_off.then(|| OUTPUT_LIMIT_MESSAGE.to_string()),
                )
            }
            Self::ClaudeMessages => match payload["type"].as_str() {
                Some("content_block_delta")
                    if payload["delta"]["type"].as_str() == Some("text_delta") =>
                {
                    (payload["delta"]["text"].as_str(), None)
                }
                Some("message_delta")
                    if payload["delta"]["stop_reason"].as_str() == Some("max_tokens") =>
                {
                    (None, Some(OUTPUT_LIMIT_MESSAGE.to_string()))
                }
                Some("error") => (None, Some(provider_error_message(&payload["error"]))),
                _ => (None, None),
            },
        }
    }
}

fn provider_error_message(error: &Value) -> String {
    let detail = error["message"]
        .as_str()
        .or_else(|| error.as_str())
        .map(str::trim)
        .filter(|detail| !detail.is_empty());
    match detail {
        Some(detail) => format!("The AI service reported an error: {detail}"),
        None => "The AI service reported an error without details.".to_string(),
    }
}

/// Builds one chat reply from SSE network chunks.
struct ChatReplyStream {
    decoder: SseEventDecoder,
    format: ChatStreamFormat,
    text: String,
}

impl ChatReplyStream {
    fn new(format: ChatStreamFormat) -> Self {
        Self {
            decoder: SseEventDecoder::default(),
            format,
            text: String::new(),
        }
    }

    fn push(&mut self, chunk: &[u8], on_delta: &mut impl FnMut(&str)) -> Result<(), String> {
        for data in self.decoder.push(chunk) {
            self.apply(&data, on_delta)?;
        }
        Ok(())
    }

    /// Ends the reply, including a final event that had no trailing blank line.
    fn finish(mut self, on_delta: &mut impl FnMut(&str)) -> Result<String, String> {
        for data in self.decoder.finish() {
            self.apply(&data, on_delta)?;
        }
        Ok(self.text)
    }

    fn apply(&mut self, data: &str, on_delta: &mut impl FnMut(&str)) -> Result<(), String> {
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(());
        }
        let Ok(payload) = serde_json::from_str::<Value>(data) else {
            return Ok(());
        };
        let (text, failure) = self.format.read_payload(&payload);
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            self.text.push_str(text);
            on_delta(text);
        }
        failure.map_or(Ok(()), Err)
    }
}

/// Splits an SSE byte stream into the `data` payload of each event. Lines are cut at
/// `\n` bytes, which never occur inside a multi-byte UTF-8 character, so a character
/// split across network chunks is decoded whole. A `\r` before the `\n` is dropped,
/// so CRLF and LF event separators both work.
#[derive(Debug, Default)]
struct SseEventDecoder {
    pending: Vec<u8>,
    data_lines: Vec<String>,
}

impl SseEventDecoder {
    fn push(&mut self, chunk: &[u8]) -> Vec<String> {
        self.pending.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some(newline) = self.pending.iter().position(|&byte| byte == b'\n') {
            let line = self.pending.drain(..=newline).collect::<Vec<_>>();
            self.read_line(&line[..newline], &mut events);
        }
        events
    }

    fn finish(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        let line = std::mem::take(&mut self.pending);
        if !line.is_empty() {
            self.read_line(&line, &mut events);
        }
        self.dispatch(&mut events);
        events
    }

    fn read_line(&mut self, line: &[u8], events: &mut Vec<String>) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            self.dispatch(events);
            return;
        }
        let line = String::from_utf8_lossy(line);
        if let Some(data) = line.trim().strip_prefix("data:") {
            self.data_lines.push(data.trim().to_string());
        }
    }

    fn dispatch(&mut self, events: &mut Vec<String>) {
        if !self.data_lines.is_empty() {
            events.push(self.data_lines.join("\n"));
            self.data_lines.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn accumulates_deltas_and_calls_callback_per_chunk() {
        let mut server = mockito::Server::new_async().await;
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo!\"}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let _mock = server
            .mock("GET", "/stream")
            .with_status(200)
            .with_body(body)
            .create_async()
            .await;

        let response = reqwest::get(format!("{}/stream", server.url()))
            .await
            .expect("request");

        let mut seen = Vec::new();
        let full_text = read_chat_completion_sse_stream(response, None, |delta| {
            seen.push(delta.to_string());
        })
        .await
        .expect("stream read");

        assert_eq!(full_text, "Hello!");
        assert_eq!(seen, vec!["Hel".to_string(), "lo!".to_string()]);
    }

    #[tokio::test]
    async fn ignores_malformed_lines_and_keeps_valid_deltas() {
        let mut server = mockito::Server::new_async().await;
        let body = concat!(
            "data: not-json\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let _mock = server
            .mock("GET", "/stream")
            .with_status(200)
            .with_body(body)
            .create_async()
            .await;

        let response = reqwest::get(format!("{}/stream", server.url()))
            .await
            .expect("request");

        let full_text = read_chat_completion_sse_stream(response, None, |_| {})
            .await
            .expect("stream read");

        assert_eq!(full_text, "ok");
    }

    #[tokio::test]
    async fn empty_stream_returns_empty_string() {
        let mut server = mockito::Server::new_async().await;
        let _mock = server
            .mock("GET", "/stream")
            .with_status(200)
            .with_body("data: [DONE]\n\n")
            .create_async()
            .await;

        let response = reqwest::get(format!("{}/stream", server.url()))
            .await
            .expect("request");

        let full_text = read_chat_completion_sse_stream(response, None, |_| {})
            .await
            .expect("stream read");

        assert_eq!(full_text, "");
    }

    #[tokio::test]
    async fn claude_messages_stream_accumulates_text_deltas() {
        let mut server = mockito::Server::new_async().await;
        let body = concat!(
            "event: message_start\n",
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Saw\"}}\n\n",
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"asdee\"}}\n\n",
            "event: message_stop\n",
            "data: {\"type\":\"message_stop\"}\n\n",
        );
        let _mock = server
            .mock("GET", "/stream")
            .with_status(200)
            .with_body(body)
            .create_async()
            .await;

        let response = reqwest::get(format!("{}/stream", server.url()))
            .await
            .expect("request");

        let mut seen = Vec::new();
        let full_text = read_claude_messages_sse_stream(response, None, |delta| {
            seen.push(delta.to_string());
        })
        .await
        .expect("stream read");

        assert_eq!(full_text, "Sawasdee");
        assert_eq!(seen, vec!["Saw".to_string(), "asdee".to_string()]);
    }

    fn feed(format: ChatStreamFormat, chunks: &[&[u8]]) -> (Result<String, String>, Vec<String>) {
        let mut reply = ChatReplyStream::new(format);
        let mut seen = Vec::new();
        let mut on_delta = |delta: &str| seen.push(delta.to_string());
        let mut result = Ok(());
        for chunk in chunks {
            result = reply.push(chunk, &mut on_delta);
            if result.is_err() {
                break;
            }
        }
        let result = result.and_then(|()| reply.finish(&mut on_delta));
        (result, seen)
    }

    #[test]
    fn thai_split_across_chunks_with_crlf_and_no_trailing_blank_line_decodes_whole() {
        let stream = "data: {\"choices\":[{\"delta\":{\"content\":\"สวัส\"}}]}\r\n\r\n\
                      data: {\"choices\":[{\"delta\":{\"content\":\"ดีครับ\"}}]}";
        let bytes = stream.as_bytes();
        // Cut inside the three-byte encoding of the first Thai letter of the second delta.
        let second_thai = stream.find("ดี").expect("second delta");
        let (first, rest) = bytes.split_at(second_thai + 1);
        let (middle, last) = rest.split_at(1);

        let (result, seen) = feed(ChatStreamFormat::ChatCompletions, &[first, middle, last]);

        assert_eq!(result, Ok("สวัสดีครับ".to_string()));
        assert_eq!(seen, vec!["สวัส".to_string(), "ดีครับ".to_string()]);
        assert!(seen.iter().all(|delta| !delta.contains('\u{FFFD}')));
    }

    #[test]
    fn reply_cut_off_by_the_output_limit_is_an_error() {
        let stream = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"ครึ่ง\"},\"finish_reason\":null}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\r\n\r\n",
            "data: [DONE]\r\n\r\n",
        );

        let (result, seen) = feed(ChatStreamFormat::ChatCompletions, &[stream.as_bytes()]);

        assert_eq!(result, Err(OUTPUT_LIMIT_MESSAGE.to_string()));
        assert_eq!(seen, vec!["ครึ่ง".to_string()]);
    }

    #[test]
    fn claude_max_tokens_and_error_events_are_errors() {
        let cut_off = concat!(
            "event: content_block_delta\n",
            "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\n",
            "event: message_delta\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"max_tokens\"}}\n\n",
        );
        let (result, _) = feed(ChatStreamFormat::ClaudeMessages, &[cut_off.as_bytes()]);
        assert_eq!(result, Err(OUTPUT_LIMIT_MESSAGE.to_string()));

        let overloaded = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}";
        let (result, _) = feed(ChatStreamFormat::ClaudeMessages, &[overloaded.as_bytes()]);
        assert_eq!(
            result,
            Err("The AI service reported an error: Overloaded".to_string())
        );
    }

    #[test]
    fn chat_completion_error_event_is_an_error() {
        let stream = "data: {\"error\":{\"message\":\"quota exceeded\"}}\n\n";

        let (result, seen) = feed(ChatStreamFormat::ChatCompletions, &[stream.as_bytes()]);

        assert_eq!(
            result,
            Err("The AI service reported an error: quota exceeded".to_string())
        );
        assert!(seen.is_empty());
    }

    #[test]
    fn normal_stop_reasons_are_success() {
        let stream = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"จบ\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );

        let (result, _) = feed(ChatStreamFormat::ChatCompletions, &[stream.as_bytes()]);

        assert_eq!(result, Ok("จบ".to_string()));
    }
}
