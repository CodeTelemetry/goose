//! Grader pilot overlay (independent verification of PR #13818, not upstream
//! code): covers the ACP fork path, which copies a session and then truncates
//! the copy, and the usage refresh after truncating from a message.

use anyhow::Result;
use goose::config::GooseMode;
use goose::conversation::message::{Message, MessageMetadata};
use goose::conversation::Conversation;
use goose::session::{Session, SessionManager, SessionType};
use oi_kit_providers::conversation::token_usage::Usage;
use tempfile::TempDir;

fn message_at(mut message: Message, created: i64) -> Message {
    message.created = created;
    message
}

fn superseded(mut message: Message) -> Message {
    message.metadata.agent_visible = false;
    message
}

fn compacted_conversation() -> Vec<Message> {
    vec![
        superseded(message_at(Message::user().with_text("first prompt"), 1_000)),
        superseded(message_at(
            Message::assistant().with_text("first reply"),
            1_100,
        )),
        superseded(message_at(
            Message::user()
                .with_text("second prompt")
                .with_id("kickoff-2"),
            2_000,
        )),
        superseded(message_at(
            Message::assistant().with_text("second reply"),
            2_100,
        )),
        message_at(
            Message::user()
                .with_text("summary of the conversation")
                .with_metadata(MessageMetadata::agent_only().with_compaction_summary()),
            3_000,
        ),
        message_at(
            Message::assistant()
                .with_text("Your context was compacted.")
                .with_metadata(MessageMetadata::agent_only()),
            3_000,
        ),
        message_at(
            Message::assistant().with_text("reply after compaction"),
            3_100,
        ),
    ]
}

fn agent_texts(session: &Session) -> Vec<String> {
    session
        .conversation
        .as_ref()
        .expect("session has a conversation")
        .agent_visible_messages()
        .iter()
        .map(|message| message.as_concat_text())
        .collect()
}

async fn seeded_session(sm: &SessionManager, dir: &TempDir) -> Result<String> {
    let session = sm
        .create_session(
            dir.path().to_path_buf(),
            "fork-source".to_string(),
            SessionType::Hidden,
            GooseMode::default(),
        )
        .await?;
    sm.replace_conversation(
        &session.id,
        &Conversation::new_unvalidated(compacted_conversation()),
    )
    .await?;
    Ok(session.id)
}

#[tokio::test]
async fn forking_before_a_compaction_restores_the_copy_and_leaves_the_source() -> Result<()> {
    let dir = TempDir::new()?;
    let sm = SessionManager::new(dir.path().to_path_buf());
    let source = seeded_session(&sm, &dir).await?;
    let before = agent_texts(&sm.get_session(&source, true).await?);
    assert_eq!(
        before,
        vec![
            "summary of the conversation",
            "Your context was compacted.",
            "reply after compaction"
        ]
    );

    // Same sequence as acp/server/fork_session.rs: copy, then truncate the copy.
    let fork = sm.copy_session(&source, "fork (copy)".to_string()).await?;
    sm.truncate_conversation(&fork.id, 3_000).await?;

    assert_eq!(
        agent_texts(&sm.get_session(&fork.id, true).await?),
        vec![
            "first prompt",
            "first reply",
            "second prompt",
            "second reply"
        ]
    );
    assert_eq!(agent_texts(&sm.get_session(&source, true).await?), before);
    Ok(())
}

#[tokio::test]
async fn forking_after_a_compaction_keeps_the_summary_hiding_its_messages() -> Result<()> {
    let dir = TempDir::new()?;
    let sm = SessionManager::new(dir.path().to_path_buf());
    let source = seeded_session(&sm, &dir).await?;

    let fork = sm.copy_session(&source, "fork (copy)".to_string()).await?;
    sm.truncate_conversation(&fork.id, 3_100).await?;

    assert_eq!(
        agent_texts(&sm.get_session(&fork.id, true).await?),
        vec!["summary of the conversation", "Your context was compacted."]
    );
    Ok(())
}

#[tokio::test]
async fn restoring_truncate_from_message_refreshes_the_cached_context_usage() -> Result<()> {
    let dir = TempDir::new()?;
    let sm = SessionManager::new(dir.path().to_path_buf());
    let id = seeded_session(&sm, &dir).await?;
    sm.update(&id)
        .usage(Usage::new(Some(1), None, Some(1)))
        .apply()
        .await?;

    sm.truncate_conversation_from_message(&id, "kickoff-2")
        .await?;

    let session = sm.get_session(&id, true).await?;
    assert_eq!(agent_texts(&session), vec!["first prompt", "first reply"]);
    let total = session.usage.total_tokens.unwrap_or(0);
    assert!(
        total > 1,
        "expected the restored conversation to be counted, got {total}"
    );
    Ok(())
}
