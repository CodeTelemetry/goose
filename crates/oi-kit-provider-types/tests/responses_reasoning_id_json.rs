//! Test-only overlay for independent verification of aaif-goose/goose PR #13683
//! (issue #13647). Uses only public JSON behavior so the same file compiles on the
//! pre-fix merge-base and on the PR head.

use futures::StreamExt;
use oi_kit_provider_types::conversation::message::{
    InferenceMetadata, Message, MessageContentBlock,
};
use oi_kit_provider_types::formats::openai_responses::{
    reasoning_input_item, responses_api_to_message, responses_api_to_streaming_message,
    ResponsesApiResponse,
};
use serde_json::{json, Value};

const MODEL: &str = "gpt-5.6";

fn openai_inference() -> InferenceMetadata {
    InferenceMetadata {
        provider: "openai".to_string(),
        requested_model: MODEL.to_string(),
        resolved_model: None,
        provider_session_id: None,
    }
}

fn reasoning_output_item() -> Value {
    json!({
        "type": "reasoning",
        "id": "rs_abc",
        "summary": [{"type": "summary_text", "text": "thought"}],
        "encrypted_content": "enc-abc"
    })
}

/// Persist the message as JSON, reload it, and build the replayed input item.
fn persist_and_replay(message: &Message) -> (Value, Value) {
    let persisted = serde_json::to_value(message).expect("serialize message");
    let restored: Message = serde_json::from_value(persisted.clone()).expect("reload message");
    let thinking = restored.content[0]
        .as_thinking()
        .expect("thinking block after reload");
    let replayed = reasoning_input_item(&restored, thinking, MODEL).expect("replayed item");
    (persisted["content"][0].clone(), replayed)
}

#[test]
fn non_streaming_reasoning_id_survives_persist_and_replay() {
    let response: ResponsesApiResponse = serde_json::from_value(json!({
        "id": "resp_1",
        "object": "response",
        "status": "completed",
        "model": MODEL,
        "output": [reasoning_output_item()]
    }))
    .expect("decode response");
    let message = responses_api_to_message(&response)
        .expect("convert response")
        .with_inference(openai_inference());

    let (persisted_block, replayed) = persist_and_replay(&message);
    assert_eq!(persisted_block["type"], "thinking");
    assert_eq!(
        persisted_block["id"], "rs_abc",
        "persisted: {persisted_block}"
    );
    assert_eq!(replayed, reasoning_output_item());
}

#[tokio::test]
async fn streaming_reasoning_id_survives_persist_and_replay() {
    let item = reasoning_output_item();
    let lines = vec![format!(
        r#"data: {{"type":"response.completed","sequence_number":1,"response":{{"id":"resp_1","object":"response","status":"completed","model":"{MODEL}","output":[{item}]}}}}"#
    )];
    let stream = responses_api_to_streaming_message(tokio_stream::iter(lines.into_iter().map(Ok)));
    futures::pin_mut!(stream);
    let mut message = None;
    while let Some(next) = stream.next().await {
        if let (Some(m), _) = next.expect("stream item") {
            message = Some(m);
        }
    }
    let message = message
        .expect("streamed message")
        .with_inference(openai_inference());

    let (persisted_block, replayed) = persist_and_replay(&message);
    assert_eq!(
        persisted_block["id"], "rs_abc",
        "persisted: {persisted_block}"
    );
    assert_eq!(replayed, reasoning_output_item());
}

#[test]
fn legacy_reasoning_without_id_omits_field() {
    let legacy: Message = serde_json::from_value(
        serde_json::to_value(
            Message::assistant()
                .with_content(MessageContentBlock::thinking("thought", "enc-legacy"))
                .with_inference(openai_inference()),
        )
        .expect("serialize legacy"),
    )
    .expect("reload legacy");

    let (persisted_block, replayed) = persist_and_replay(&legacy);
    assert!(
        persisted_block.get("id").is_none(),
        "persisted: {persisted_block}"
    );
    assert_eq!(
        replayed,
        json!({
            "type": "reasoning",
            "summary": [{"type": "summary_text", "text": "thought"}],
            "encrypted_content": "enc-legacy"
        })
    );
}
