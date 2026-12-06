//! Grader pilot overlay (test only) for PR #14052 / issue #12773: local Bedrock helper only,
//! no service request. The same file is compiled against the baseline and the candidate.

use super::*;
use serde_json::{json, Value};

fn tool(name: &str, schema: Value) -> Tool {
    Tool::new(
        name.to_string(),
        format!("{name} tool"),
        schema.as_object().unwrap().clone(),
    )
}

fn bedrock_schema(tool: &Tool) -> (Value, String) {
    let bedrock_tool = to_bedrock_tool(tool).expect("tool converts");
    let spec = bedrock_tool.as_tool_spec().expect("tool spec");
    let schema = spec.input_schema().unwrap().as_json().unwrap();
    let value = from_bedrock_json(schema).unwrap();
    println!(
        "PILOT_BEDROCK {} {} {:?}",
        tool.name,
        value,
        spec.description()
    );
    (value, spec.description().unwrap_or_default().to_string())
}

#[test]
fn pilot_bedrock_top_level_has_no_combinators() {
    let tools = [
        tool(
            "pages_create",
            json!({
                "type": "object",
                "properties": {"book_id": {"type": "integer"}, "chapter_id": {"type": "integer"}, "name": {"type": "string"}},
                "required": ["name"],
                "anyOf": [{"required": ["book_id"]}, {"required": ["chapter_id"]}]
            }),
        ),
        tool(
            "records",
            json!({
                "oneOf": [
                    {"properties": {"action": {"const": "create"}, "title": {"type": "string"}}, "required": ["action", "title"]},
                    {"properties": {"action": {"const": "delete"}, "id": {"type": "integer"}}, "required": ["action", "id"]}
                ]
            }),
        ),
        tool(
            "merge",
            json!({
                "type": "object",
                "properties": {"name": {"type": "string"}},
                "required": ["name"],
                "allOf": [{"properties": {"x": {"type": "string"}}, "required": ["x"]}]
            }),
        ),
    ];
    for tool in &tools {
        let (schema, _) = bedrock_schema(tool);
        for key in ["allOf", "anyOf", "oneOf"] {
            assert!(
                schema.get(key).is_none(),
                "{} sends {key}: {schema}",
                tool.name
            );
        }
        assert_eq!(schema["type"], "object");
    }
    let (pages, _) = bedrock_schema(&tools[0]);
    assert_eq!(pages["required"], json!(["name"]));
    for name in ["book_id", "chapter_id", "name"] {
        assert!(pages["properties"].get(name).is_some());
    }
    let (merge, _) = bedrock_schema(&tools[2]);
    assert_eq!(merge["required"], json!(["name", "x"]));
    assert!(to_bedrock_tool_config(&tools).is_ok());
}

#[test]
fn pilot_bedrock_plain_schema_is_unchanged() {
    let schema = json!({
        "type": "object",
        "properties": {"value": {"anyOf": [{"type": "string"}, {"type": "number"}]}},
        "required": ["value"]
    });
    let echo = tool("echo", schema.clone());
    let (sent, description) = bedrock_schema(&echo);
    assert_eq!(sent, schema);
    assert_eq!(description, "echo tool");
}
