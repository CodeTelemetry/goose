// Test-only overlay for the Code Telemetry Grader pilot verifying PR #13920.
// Applied identically to the baseline and the candidate.
use super::*;
use crate::model::CompactionModel;
use crate::templates::Templates;
use async_trait::async_trait;
use oi_kit_provider_types::conversation::token_usage::Usage;
use rmcp::model::{CallToolRequestParams, CallToolResult, ContentBlock};
use std::collections::BTreeSet;
use std::sync::Mutex;

const PERCENTS: [u32; 4] = [10, 20, 50, 100];

fn response(id: &str, text: &str) -> Message {
    Message::user().with_tool_response(
        id,
        Ok(CallToolResult::success(vec![ContentBlock::text(text)])),
    )
}

fn request(id: &str) -> Message {
    Message::assistant()
        .with_text(format!("calling {id}"))
        .with_tool_request(id, Ok(CallToolRequestParams::new("shell")))
}

fn only_responses(n: usize) -> Vec<Message> {
    (0..n)
        .map(|i| response(&format!("tool_{i}"), "out"))
        .collect()
}

fn num_to_remove(n: usize, percent: u32) -> usize {
    ((n * percent as usize) / 100).max(1)
}

/// Positions (among tool responses) that were removed by the filter.
fn removed_positions(messages: &[Message], percent: u32) -> BTreeSet<usize> {
    let kept = filter_tool_responses(messages, percent);
    messages
        .iter()
        .filter(|m| has_tool_response(m))
        .enumerate()
        .filter(|(_, m)| !kept.iter().any(|k| std::ptr::eq(*k, *m)))
        .map(|(pos, _)| pos)
        .collect()
}

/// Middle-outward order stated by the PR: middle, middle-1, middle+1, middle-2, ...
fn candidate_expected(n: usize, percent: u32) -> BTreeSet<usize> {
    let middle = n / 2;
    (0..num_to_remove(n, percent))
        .map(|i| {
            let offset = i / 2;
            if i % 2 == 0 {
                middle + offset
            } else {
                middle - offset - 1
            }
        })
        .collect()
}

