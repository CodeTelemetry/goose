// Test-only overlay for independent verification of goose PR #13888.
// Identical assertions are run against the baseline (c546eaa1c) and the
// candidate (6da5a70cc). Not part of the upstream change.
use futures::TryStreamExt;
use oi_kit_provider_types::conversation::message::{Message, MessageContentBlock};
use oi_kit_provider_types::formats::openai::response_to_streaming_message;
use rmcp::model::ErrorCode;
use serde_json::json;

async fn stream_tool_call(arguments: &str, finish_reason: &str) -> anyhow::Result<Message> {
    let tool_call = json!({
        "choices": [{
            "index": 0,
            "delta": {"tool_calls": [{
                "index": 0,
                "id": "call_1",
                "type": "function",
                "function": {"name": "shell", "arguments": arguments}
            }]},
            "finish_reason": null
        }]
    });
    let finish = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": finish_reason}]});
    let lines = [
        format!("data: {tool_call}"),
        format!("data: {finish}"),
        "data: [DONE]".into(),
    ];
    let stream = futures::stream::iter(lines.into_iter().map(Ok));
    let results: Vec<_> = response_to_streaming_message(stream).try_collect().await?;
    Ok(results
        .into_iter()
        .find_map(|(message, _)| message)
        .expect("expected a tool request message"))
}

fn tool_request(message: &Message) -> &oi_kit_provider_types::conversation::message::ToolRequest {
    let [MessageContentBlock::ToolRequest(request)] = message.content.as_slice() else {
        panic!("expected a single tool request, got {:?}", message.content);
    };
    request
}

#[tokio::test]
async fn valid_arguments_parse_without_error() -> anyhow::Result<()> {
    let message = stream_tool_call(r#"{"command": "echo hi"}"#, "tool_calls").await?;
    let request = tool_request(&message);
    let call = request
        .tool_call
        .as_ref()
        .expect("valid arguments must parse");
    assert_eq!(call.name, "shell");
    assert_eq!(
        call.arguments.as_ref().and_then(|a| a.get("command")),
        Some(&json!("echo hi"))
    );
    assert!(!message.metadata.output_token_limit_reached);
    Ok(())
}

#[tokio::test]
async fn incomplete_arguments_with_tool_calls_are_reported_as_malformed() -> anyhow::Result<()> {
    let arguments = r#"{"command": "echo hi""#;
    let message = stream_tool_call(arguments, "tool_calls").await?;
    let error = tool_request(&message)
        .tool_call
        .as_ref()
        .expect_err("incomplete arguments must not parse");
    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert!(!message.metadata.output_token_limit_reached);
    assert!(
        error.message.contains("malformed tool arguments"),
        "{}",
        error.message
    );
    assert!(
        !error.message.contains("output token limit"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains(arguments),
        "raw input must be kept as evidence: {}",
        error.message
    );
    Ok(())
}

#[tokio::test]
async fn long_malformed_arguments_keep_bounded_preview() -> anyhow::Result<()> {
    let body = "x".repeat(200);
    let arguments = format!(r#"{{"command": "{body}""#);
    let message = stream_tool_call(&arguments, "tool_calls").await?;
    let error = tool_request(&message)
        .tool_call
        .as_ref()
        .expect_err("incomplete arguments must not parse");
    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    let count = arguments.chars().count().to_string();
    assert!(error.message.contains(&count), "{}", error.message);
    assert!(error.message.contains(&"x".repeat(40)), "{}", error.message);
    assert!(!error.message.contains(&body), "{}", error.message);
    Ok(())
}

#[tokio::test]
async fn incomplete_arguments_with_length_report_token_limit() -> anyhow::Result<()> {
    let message = stream_tool_call(r#"{"command": "echo hi""#, "length").await?;
    let error = tool_request(&message)
        .tool_call
        .as_ref()
        .expect_err("incomplete arguments must not parse");
    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert!(message.metadata.output_token_limit_reached);
    assert!(
        error.message.contains("output token limit"),
        "{}",
        error.message
    );
    Ok(())
}
