//! Test-only overlay from the Code Telemetry grader pilot for PR #14014.
//! Applied unchanged to the baseline (52b3d7164) and candidate (bbf16a32b).

use super::*;
use serde_json::json;
use std::collections::HashMap;

const ENC: &str = "reasoning.encrypted_content";

fn request(model: &str, params: Vec<(&str, Value)>) -> anyhow::Result<Value> {
    let mut config = ModelConfig::new(model);
    if !params.is_empty() {
        config.request_params = Some(
            params
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect::<HashMap<_, _>>(),
        );
    }
    create_responses_request(&config, "", &[], &[])
}

fn enc_count(include: &Value) -> usize {
    include
        .as_array()
        .map(|items| items.iter().filter(|item| *item == ENC).count())
        .unwrap_or(0)
}

#[test]
fn pilot_14014_preserves_configured_entries_in_order() {
    let configured = json!(["file_search_call.results", "message.output_text.logprobs"]);
    let payload = request("o3", vec![("include", configured)]).unwrap();
    assert_eq!(
        payload["include"],
        json!([
            "file_search_call.results",
            "message.output_text.logprobs",
            ENC
        ])
    );
}

#[test]
fn pilot_14014_no_duplicate_when_already_configured() {
    let configured = json!([ENC, "file_search_call.results"]);
    let payload = request("o3", vec![("include", configured)]).unwrap();
    assert_eq!(payload["include"], json!([ENC, "file_search_call.results"]));
    assert_eq!(enc_count(&payload["include"]), 1);
}

#[test]
fn pilot_14014_empty_configured_include_gets_encrypted_reasoning() {
    let payload = request("o3", vec![("include", json!([]))]).unwrap();
    assert_eq!(payload["include"], json!([ENC]));
}

#[test]
fn pilot_14014_store_true_with_configured_include_keeps_it() {
    let payload = request(
        "o3",
        vec![
            ("store", json!(true)),
            ("include", json!(["file_search_call.results"])),
        ],
    )
    .unwrap();
    assert_eq!(payload["store"], true);
    assert_eq!(payload["include"], json!(["file_search_call.results", ENC]));
}

#[test]
fn pilot_14014_reasoning_default_has_exactly_one() {
    for store in [false, true] {
        let payload = request("o3", vec![("store", json!(store))]).unwrap();
        assert_eq!(payload["include"], json!([ENC]), "store={store}");
    }
}

#[test]
fn pilot_14014_non_reasoning_control_is_untouched() {
    let payload = request("gpt-4o", vec![]).unwrap();
    assert!(payload.get("include").is_none());

    let configured = json!(["file_search_call.results"]);
    let payload = request("gpt-4o", vec![("include", configured.clone())]).unwrap();
    assert_eq!(payload["include"], configured);

    let payload = request("gpt-4o", vec![("include", json!("not-an-array"))]).unwrap();
    assert_eq!(payload["include"], json!("not-an-array"));
}

#[test]
fn pilot_14014_malformed_include_is_rejected_for_reasoning_model() {
    for malformed in [
        json!("file_search_call.results"),
        json!({"a": 1}),
        Value::Null,
    ] {
        let err = request("o3", vec![("include", malformed.clone())])
            .expect_err(&format!("malformed include {malformed} must be rejected"));
        assert!(
            err.to_string().contains("include must be an array"),
            "unexpected error: {err}"
        );
    }
}