#[test]
fn pilot_overlay_odd_counts_exact_selection() {
    let mut failures = Vec::new();
    for n in [1usize, 3, 5, 7] {
        for percent in PERCENTS {
            let got = removed_positions(&only_responses(n), percent);
            let want = candidate_expected(n, percent);
            if got != want {
                failures.push(format!(
                    "n={n} p={percent}: removed {got:?}, expected {want:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn pilot_overlay_removes_exactly_num_to_remove_for_all_counts() {
    let mut failures = Vec::new();
    for n in 1usize..=8 {
        for percent in PERCENTS {
            let got = removed_positions(&only_responses(n), percent);
            if got.len() != num_to_remove(n, percent) {
                failures.push(format!(
                    "n={n} p={percent}: removed {} {got:?}, expected {}",
                    got.len(),
                    num_to_remove(n, percent)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Even counts: both revisions should remove a contiguous block centred on the
/// middle (either side of the centre is acceptable when the block size is odd).
#[test]
fn pilot_overlay_even_counts_central_block() {
    let mut failures = Vec::new();
    for n in [2usize, 4, 6, 8] {
        let middle = n / 2;
        for percent in PERCENTS {
            let k = num_to_remove(n, percent);
            let got = removed_positions(&only_responses(n), percent);
            let starts = [middle - k.div_ceil(2), middle - k / 2];
            let ok = starts
                .iter()
                .any(|&a| got == (a..a + k).collect::<BTreeSet<_>>());
            if !ok {
                failures.push(format!("n={n} p={percent}: removed {got:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Documents the exact even-count selection after the PR (starts at `middle`).
/// The baseline starts at `middle - 1`; a difference here is a selection
/// change, not a correctness defect.
#[test]
fn pilot_overlay_even_counts_candidate_selection() {
    let mut failures = Vec::new();
    for n in [2usize, 4, 6, 8] {
        for percent in PERCENTS {
            let got = removed_positions(&only_responses(n), percent);
            let want = candidate_expected(n, percent);
            if got != want {
                failures.push(format!(
                    "n={n} p={percent}: removed {got:?}, expected {want:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Interleaved conversation: user text, assistant text + tool request, user
/// tool response. Only tool-response messages may be removed; everything else
/// is kept in order, and every kept response still has its request.
#[test]
fn pilot_overlay_preserves_user_and_assistant_content() {
    for n in [1usize, 2, 3, 4, 5] {
        let mut messages = vec![Message::user().with_text("start")];
        for i in 0..n {
            let id = format!("tool_{i}");
            messages.push(request(&id));
            messages.push(response(&id, "out"));
            messages.push(Message::user().with_text(format!("after {id}")));
        }
        messages.push(Message::assistant().with_text("end"));

        for percent in PERCENTS {
            let kept = filter_tool_responses(&messages, percent);
            let kept_non_tool: Vec<&Message> = kept
                .iter()
                .copied()
                .filter(|m| !has_tool_response(m))
                .collect();
            let all_non_tool: Vec<&Message> =
                messages.iter().filter(|m| !has_tool_response(m)).collect();
            assert_eq!(kept_non_tool.len(), all_non_tool.len(), "n={n} p={percent}");
            for (a, b) in kept_non_tool.iter().zip(all_non_tool.iter()) {
                assert!(std::ptr::eq(*a, *b), "n={n} p={percent}: order changed");
            }

            let kept_requests: BTreeSet<String> = kept
                .iter()
                .flat_map(|m| m.content.iter())
                .filter_map(|c| match c {
                    MessageContent::ToolRequest(r) => Some(r.id.clone()),
                    _ => None,
                })
                .collect();
            for c in kept.iter().flat_map(|m| m.content.iter()) {
                if let MessageContent::ToolResponse(r) = c {
                    assert!(
                        kept_requests.contains(&r.id),
                        "n={n} p={percent}: dangling response {}",
                        r.id
                    );
                }
            }

            let removed = messages.len() - kept.len();
            assert_eq!(removed, num_to_remove(n, percent), "n={n} p={percent}");
            if percent == 100 {
                assert!(
                    kept.iter().all(|m| !has_tool_response(m)),
                    "n={n}: response left at 100%"
                );
            }
        }
    }
}

struct SubstringRejectingModel {
    rejected: &'static str,
    prompts: Mutex<Vec<String>>,
}

#[async_trait]
impl CompactionModel for SubstringRejectingModel {
    async fn complete(
        &self,
        system: &str,
        _messages: &[Message],
    ) -> Result<(Message, ProviderUsage), ProviderError> {
        self.prompts.lock().unwrap().push(system.to_string());
        if system.contains(self.rejected) {
            return Err(ProviderError::ContextLengthExceeded("too long".to_string()));
        }
        Ok((
            Message::assistant().with_text("ok summary"),
            ProviderUsage::new("m".to_string(), Usage::default()),
        ))
    }
}

/// One oversized response (count 1) and an oversized middle response (count 3):
/// summarize must recover and keep the user/assistant text in the prompt.
#[tokio::test]
async fn pilot_overlay_summarize_recovers_and_keeps_text() -> Result<()> {
    let model = SubstringRejectingModel {
        rejected: "HUGE_PAYLOAD",
        prompts: Mutex::new(Vec::new()),
    };
    let messages = vec![
        Message::user().with_text("keep_user_text"),
        request("tool_0"),
        response("tool_0", "HUGE_PAYLOAD"),
        Message::assistant().with_text("keep_assistant_text"),
    ];
    let summary = summarize(&model, None, &Templates::default(), &messages).await?;
    assert_eq!(summary.message.as_concat_text(), "ok summary");
    let prompts = model.prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 2, "count 1 should recover at 10%");
    let last = prompts.last().unwrap();
    assert!(last.contains("keep_user_text") && last.contains("keep_assistant_text"));

    let model = SubstringRejectingModel {
        rejected: "HUGE_PAYLOAD",
        prompts: Mutex::new(Vec::new()),
    };
    let messages = vec![
        Message::user().with_text("keep_user_text"),
        response("tool_0", "small_a"),
        response("tool_1", "HUGE_PAYLOAD"),
        response("tool_2", "small_c"),
    ];
    summarize(&model, None, &Templates::default(), &messages).await?;
    let prompts = model.prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 2, "middle of 3 should be removed first");
    let last = prompts.last().unwrap();
    assert!(last.contains("small_a") && last.contains("small_c"));
    Ok(())
}
