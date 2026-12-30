//! What the model is told about earlier requests of the session.

use super::*;

/// Builds a compact digest input for the background sidecar pre-compactor.
/// Returns `None` when there is too little uncovered state (< 3 turns+actions) so short
/// tasks pay $0 extra tokens and zero sidecar calls.
pub(super) fn build_precompaction_input(
    existing: Option<&CompactedMemory>,
    prior_history: &[SessionTurn],
    total_history_turns: usize,
    recent_actions: &[String],
    total_actions_count: usize,
    active_goal: &str,
) -> Option<String> {
    let covered_turns = existing.map_or(0, |c| c.covered_turns);
    let covered_actions = existing.map_or(0, |c| c.covered_actions);
    let uncovered_turns_n = total_history_turns.saturating_sub(covered_turns);
    let uncovered_actions_n = total_actions_count.saturating_sub(covered_actions);

    if uncovered_turns_n + uncovered_actions_n < 3 {
        return None;
    }

    let mut out = String::with_capacity(1200);
    if let Some(prev) = existing {
        if !prev.summary.trim().is_empty() {
            out.push_str("PRIOR COMPACTED SUMMARY:\n");
            out.push_str(prev.summary.trim());
            out.push_str("\n\n");
        }
    }

    let take_turns = uncovered_turns_n.min(prior_history.len());
    if take_turns > 0 {
        out.push_str("NEW COMPLETED TURNS:\n");
        let start = prior_history.len() - take_turns;
        for (i, h) in prior_history[start..].iter().enumerate() {
            out.push_str(&format!(
                "{}. User: \"{}\" -> {}\n",
                covered_turns + i + 1,
                h.goal,
                h.summary
            ));
        }
        out.push('\n');
    }

    let take_actions = uncovered_actions_n.min(recent_actions.len());
    if take_actions > 0 {
        out.push_str("RECENT EXECUTED ACTIONS:\n");
        let start = recent_actions.len() - take_actions;
        for act in &recent_actions[start..] {
            out.push_str(&format!("- {}\n", act));
        }
        out.push('\n');
    }

    if !active_goal.trim().is_empty() {
        out.push_str(&format!("CURRENT ACTIVE GOAL: {}\n", active_goal.trim()));
    }
    Some(out)
}

/// Keeps a task that was interrupted, replaced or dropped, so that later words can refer to it, without
/// leaving it open.
pub(super) fn remember_unfinished(history: &mut Vec<SessionTurn>, total: &mut usize, goal: &str, actions: &[String]) {
    if goal.trim().is_empty() { return; }
    let done: Vec<String> = actions.iter().rev().take(3).rev().map(|a| a.chars().take(160).collect()).collect();
    let done = if done.is_empty() { "nothing".to_string() } else { done.join("; ") };
    history.push(SessionTurn {
        goal: goal.trim().to_string(),
        summary: format!("NOT FINISHED, the user said something else in between. Done until then: {done}"),
    });
    *total += 1;
}

pub(super) const EARLIER: &str = "[THIS CONVERSATION SO FAR, oldest first. The user talks in short pieces, and a pause ends each one, so the current goal is often the next remark about the LAST request. Decide which it is:\n(a) A correction, complaint, addition, answer or go-ahead (\"no, ...\", \"make it look good\", \"go work on that\", \"I told you\", \"with real information\"): it belongs to the last request. Do the whole of that request now with the change, using what was already found, from what is on the screen. If a first attempt was wrong, remove it before making it again.\n(b) Anything that makes sense by itself is new: do only that. Never go back to older or dropped requests on your own, and never repeat finished steps.\nNever answer that you don't know the task when it is in this list.]\n";

/// Formats session memory for Turn 1 or after a context rollover.
/// When a watermarked `CompactedMemory` is present, emits the dense pre-compacted summary
/// PLUS ONLY the verbatim delta turns & actions executed after the compaction watermark
/// (zero lost state, zero duplicate tokens, 0ms rollover stall!).
pub(super) fn format_session_memory_block(
    compacted: Option<&CompactedMemory>,
    prior_history: &[SessionTurn],
    total_history_turns: usize,
    recent_actions: &[String],
    total_actions_count: usize,
    include_recent_actions: bool,
) -> String {
    let mut out = String::new();
    if let Some(comp) = compacted {
        if !comp.summary.trim().is_empty() {
            out.push_str(&format!(
                "{EARLIER}[PRE-COMPACTED SESSION SUMMARY (through turn {})]:\n{}\n",
                comp.covered_turns,
                comp.summary.trim()
            ));
            let delta_turns = total_history_turns
                .saturating_sub(comp.covered_turns)
                .min(prior_history.len());
            if delta_turns > 0 {
                out.push_str("[RECENT TURNS SINCE COMPACTION]:\n");
                let start = prior_history.len() - delta_turns;
                for (i, h) in prior_history[start..].iter().enumerate() {
                    out.push_str(&format!(
                        "{}. User: \"{}\" -> {}\n",
                        comp.covered_turns + i + 1,
                        h.goal,
                        h.summary
                    ));
                }
            }
            if include_recent_actions {
                let delta_actions = total_actions_count
                    .saturating_sub(comp.covered_actions)
                    .min(recent_actions.len());
                if delta_actions > 0 {
                    out.push_str("[RECENT ACTIONS SINCE COMPACTION]:\n");
                    let start = recent_actions.len() - delta_actions;
                    for act in &recent_actions[start..] {
                        out.push_str(&format!("- {}\n", act));
                    }
                }
            }
            return out;
        }
    }

    if !prior_history.is_empty() {
        out.push_str(EARLIER);
        for (i, h) in prior_history.iter().rev().take(6).rev().enumerate() {
            out.push_str(&format!(
                "{}. User: \"{}\" -> {}\n",
                i + 1,
                h.goal,
                h.summary
            ));
        }
    }
    if include_recent_actions && !recent_actions.is_empty() {
        out.push_str("[RECENT ACTIONS, already done]:\n");
        for act in recent_actions.iter().rev().take(6).rev() {
            out.push_str(&format!("- {}\n", act));
        }
    }
    out
}
