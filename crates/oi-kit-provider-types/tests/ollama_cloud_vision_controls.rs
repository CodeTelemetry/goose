use oi_kit_provider_types::conversation::message::Message;
use oi_kit_provider_types::formats::openai;
use oi_kit_provider_types::images::ImageFormat;
use oi_kit_provider_types::model::ModelConfig;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use serde_json::Value;
use test_case::test_case;

const SYNTHETIC_IMAGE: &str = "iVBORw0KGgo=";

fn tool_call_with_image_result() -> [Message; 2] {
    [
        Message::assistant().with_tool_request("a", Ok(CallToolRequestParams::new("read_image"))),
        Message::user().with_tool_response(
            "a",
            Ok(CallToolResult::success(vec![
                ContentBlock::text("result for a"),
                ContentBlock::image(SYNTHETIC_IMAGE, "image/png"),
            ])),
        ),
    ]
}

fn image_urls(payload: &Value) -> Vec<&str> {
    payload["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| message["content"].as_array())
        .flatten()
        .filter_map(|part| part["image_url"]["url"].as_str())
        .collect()
}

#[test_case("ollama_cloud", "inkling-2-small:cloud", Some(true); "tagged vision model")]
#[test_case("ollama_cloud", "inkling-2-small", Some(true); "untagged vision model")]
#[test_case("ollama_cloud", "gpt-oss:120b:cloud", Some(false); "tagged text-only model")]
#[test_case("ollama_cloud", "gpt-oss:120b-cloud", Some(false); "legacy tagged text-only model")]
#[test_case("ollama_cloud", "gpt-oss:120b", Some(false); "untagged text-only model")]
#[test_case("ollama", "inkling-2-small:cloud", Some(true); "local daemon proxying tagged vision model")]
fn ollama_cloud_vision_controls(provider: &str, model_name: &str, vision: Option<bool>) {
    let model = ModelConfig::new(model_name).with_canonical_vision_support(provider);
    let payload = openai::create_request_with_options(
        &model,
        "system",
        &tool_call_with_image_result(),
        &[],
        &ImageFormat::OpenAi,
        true,
        openai::OpenAiFormatOptions {
            supports_vision: model.supports_vision.unwrap_or_default(),
            ..Default::default()
        },
    )
    .unwrap();

    assert_eq!(payload["model"], model_name);
    let expected_images: Vec<String> = if vision == Some(true) {
        vec![format!("data:image/png;base64,{SYNTHETIC_IMAGE}")]
    } else {
        vec![]
    };
    assert_eq!(image_urls(&payload), expected_images, "serialized images");
    assert_eq!(model.supports_vision, vision, "catalog vision capability");
}
