//! Grader pilot overlay (test-only): drives `InferenceRunner` end to end with a
//! recording provider and asserts the model config, system prompt, tools and
//! message prefix that reach `Provider::stream` on an in-band compaction turn
//! versus a normal turn (aaif-goose/goose#13912, PR #14026). The same file runs
//! unchanged on the PR's parent commit and on the PR head.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use oi_kit_agent::inference::{
    InferenceEffect, InferenceRequestPreparer, InferenceRunner, PreparedInferenceRequest,
};
use oi_kit_agent::machine::MachineSession;
use oi_kit_agent::operation::{Emitter, Inference, InferenceInput, MachineEffect};
use oi_kit_provider_types::base::{MessageStream, Provider};
use oi_kit_provider_types::conversation::message::{Message, MessageMetadata};
use oi_kit_provider_types::conversation::token_usage::ProviderUsage;
use oi_kit_provider_types::conversation::Conversation;
use oi_kit_provider_types::errors::ProviderError;
use oi_kit_provider_types::model::ModelConfig;
use oi_kit_provider_types::thinking::ThinkingEffort;
use rmcp::model::{CallToolRequestParams, CallToolResult, Tool};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

struct Session {
    conversation: Conversation,
    effort: Option<ThinkingEffort>,
}

impl MachineSession for Session {
    fn id(&self) -> &str {
        "compaction-config-test"
    }

    fn conversation(&self) -> Option<&Conversation> {
        Some(&self.conversation)
    }

    fn thinking_effort(&self) -> Option<ThinkingEffort> {
        self.effort
    }
}

enum Effect {
    Message(Box<Message>),
    Usage,
}

impl From<Message> for Effect {
    fn from(message: Message) -> Self {
        Self::Message(Box::new(message))
    }
}

impl MachineEffect for Effect {
    fn ensure_message_ids(&mut self) {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
        if let Self::Message(message) = self {
            message.id.get_or_insert_with(|| {
                format!("test-message-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed))
            });
        }
    }
}

impl InferenceEffect for Effect {
    fn record_usage(_usage: ProviderUsage) -> Self {
        Self::Usage
    }
}

struct Captured {
    model_config: Value,
    thinking_effort: Option<ThinkingEffort>,
    max_tokens: Option<i32>,
    system: String,
    messages: Vec<Value>,
    tools: Vec<Value>,
}

struct RecordingProvider {
    name: &'static str,
    calls: Mutex<Vec<Captured>>,
}

#[async_trait]
impl Provider for RecordingProvider {
    fn get_name(&self) -> &str {
        self.name
    }

    async fn stream(
        &self,
        model_config: &ModelConfig,
        system: &str,
        messages: &[Message],
        tools: &[Tool],
    ) -> Result<MessageStream, ProviderError> {
        self.calls.lock().unwrap().push(Captured {
            model_config: serde_json::to_value(model_config).unwrap(),
            thinking_effort: model_config.thinking_effort(),
            max_tokens: model_config.max_tokens,
            system: system.to_string(),
            messages: messages
                .iter()
                .map(|m| serde_json::to_value(&m.content).unwrap())
                .collect(),
            tools: tools
                .iter()
                .map(|t| serde_json::to_value(t).unwrap())
                .collect(),
        });
        let reply = Message::assistant().with_text("summary");
        Ok(Box::pin(futures::stream::iter([Ok::<_, ProviderError>((
            Some(reply),
            None,
        ))])))
    }
}

struct FixedPreparer;

#[async_trait]
impl InferenceRequestPreparer<Session> for FixedPreparer {
    async fn prepare(
        &self,
        _session: &Session,
        _conversation: &Conversation,
        _input: InferenceInput,
    ) -> Result<PreparedInferenceRequest> {
        Ok(PreparedInferenceRequest {
            system_prompt: "stable system prompt".to_string(),
            tools: vec![Tool::new(
                "shell",
                "run a command",
                Arc::new(serde_json::Map::new()),
            )],
            additional_messages: Vec::new(),
        })
    }
}

fn live_prefix() -> Vec<Message> {
    vec![
        Message::user().with_text("refactor the parser"),
        Message::assistant().with_tool_request("call-1", Ok(CallToolRequestParams::new("shell"))),
        Message::user().with_tool_response("call-1", Ok(CallToolResult::success(Vec::new()))),
    ]
}

/// The in-band compaction request as `CompactionOperation` appends it.
fn compaction_request() -> Message {
    let mut request = Message::user()
        .with_text("Summarize the conversation so far.")
        .with_metadata(MessageMetadata::agent_only());
    request.metadata.hide_response = true;
    request
        .metadata
        .set_operation_note("compaction", "request", Value::Bool(true));
    request
        .metadata
        .set_operation_note("compaction", "manual", Value::Bool(false));
    request
}

async fn infer_once(
    provider_name: &'static str,
    model_config: ModelConfig,
    effort: Option<ThinkingEffort>,
    compaction: bool,
) -> Result<Captured> {
    let provider = Arc::new(RecordingProvider {
        name: provider_name,
        calls: Mutex::new(Vec::new()),
    });
    let runner: InferenceRunner<'_, Session, Effect> =
        InferenceRunner::new(provider.clone(), model_config)
            .with_request_preparer(Arc::new(FixedPreparer));
    let mut messages = live_prefix();
    if compaction {
        messages.push(compaction_request());
    }
    let session = Session {
        conversation: Conversation::new_unvalidated(messages),
        effort,
    };
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let emit = Emitter::new(tx, CancellationToken::new());
    let conversation = session.conversation.clone();
    Inference::<Session, Effect>::infer(
        &runner,
        &session,
        &conversation,
        InferenceInput::default(),
        &emit,
    )
    .await?;
    let mut calls = provider.calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "exactly one provider request per turn");
    Ok(calls.pop().unwrap())
}

