//! How new words change the instruction that is being worked on.

use super::*;

pub(super) fn is_unchanged_end(ev: &SteerEvent) -> bool {
    !ev.text_changed || ev.signal == opendive_core::SteerSignal::UtteranceEnd
}

pub(super) fn confirms_partial(input: &SteerEvent, ev: &SteerEvent) -> bool {
    !input.is_final && ev.is_final && input.session == ev.session
        && input.utterance == ev.utterance && !agenda::is_stale_revision(input, ev)
}

// ASR sends an explicit end even if the last partial was already exact. Keep
// the accumulated goal (which may contain earlier clauses) and only seal it.
// Ignore late confirmations for a different utterance.
#[cfg(target_os = "linux")]
pub(super) fn consume_unchanged_end(input: &mut SteerEvent, ev: &SteerEvent) -> bool {
    if !is_unchanged_end(ev) {
        return false;
    }
    if confirms_partial(input, ev) {
        input.is_final = true;
        input.revision = input.revision.max(ev.revision);
    }
    true
}

pub(super) fn apply_cumulative_voice_update(
    input: &mut SteerEvent,
    committed_prefix: &mut String,
    ev: &SteerEvent,
) {
    let same_session = ev.session.is_some() && ev.session == input.session;
    let same_utterance = same_session && ev.utterance.is_some() && ev.utterance == input.utterance;
    let replace = is_explicit_correction(&ev.text);
    #[cfg(target_os = "linux")]
    let replace = replace && (matches!(agenda::route(input, ev), Some(Change::Replace(_)))
        || !opendive_voice::audience::follow_up(&ev.text));
    // "Nein, das andere" says nothing without the request before it.
    if replace && !agenda::points_back(&ev.text) {
        committed_prefix.clear();
        *input = ev.clone();
        return;
    }
    if same_utterance {
        let effective_text = crate::agenda::strip_mid_sentence_reversal(&ev.text)
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| ev.text.clone());
        let merged = merge_voice_clauses(committed_prefix, &effective_text);
        let wc = merged.split_whitespace().count();
        let mut next = ev.clone();
        next.text = merged;
        next.word_count = wc;
        *input = next;
    } else if ev.extends(input) {
        committed_prefix.clear();
        *input = ev.clone();
    } else {
        // New refinement (possibly typed after speaking): freeze earlier clauses in `committed_prefix`
        // so subsequent partials of this new utterance NEVER overwrite clause #1!
        *committed_prefix = input.text.clone();
        let merged = merge_voice_clauses(committed_prefix, &ev.text);
        let wc = merged.split_whitespace().count();
        let mut next = ev.clone();
        next.text = merged;
        next.word_count = wc;
        *input = next;
    }
}

pub(super) fn is_explicit_correction(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    [
        "actually ",
        #[cfg(target_os = "linux")]
        "actually, ",
        #[cfg(target_os = "linux")]
        "i meant ",
        #[cfg(target_os = "linux")]
        "i said ",
        "instead ",
        "never mind",
        "nevermind",
        "scratch that",
        "forget that",
        "wait no",
        "no, ",
        "no ",
    ]
    .iter()
    .any(|p| lower.starts_with(p))
        || agenda::corrects(text)
}

pub(super) fn merge_voice_clauses(existing: &str, addition: &str) -> String {
    let a = existing.trim();
    let b = addition.trim();
    if a.is_empty() {
        return b.to_string();
    }
    if b.is_empty() {
        return a.to_string();
    }
    let a_low = a.to_ascii_lowercase();
    let b_low = b.to_ascii_lowercase();
    if a_low.ends_with(&b_low) {
        return a.to_string();
    }
    if b_low.starts_with(&a_low) {
        return b.to_string();
    }
    if agenda::unfinished_request(a) {
        return format!("{} {}", a.trim_end_matches(['.', '!', '?', ',']), b);
    }
    if a.ends_with(['.', '!', '?']) {
        format!("{} {}", a, b)
    } else {
        format!("{}. {}", a, b)
    }
}

pub(super) fn is_continuous_until_stop_goal(goal: &str) -> bool {
    let g = goal.to_ascii_lowercase();
    [
        "until i say stop",
        "until i stop",
        "until stopped",
        "until i tell you to stop",
        "hold a convo",
        "hold a conversation",
        "keep a convo",
        "keep a conversation",
        "keep chatting",
        "keep talking to",
        "keep texting",
        "keep replying",
        "keep playing",
        "keep diving",
        "endless mode",
        "forever until",
        "nonstop until",
        "don't stop until",
        "dont stop until",
        "keep going until",
        "monitor until",
    ]
    .iter()
    .any(|p| g.contains(p))
}

#[cfg(target_os = "linux")]
pub(super) fn silent_voice_reply(summary: &str, spoken: bool) -> bool {
    let line = summary.trim().trim_matches(['.', '!', '`', '*']).to_ascii_lowercase();
    // Older turns may still be present in a warm provider thread.
    line == "ignore_speech" || (spoken && matches!(line.as_str(),
        "no action taken" | "no action needed" | "nothing to do"))
}
