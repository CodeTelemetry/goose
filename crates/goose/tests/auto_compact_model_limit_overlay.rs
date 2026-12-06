//! Grader pilot test-only overlay for goose PR #12968 / issue #12933.
//! Not part of the upstream PR. Uses only APIs present on both the baseline
//! (71dd9a9aa) and the candidate (2e215146b): the per-model limit is supplied
//! as serialized model configuration (as a declarative provider would), so
//! the baseline compiles and silently ignores the field.
use anyhow::Result;
use async_trait::async_trait;
use futures::StreamExt;
use goose::agents::{SessionConfig, StateMachineServices, StateMachineServicesConfig};
use goose::config::GooseMode;
use goose::context_mgmt::capped_compaction_threshold;
use goose::conversation::message::Message;
use goose::conversation::Conversation;
use goose::providers::base::{stream_from_single_message, MessageStream, Provider};
use goose::session::SessionType;
use goose_providers::conversation::token_usage::{ProviderUsage, Usage};
use goose_providers::errors::ProviderError;
use goose_providers::model::ModelConfig;
use rmcp::model::Tool;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

static ROOT: OnceLock<tempfile::TempDir> = OnceLock::new();

fn root() -> &'static str {
    ROOT.get_or_init(|| tempfile::tempdir().unwrap())
        .path()
        .to_str()
        .unwrap()
}

#[derive(Default)]
struct CompactionProvider {
    compacted: AtomicBool,
}

#[async_trait]
impl Provider for CompactionProvider {
    fn get_name(&self) -> &str {
        "compaction-overlay"
    }

    async fn get_context_limit(&self, model: &str, override_limit: Option<usize>) -> usize {
        override_limit.unwrap_or_else(|| model.parse().unwrap())
    }

    async fn stream(
        &self,
        model_config: &ModelConfig,
        _system: &str,
        messages: &[Message],
        _tools: &[Tool],
    ) -> Result<MessageStream, ProviderError> {
        let is_compaction = messages.iter().any(|message| {
            message
                .as_concat_text()
                .to_lowercase()
                .contains("summarize")
        });
        if is_compaction {
            self.compacted.store(true, Ordering::SeqCst);
        }
        Ok(stream_from_single_message(
            Message::assistant().with_text(if is_compaction {
                "summary"
            } else {
                "continued"
            }),
            ProviderUsage::new(
                model_config.model_name.clone(),
                Usage::new(Some(100), Some(10), Some(110)),
            ),
        ))
    }
}

fn model(context: usize, declared_limit: Option<usize>) -> ModelConfig {
    let mut value = serde_json::json!({
        "model_name": context.to_string(),
        "toolshim": false,
    });
    if let Some(limit) = declared_limit {
        value["auto_compact_token_limit"] = serde_json::json!(limit);
    }
    serde_json::from_value(value).unwrap()
}

/// Runs one agent reply with `tokens` of recorded usage and reports whether
/// the fake provider was asked to compact.
async fn compacts(model_config: ModelConfig, tokens: i32) -> Result<bool> {
    let services = StateMachineServices::with_config(StateMachineServicesConfig::cli());
    let session = services
        .session_manager
        .create_session(
            std::path::PathBuf::from(root()),
            "overlay".to_string(),
            SessionType::Hidden,
            GooseMode::default(),
        )
        .await?;
    let provider = Arc::new(CompactionProvider::default());
    services
        .update_provider(provider.clone(), model_config, &session.id)
        .await?;
    services
        .session_manager
        .replace_conversation(
            &session.id,
            &Conversation::new_unvalidated([
                Message::user().with_text("previous work"),
                Message::assistant().with_text("previous response"),
            ]),
        )
        .await?;
    services
        .session_manager
        .update(&session.id)
        .usage(Usage::new(Some(tokens), Some(0), Some(tokens)))
        .apply()
        .await?;
    let stream = services
        .reply(
            Message::user().with_text("continue"),
            SessionConfig {
                id: session.id.clone(),
                schedule_id: None,
                max_turns: Some(2),
            },
            None,
        )
        .await?;
    tokio::pin!(stream);
    while let Some(event) = stream.next().await {
        event?;
    }
    Ok(provider.compacted.load(Ordering::SeqCst))
}

fn env(threshold: &'static str, global_limit: Option<&'static str>) -> env_lock::EnvGuard<'static> {
    env_lock::lock_env([
        ("GOOSE_PATH_ROOT", Some(root())),
        ("GOOSE_DISABLE_KEYRING", Some("1")),
        ("GOOSE_AUTO_COMPACT_THRESHOLD", Some(threshold)),
        ("GOOSE_AUTO_COMPACT_TOKEN_LIMIT", global_limit),
        ("GOOSE_CONTEXT_LIMIT", None),
        ("GOOSE_TOOL_PAIR_SUMMARIZATION", Some("false")),
        ("GOOSE_DISABLE_SESSION_NAMING", Some("true")),
    ])
}

#[tokio::test]
async fn overlay_global_limit_fallback_without_declared_limit() -> Result<()> {
    let _env = env("0.8", None);
    assert!(!compacts(model(1_000_000, None), 224_999).await?);
    assert!(compacts(model(1_000_000, None), 225_001).await?);
    Ok(())
}

#[tokio::test]
async fn overlay_declared_limit_replaces_default_global_limit() -> Result<()> {
    let _env = env("0.8", None);
    assert!(
        !compacts(model(1_000_000, Some(800_000)), 500_000).await?,
        "declared 800k limit must not compact at 500k tokens"
    );
    assert!(compacts(model(1_000_000, Some(800_000)), 800_001).await?);
    Ok(())
}

#[tokio::test]
async fn overlay_declared_limit_takes_precedence_over_env_limit() -> Result<()> {
    let _env = env("0.8", Some("400000"));
    assert!(
        compacts(model(1_000_000, None), 500_000).await?,
        "control: env 400k limit compacts a plain model at 500k tokens"
    );
    assert!(
        !compacts(model(1_000_000, Some(800_000)), 500_000).await?,
        "declared 800k limit must win over env GOOSE_AUTO_COMPACT_TOKEN_LIMIT=400000"
    );
    assert!(compacts(model(1_000_000, Some(300_000)), 300_001).await?);
    Ok(())
}

#[tokio::test]
async fn overlay_declared_limit_above_window_clamps_to_percentage() -> Result<()> {
    let _env = env("0.8", None);
    assert!(
        !compacts(model(1_000_000, Some(2_000_000)), 799_999).await?,
        "declared limit above the window falls back to 80% of the window"
    );
    assert!(compacts(model(1_000_000, Some(2_000_000)), 800_001).await?);
    Ok(())
}

#[tokio::test]
async fn overlay_disabled_threshold_ignores_declared_limit() -> Result<()> {
    for disabled in ["0.0", "1.0"] {
        let _env = env(disabled, None);
        assert!(!compacts(model(1_000_000, Some(100_000)), 900_000).await?);
    }
    Ok(())
}

#[test]
fn overlay_zero_context_window_keeps_threshold() {
    assert_eq!(capped_compaction_threshold(0.8, 100_000, 0), 0.8);
    assert_eq!(capped_compaction_threshold(0.0, 100_000, 0), 0.0);
}
