use futures::StreamExt;
use oi_kit_provider_types::conversation::message::{Message, MessageContentBlock, ToolRequest};
use oi_kit_provider_types::formats::google::{
    format_messages, get_thought_signature, response_to_message, response_to_streaming_message,
};
use rmcp::model::{CallToolResult, ContentBlock, ErrorCode, ErrorData};
use serde_json::Value;

const SYNTHETIC: &str = "skip_thought_signature_validator";

const PARALLEL_RESPONSE: &str = r#"{"candidates":[{"content":{"role":"model","parts":[
  {"functionCall":{"id":"c1","name":"shell","args":{"cmd":"ls"}},"thoughtSignature":"sig_first"},
  {"functionCall":{"id":"c2","name":"read","args":{"path":"a"}}},
  {"functionCall":{"id":"c3","name":"read","args":{"path":"b"}}}
]}}]}"#;

const UNSIGNED_PARALLEL_RESPONSE: &str = r#"{"candidates":[{"content":{"role":"model","parts":[
  {"functionCall":{"id":"u1","name":"shell","args":{}}},
  {"functionCall":{"id":"u2","name":"read","args":{}}}
]}}]}"#;

const STREAM_SPLIT_CALLS: &str = concat!(
    r#"data: {"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"id":"s1","name":"one","args":{}},"thoughtSignature":"sig_stream"}]}}]}"#,
    "\n",
    r#"data: {"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"id":"s2","name":"two","args":{}}}]}}]}"#,
);

fn tool_requests(message: &Message) -> Vec<&ToolRequest> {
    message
        .content
        .iter()
        .filter_map(MessageContentBlock::as_tool_request)
        .collect()
}

fn signature_of(part: &Value) -> Option<&str> {
    part.get("thoughtSignature").and_then(Value::as_str)
}

#[test]
fn parallel_fixture_signs_first_call_only_and_no_function_response() {
    let model = response_to_message(serde_json::from_str(PARALLEL_RESPONSE).unwrap()).unwrap();
    let requests = tool_requests(&model);
    let signatures: Vec<_> = requests
        .iter()
        .map(|r| get_thought_signature(&r.metadata))
        .collect();
    assert_eq!(signatures, vec![Some("sig_first"), None, None]);

    let mut responses = Message::user();
    responses.add_tool_response_with_metadata(
        "c1",
        Ok(CallToolResult::success(vec![ContentBlock::text("ok")])),
        requests[0].metadata.as_ref(),
    );
    responses.add_tool_response_with_metadata(
        "c2",
        Err(ErrorData::new(ErrorCode::INTERNAL_ERROR, "boom", None)),
        requests[0].metadata.as_ref(),
    );
    responses.add_tool_response_with_metadata(
        "c3",
        Ok(CallToolResult::success(vec![ContentBlock::text("ok")])),
        requests[0].metadata.as_ref(),
    );

    let prompt = Message::user().with_text("inspect files");
    let request = format_messages(&[prompt, model.clone(), responses], false);

    let model_parts = request[1]["parts"].as_array().unwrap();
    let model_sigs: Vec<_> = model_parts.iter().map(signature_of).collect();
    assert_eq!(model_sigs, vec![Some("sig_first"), None, None]);

    let response_parts = request[2]["parts"].as_array().unwrap();
    assert_eq!(response_parts.len(), 3);
    for part in response_parts {
        assert!(part.get("functionResponse").is_some());
        assert_eq!(signature_of(part), None, "functionResponse part: {part}");
    }
}

#[test]
fn active_loop_synthetic_signature_stays_on_first_parallel_call() {
    let model =
        response_to_message(serde_json::from_str(UNSIGNED_PARALLEL_RESPONSE).unwrap()).unwrap();
    let prompt = Message::user().with_text("go");
    let request = format_messages(&[prompt, model], false);
    let sigs: Vec<_> = request[1]["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(signature_of)
        .collect();
    assert_eq!(sigs, vec![Some(SYNTHETIC), None]);
}

#[tokio::test]
async fn streaming_fixture_does_not_carry_signature_to_later_chunk_call() {
    let lines: Vec<anyhow::Result<String>> = STREAM_SPLIT_CALLS
        .lines()
        .map(|l| Ok(l.to_string()))
        .collect();
    let stream = Box::pin(futures::stream::iter(lines));
    let mut messages = std::pin::pin!(response_to_streaming_message(stream));

    let mut seen = Vec::new();
    while let Some(item) = messages.next().await {
        let (message, _) = item.unwrap();
        if let Some(message) = message {
            for request in tool_requests(&message) {
                seen.push((
                    request.id.clone(),
                    get_thought_signature(&request.metadata).map(str::to_string),
                ));
            }
        }
    }
    assert_eq!(
        seen,
        vec![
            ("s1".to_string(), Some("sig_stream".to_string())),
            ("s2".to_string(), None),
        ]
    );
}
