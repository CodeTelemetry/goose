//! Independent verification fixture for issue #10330 (grader pilot overlay,
//! not part of PR #14025). Assertions follow the maintainer's verification
//! plan on the issue and are measured at the provider boundary: what the model
//! receives in one request, system prompt included.

use anyhow::Result;
use serde_json::{json, Value};

use super::calculator_extension::ADD;
use super::dummy_api::ApiCall;
use super::pipeline::{test_pipeline, TestPipeline};

const NESTED_RULE: &str = "NESTED_RULE_X";

fn model_occurrences(call: &ApiCall, needle: &str) -> usize {
    serde_json::to_string(call.messages())
        .unwrap()
        .matches(needle)
        .count()
}

fn system_text(call: &ApiCall) -> String {
    let system: Vec<&Value> = call
        .messages()
        .iter()
        .filter(|message| message["role"] == "system" || message["role"] == "developer")
        .collect();
    serde_json::to_string(&system).unwrap()
}

fn last_call(api: &super::dummy_api::DummyApi) -> ApiCall {
    api.calls().pop().expect("provider request")
}

async fn visit_nested(pipeline: &TestPipeline, api: &super::dummy_api::DummyApi) -> Result<()> {
    let nested = pipeline.working_dir().join("nested");
    std::fs::create_dir_all(&nested)?;
    std::fs::write(nested.join("AGENTS.md"), NESTED_RULE)?;
    api.on("visit nested")
        .call(ADD, json!({ "value": 7, "path": "nested/n.rs" }));
    api.on("result: 7").reply("visited");
    pipeline.run(["visit nested"]).await?;
    assert_eq!(
        model_occurrences(&last_call(api), NESTED_RULE),
        1,
        "sanity: the request after the tool result carries the hint once"
    );
    Ok(())
}

async fn compact(pipeline: &TestPipeline, api: &super::dummy_api::DummyApi) -> Result<()> {
    api.on("Please summarize the conversation history")
        .reply("summary");
    pipeline.run(["/compact"]).await?;
    Ok(())
}

#[tokio::test]
async fn sibling_dirs_see_shared_ancestor_hint_once_and_system_prompt_is_stable() -> Result<()> {
    let (pipeline, api) = test_pipeline().await?;
    let pkg = pipeline.working_dir().join("pkg");
    std::fs::create_dir_all(pkg.join("alpha"))?;
    std::fs::create_dir_all(pkg.join("beta"))?;
    std::fs::write(pkg.join("AGENTS.md"), "ANCESTOR_RULE_X")?;
    std::fs::write(pkg.join("alpha/AGENTS.md"), "ALPHA_RULE_X")?;
    std::fs::write(pkg.join("beta/AGENTS.md"), "BETA_RULE_X")?;

    api.on("hello there").reply("hi");
    pipeline.run(["hello there"]).await?;
    let before = last_call(&api);

    api.on("touch both siblings").calls([
        (
            "c-alpha",
            ADD,
            json!({ "value": 100, "path": "pkg/alpha/a.rs" }),
        ),
        (
            "c-beta",
            ADD,
            json!({ "value": 200, "path": "pkg/beta/b.rs" }),
        ),
    ]);
    api.on("result: 300").reply("siblings done");
    let result = pipeline.run(["touch both siblings"]).await?;
    let after = last_call(&api);

    assert!(
        result
            .conversation()
            .messages()
            .iter()
            .filter(|message| message.as_concat_text().contains("ALPHA_RULE_X"))
            .all(|message| !message.is_user_visible() && message.is_agent_visible()),
        "hint text must stay agent-visible and user-hidden"
    );
    assert_eq!(model_occurrences(&after, "ALPHA_RULE_X"), 1);
    assert_eq!(model_occurrences(&after, "BETA_RULE_X"), 1);
    assert_eq!(
        system_text(&before),
        system_text(&after),
        "system prompt must stay byte-stable when hints load"
    );
    assert_eq!(
        model_occurrences(&after, "ANCESTOR_RULE_X"),
        1,
        "shared ancestor hint should reach the model once"
    );
    Ok(())
}

#[tokio::test]
async fn resumed_session_with_fresh_agent_does_not_duplicate_hint() -> Result<()> {
    let (pipeline, api) = test_pipeline().await?;
    visit_nested(&pipeline, &api).await?;

    let resumed = pipeline.reconstruct().await?;
    api.on("visit nested again")
        .call(ADD, json!({ "value": 1000, "path": "nested/n.rs" }));
    api.on("result: 1000").reply("revisited");
    api.on("result: 1007").reply("revisited");
    let result = resumed.run(["visit nested again"]).await?;

    assert_eq!(model_occurrences(&last_call(&api), NESTED_RULE), 1);
    assert!(result
        .conversation()
        .user_visible_messages()
        .iter()
        .all(|message| !message.as_concat_text().contains(NESTED_RULE)));
    Ok(())
}

#[tokio::test]
async fn compacted_active_hint_reaches_next_ordinary_call_once() -> Result<()> {
    let (pipeline, api) = test_pipeline().await?;
    visit_nested(&pipeline, &api).await?;
    compact(&pipeline, &api).await?;

    api.on("carry on elsewhere").reply("continuing");
    pipeline.run(["carry on elsewhere"]).await?;

    assert_eq!(
        model_occurrences(&last_call(&api), NESTED_RULE),
        1,
        "maintainer plan: after compaction removes the carrier, the first ordinary call sees the hint once"
    );
    Ok(())
}

#[tokio::test]
async fn compacted_active_hint_reaches_model_once_after_resume() -> Result<()> {
    let (pipeline, api) = test_pipeline().await?;
    visit_nested(&pipeline, &api).await?;
    compact(&pipeline, &api).await?;

    let resumed = pipeline.reconstruct().await?;
    api.on("resumed after compaction").reply("ok");
    resumed.run(["resumed after compaction"]).await?;

    assert_eq!(model_occurrences(&last_call(&api), NESTED_RULE), 1);
    Ok(())
}

#[tokio::test]
async fn retouching_directory_after_compaction_does_not_duplicate_hint() -> Result<()> {
    let (pipeline, api) = test_pipeline().await?;
    visit_nested(&pipeline, &api).await?;
    compact(&pipeline, &api).await?;

    api.on("visit nested after compaction")
        .call(ADD, json!({ "value": 30, "path": "nested/n.rs" }));
    api.on("result: 37").reply("revisited");
    pipeline.run(["visit nested after compaction"]).await?;

    assert_eq!(model_occurrences(&last_call(&api), NESTED_RULE), 1);
    Ok(())
}
