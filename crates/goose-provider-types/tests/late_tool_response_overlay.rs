//! Grader-pilot test-only overlay for aaif-goose/goose PR #13935 (issue #13934).
//!
//! Identical behavioural assertions run against the PR's parent (baseline)
//! and the PR head (candidate) through the public `fix_conversation` API:
//! a tool response stored after unrelated messages is moved next to its
//! request, unrelated messages keep their relative order, and an already
//! adjacent response is left unchanged.

use goose_provider_types::conversation::message::Message;
use goose_provider_types::conversation::{fix_conversation, Conversation};
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use rmcp::object;

fn request(id: &str) -> Message {
    Message::assistant().with_tool_request(
        id,
        Ok(CallToolRequestParams::new("shell").with_arguments(object!({}))),
    )
}

fn response(id: &str, text: &str) -> Message {
    Message::user().with_tool_response(
        id,
        Ok(CallToolResult::success(vec![ContentBlock::text(
            text.to_string(),
        )])),
    )
}

fn fix(messages: Vec<Message>) -> (Vec<Message>, Vec<String>) {
    let (fixed, issues) = fix_conversation(Conversation::new_unvalidated(messages));
    (fixed.messages().clone(), issues)
}

fn request_index(messages: &[Message], id: &str) -> usize {
    messages
        .iter()
        .position(|m| m.get_tool_request_ids().contains(id))
        .unwrap_or_else(|| panic!("tool request {id} was dropped: {messages:#?}"))
}

fn assert_adjacent(messages: &[Message], id: &str) {
    let idx = request_index(messages, id);
    let next = messages
        .get(idx + 1)
        .unwrap_or_else(|| panic!("no message after request {id}: {messages:#?}"));
    assert!(
        next.get_tool_response_ids().contains(id),
        "response {id} is not directly after its request: {messages:#?}"
    );
}

/// Position of each marker text in the flattened conversation text.
fn assert_text_order(messages: &[Message], markers: &[&str]) {
    let all: String = messages
        .iter()
        .map(|m| m.as_concat_text())
        .collect::<Vec<_>>()
        .join("\n");
    let positions: Vec<usize> = markers
        .iter()
        .map(|t| {
            all.find(t)
                .unwrap_or_else(|| panic!("text {t:?} missing from {all:?}"))
        })
        .collect();
    assert!(
        positions.windows(2).all(|w| w[0] < w[1]),
        "unrelated messages reordered: markers {markers:?} at {positions:?} in {all:?}"
    );
}

#[test]
fn overlay_late_response_moved() {
    let messages = vec![
        Message::user().with_text("m-start"),
        request("call_1"),
        Message::user().with_text("m-summary"),
        Message::assistant().with_text("m-continuing"),
        response("call_1", "done"),
        Message::user().with_text("m-next"),
    ];

    let (fixed, _issues) = fix(messages);

    assert_adjacent(&fixed, "call_1");
    assert_text_order(&fixed, &["m-start", "m-summary", "m-continuing", "m-next"]);
}

#[test]
fn overlay_unrelated_order_kept() {
    let messages = vec![
        Message::user().with_text("m-start"),
        request("call_a"),
        Message::user().with_text("m-summary"),
        request("call_b"),
        response("call_b", "b-result"),
        Message::assistant().with_text("m-continuing"),
        response("call_a", "a-result"),
        Message::user().with_text("m-next"),
    ];

    let (fixed, _issues) = fix(messages);

    assert_adjacent(&fixed, "call_a");
    assert_adjacent(&fixed, "call_b");
    assert!(request_index(&fixed, "call_a") < request_index(&fixed, "call_b"));
    assert_text_order(&fixed, &["m-start", "m-summary", "m-continuing", "m-next"]);
}

#[test]
fn overlay_adjacent_unchanged() {
    let messages = vec![
        Message::user().with_text("m-start"),
        request("call_1"),
        response("call_1", "done"),
        Message::assistant().with_text("m-continuing"),
        Message::user().with_text("m-next"),
    ];

    let (fixed, issues) = fix(messages.clone());

    assert!(issues.is_empty(), "unexpected issues: {issues:?}");
    assert_eq!(fixed, messages);
}
