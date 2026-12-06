//! Grader pilot overlay (test only) for PR #14052 / issue #12773.
//! The same file is compiled against the baseline and the candidate revision.

use super::*;

const COMBINATORS: [&str; 3] = ["allOf", "anyOf", "oneOf"];

fn schema(value: Value) -> JsonObject {
    value
        .as_object()
        .expect("fixture schema is an object")
        .clone()
}

/// Tool fixtures sent through `format_tools`, with the original schema kept for comparison.
fn fixtures() -> Vec<(Tool, JsonObject)> {
    let schemas = [
        (
            "pages_create",
            "Create a page",
            json!({
                "type": "object",
                "properties": {
                    "book_id": {"type": "integer"},
                    "chapter_id": {"type": "integer"},
                    "name": {"type": "string"},
                    "html": {"type": "string"},
                    "markdown": {"type": "string"}
                },
                "required": ["name"],
                "anyOf": [{"required": ["book_id"]}, {"required": ["chapter_id"]}]
            }),
        ),
        (
            "records",
            "Create or delete a record",
            json!({
                "type": "object",
                "oneOf": [
                    {"type": "object", "properties": {"action": {"const": "create"}, "title": {"type": "string"}}, "required": ["action", "title"]},
                    {"type": "object", "properties": {"action": {"const": "delete"}, "id": {"type": "integer"}}, "required": ["action", "id"]}
                ]
            }),
        ),
        (
            "echo",
            "Echo a value",
            json!({
                "type": "object",
                "properties": {"value": {"anyOf": [{"type": "string"}, {"type": "number"}]}},
                "required": ["value"]
            }),
        ),
        (
            "lookup",
            "Look up a user",
            json!({
                "type": "object",
                "properties": {
                    "id": {"type": "string"},
                    "alias": {"$ref": "#/anyOf/0/properties/email"}
                },
                "$defs": {
                    "ByName": {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}
                },
                "anyOf": [
                    {"properties": {"email": {"type": "string", "format": "email"}}, "required": ["email"]},
                    {"$ref": "#/$defs/ByName"}
                ]
            }),
        ),
        (
            "merge",
            "Merge settings",
            json!({
                "type": "object",
                "properties": {
                    "name": {"type": "string"},
                    "mode": {"oneOf": [{"const": "fast"}, {"const": "safe"}]}
                },
                "required": ["name"],
                "additionalProperties": false,
                "allOf": [{"properties": {"x": {"type": "string", "minLength": 1}}, "required": ["x"]}]
            }),
        ),
    ];
    schemas
        .into_iter()
        .map(|(name, description, value)| {
            let original = schema(value);
            (Tool::new(name, description, original.clone()), original)
        })
        .collect()
}

fn payload() -> Vec<(Value, JsonObject)> {
    let fixtures = fixtures();
    let tools: Vec<Tool> = fixtures.iter().map(|(tool, _)| tool.clone()).collect();
    let specs = format_tools(&tools, &AnthropicFormatOptions::default());
    assert_eq!(specs.len(), fixtures.len());
    // The payload as it goes on the wire, parsed back.
    let wire: Value = serde_json::from_str(&serde_json::to_string(&specs).unwrap()).unwrap();
    wire.as_array()
        .unwrap()
        .iter()
        .cloned()
        .zip(fixtures.into_iter().map(|(_, original)| original))
        .collect()
}

fn spec_named(name: &str) -> Value {
    payload()
        .into_iter()
        .map(|(spec, _)| spec)
        .find(|spec| spec["name"] == name)
        .expect("tool in payload")
}

#[test]
fn pilot_payload_top_level_has_no_combinators() {
    for (spec, _) in payload() {
        let input_schema = spec["input_schema"].as_object().expect("input_schema");
        for key in COMBINATORS {
            assert!(
                !input_schema.contains_key(key),
                "tool {} still sends top level {key}: {}",
                spec["name"],
                spec["input_schema"]
            );
        }
    }
}

#[test]
fn pilot_payload_type_is_object() {
    for (spec, _) in payload() {
        assert_eq!(spec["input_schema"]["type"], "object", "{}", spec["name"]);
    }
}

#[test]
fn pilot_payload_root_properties_and_required_are_kept() {
    for (spec, original) in payload() {
        let input_schema = &spec["input_schema"];
        let properties = original.get("properties").and_then(Value::as_object);
        for (name, definition) in properties.into_iter().flatten() {
            let sent = &input_schema["properties"][name];
            let same_target = definition.get("$ref").is_some() && sent.get("$ref").is_some();
            assert!(
                sent == definition || same_target,
                "tool {} property {name} changed: {sent}",
                spec["name"]
            );
        }
        let required = original.get("required").and_then(Value::as_array);
        for name in required.into_iter().flatten() {
            let sent = input_schema["required"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            assert!(
                sent.contains(name),
                "tool {} lost required {name}",
                spec["name"]
            );
        }
    }
}

#[test]
fn pilot_payload_all_of_required_is_hoisted() {
    let spec = spec_named("merge");
    let required = spec["input_schema"]["required"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(required.contains(&json!("name")));
    assert!(
        required.contains(&json!("x")),
        "allOf required not kept: {spec}"
    );
    assert_eq!(
        spec["input_schema"]["properties"]["x"],
        json!({"type": "string", "minLength": 1})
    );
    assert_eq!(spec["input_schema"]["additionalProperties"], json!(false));
}

#[test]
fn pilot_payload_branch_properties_are_exposed() {
    let spec = spec_named("lookup");
    let properties = &spec["input_schema"]["properties"];
    for name in ["id", "email", "name"] {
        assert!(properties.get(name).is_some(), "{name} missing: {spec}");
    }
    let records = spec_named("records");
    for name in ["action", "title", "id"] {
        assert!(
            records["input_schema"]["properties"].get(name).is_some(),
            "{name} missing: {records}"
        );
    }
}

#[test]
fn pilot_payload_nested_combinators_are_unchanged() {
    let echo = spec_named("echo");
    let original = fixtures()
        .into_iter()
        .find(|(tool, _)| tool.name == "echo")
        .unwrap()
        .1;
    assert_eq!(echo["input_schema"], Value::Object(original));
    assert_eq!(echo["description"], "Echo a value");
    let merge = spec_named("merge");
    assert_eq!(
        merge["input_schema"]["properties"]["mode"],
        json!({"oneOf": [{"const": "fast"}, {"const": "safe"}]})
    );
}

fn local_refs(node: &Value, found: &mut Vec<String>) {
    match node {
        Value::Object(object) => {
            if let Some(reference) = object.get("$ref").and_then(Value::as_str) {
                found.push(reference.to_string());
            }
            object.values().for_each(|child| local_refs(child, found));
        }
        Value::Array(items) => items.iter().for_each(|item| local_refs(item, found)),
        _ => {}
    }
}

#[test]
fn pilot_payload_local_refs_resolve() {
    for (spec, _) in payload() {
        let input_schema = &spec["input_schema"];
        let mut refs = Vec::new();
        local_refs(input_schema, &mut refs);
        for reference in refs {
            let pointer = reference.strip_prefix('#').expect("local ref");
            assert!(
                input_schema.pointer(pointer).is_some(),
                "tool {} has dangling {reference}",
                spec["name"]
            );
        }
    }
}

#[test]
fn pilot_payload_dump() {
    for (spec, _) in payload() {
        println!("PILOT_PAYLOAD {}", serde_json::to_string(&spec).unwrap());
    }
}
