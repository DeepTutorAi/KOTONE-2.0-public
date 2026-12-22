use crate::translator::client::TranslationClient;
use mockito::Server;
use serde_json::json;

#[tokio::test]
async fn test_translate_text_reads_translation_from_full_structured_reply() {
    let mut server = Server::new_async().await;
    let url = server.url();
    let chat_url = format!("{}/v1/chat/completions", url);

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .match_body(mockito::Matcher::PartialJson(json!({
            "chat_template_kwargs": {
                "enable_thinking": false
            }
        })))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            json!({
                "choices": [
                    {
                        "message": {
                            "content": "{\"source_language\":\"ja\",\"target_language\":\"th\",\"speaker\":null,\"translation\":\"สวัสดี\",\"confidence\":0.95,\"preserved_terms\":[],\"warnings\":[]}"
                        }
                    }
                ]
            })
            .to_string(),
        )
        .create_async()
        .await;

    let client = TranslationClient::new(
        chat_url,
        "gemma-4-E2B-it-Q4_K_M".to_string(),
        "test-token".to_string(),
    );
    let text = client.translate_text("こんにちは", None).await.unwrap();

    assert_eq!(text, "สวัสดี");
    mock.assert_async().await;
}

#[tokio::test]
async fn test_translate_text_simple_wrapper() {
    let mut server = Server::new_async().await;
    let url = server.url();

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .match_body(mockito::Matcher::PartialJson(json!({
            "chat_template_kwargs": {
                "enable_thinking": false
            }
        })))
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            json!({
                "choices": [
                    {
                        "message": {
                            "content": "{\"translation\":\"สวัสดี\"}"
                        }
                    }
                ]
            })
            .to_string(),
        )
        .create_async()
        .await;

    let client = TranslationClient::new(
        format!("{}/v1/chat/completions", url),
        "test".to_string(),
        "test-token".to_string(),
    );
    let text = client.translate_text("こんにちは", None).await.unwrap();
    assert_eq!(text, "สวัสดี");
    mock.assert_async().await;
}

#[tokio::test]
async fn test_send_chat_test_message_returns_raw_reply() {
    let mut server = Server::new_async().await;
    let url = server.url();

    let mock = server
        .mock("POST", "/v1/chat/completions")
        .match_body(mockito::Matcher::PartialJson(json!({
            "chat_template_kwargs": {
                "enable_thinking": false
            }
        })))
        .with_status(200)
        .with_body(concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hello! \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"I'm ready.\"}}]}\n\n",
            "data: [DONE]\n\n",
        ))
        .create_async()
        .await;

    let client = TranslationClient::new(
        format!("{}/v1/chat/completions", url),
        "gemma-4-E2B-it-Q4_K_M".to_string(),
        "test-token".to_string(),
    );
    let reply = client
        .send_chat_test_message("hi", None, |_| {})
        .await
        .expect("chat test should succeed");

    assert_eq!(reply, "Hello! I'm ready.");
    mock.assert_async().await;
}

#[tokio::test]
async fn test_send_chat_test_message_streams_deltas_to_callback() {
    let mut server = Server::new_async().await;
    let url = server.url();

    let _mock = server
        .mock("POST", "/v1/chat/completions")
        .match_body(mockito::Matcher::PartialJson(json!({
            "chat_template_kwargs": {
                "enable_thinking": false
            }
        })))
        .with_status(200)
        .with_body(concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo!\"}}]}\n\n",
            "data: [DONE]\n\n",
        ))
        .create_async()
        .await;

    let client = TranslationClient::new(
        format!("{}/v1/chat/completions", url),
        "test".to_string(),
        "test-token".to_string(),
    );
    let mut seen = Vec::new();
    let reply = client
        .send_chat_test_message("hi", None, |delta| seen.push(delta.to_string()))
        .await
        .expect("chat test should succeed");

    assert_eq!(reply, "Hello!");
    assert_eq!(seen, vec!["Hel".to_string(), "lo!".to_string()]);
}

#[tokio::test]
async fn test_send_chat_test_message_rejects_empty_content() {
    let mut server = Server::new_async().await;
    let url = server.url();

    let _mock = server
        .mock("POST", "/v1/chat/completions")
        .with_status(200)
        .with_body("data: [DONE]\n\n")
        .create_async()
        .await;

    let client = TranslationClient::new(
        format!("{}/v1/chat/completions", url),
        "test".to_string(),
        "test-token".to_string(),
    );
    let result = client.send_chat_test_message("hi", None, |_| {}).await;

    assert!(result.is_err());
}