fn native_reasoning_params() -> HashMap<String, Value> {
    HashMap::from([
        ("reasoning".to_string(), json!({"effort": "high"})),
        ("reasoning_effort".to_string(), json!("high")),
    ])
}

#[tokio::test]
async fn gp_compaction_turn_disables_thinking_and_caps_output() -> Result<()> {
    let captured = infer_once(
        "ollama",
        ModelConfig::new("qwen3.8-distill"),
        Some(ThinkingEffort::High),
        true,
    )
    .await?;
    assert_eq!(captured.thinking_effort, Some(ThinkingEffort::Off));
    assert_eq!(captured.max_tokens, Some(2048));
    Ok(())
}

#[tokio::test]
async fn gp_compaction_turn_keeps_lower_user_cap() -> Result<()> {
    let lower = infer_once(
        "openai",
        ModelConfig::new("m").with_max_tokens(Some(256)),
        None,
        true,
    )
    .await?;
    assert_eq!(lower.max_tokens, Some(256));

    let higher = infer_once(
        "openai",
        ModelConfig::new("m").with_max_tokens(Some(6000)),
        None,
        true,
    )
    .await?;
    assert_eq!(higher.max_tokens, Some(2048));
    Ok(())
}

#[tokio::test]
async fn gp_compaction_turn_drops_native_reasoning_overrides() -> Result<()> {
    let config = ModelConfig::new("gpt-5.2").with_merged_request_params(native_reasoning_params());
    let captured = infer_once("openai", config, None, true).await?;
    assert_eq!(
        captured.model_config["request_params"].get("reasoning"),
        None
    );
    assert_eq!(
        captured.model_config["request_params"].get("reasoning_effort"),
        None
    );
    assert_eq!(captured.thinking_effort, Some(ThinkingEffort::Off));
    Ok(())
}

#[tokio::test]
async fn gp_normal_turn_keeps_session_settings_unchanged() -> Result<()> {
    let config = ModelConfig::new("gpt-5.2")
        .with_max_tokens(Some(6000))
        .with_merged_request_params(native_reasoning_params());
    let expected = serde_json::to_value(config.clone().with_thinking_effort(ThinkingEffort::High))?;
    let captured = infer_once("openai", config, Some(ThinkingEffort::High), false).await?;
    assert_eq!(captured.model_config, expected);
    assert_eq!(captured.thinking_effort, Some(ThinkingEffort::High));
    assert_eq!(captured.max_tokens, Some(6000));
    assert_eq!(
        captured.model_config["request_params"]["reasoning_effort"],
        json!("high")
    );
    Ok(())
}

#[tokio::test]
async fn gp_compaction_turn_keeps_cache_stable_prefix() -> Result<()> {
    let normal = infer_once("openai", ModelConfig::new("m"), None, false).await?;
    let compaction = infer_once("openai", ModelConfig::new("m"), None, true).await?;

    assert_eq!(compaction.system, normal.system);
    assert_eq!(compaction.tools, normal.tools);
    assert!(
        !compaction.tools.is_empty(),
        "tools stay on the compaction turn"
    );
    // Every message of the normal request is replayed byte-identically and the
    // compaction request is appended as one trailing message.
    let shared = normal.messages.len();
    assert_eq!(compaction.messages.len(), shared + 1);
    assert_eq!(compaction.messages[..shared], normal.messages[..]);
    assert_eq!(
        compaction.messages[shared][0]["text"],
        json!("Summarize the conversation so far.")
    );
    Ok(())
}

#[tokio::test]
async fn gp_anthropic_compaction_keeps_session_effort_and_caps_output() -> Result<()> {
    let captured = infer_once(
        "anthropic",
        ModelConfig::new("claude-opus-5-5"),
        Some(ThinkingEffort::High),
        true,
    )
    .await?;
    assert_eq!(captured.thinking_effort, Some(ThinkingEffort::High));
    assert_eq!(captured.max_tokens, Some(2048));
    Ok(())
}
