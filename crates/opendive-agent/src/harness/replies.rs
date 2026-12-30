//! Reads what the model answers, and refuses a "done" that nothing supports.

use super::*;

// Display only the short user-facing action plan in the response envelope.
pub(super) fn public_plan(raw: &str) -> Option<String> {
    let fields = raw.trim_start().strip_prefix('{')?.trim_start().strip_prefix("\"thought\"")?;
    let value = fields.trim_start().strip_prefix(':')?.trim_start();
    let plan = serde_json::Deserializer::from_str(value).into_iter::<String>().next()?.ok()?;
    (!plan.trim().is_empty()).then(|| plan.trim().chars().take(240).collect())
}

/// The text of a top-level `"done"` answer, as far as it has arrived. A `done` step inside a batch
/// doesn't count: the steps before it haven't run yet.
pub(super) fn partial_answer(raw: &str) -> Option<String> {
    let mut rest = raw[raw.find('{')? + 1..].trim_start();
    loop {
        let mut key = serde_json::Deserializer::from_str(rest).into_iter::<String>();
        let name = key.next()?.ok()?;
        rest = rest[key.byte_offset()..].trim_start().strip_prefix(':')?.trim_start();
        if name == "done" { break; }
        let mut value = serde_json::Deserializer::from_str(rest).into_iter::<serde_json::Value>();
        // A confirmation of something visible is never written out.
        if value.next()?.ok()? == true && name == "quiet" { return None; }
        rest = rest[value.byte_offset()..].trim_start().strip_prefix(',')?.trim_start();
    }
    let text = rest.strip_prefix('"')?;
    let mut escaped = false;
    let end = text.find(|c| {
        let closes = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        closes
    });
    let mut text = &text[..end.unwrap_or(text.len())];
    // An escape cut in half, or half of a surrogate pair, waits for the rest.
    for _ in 0..3 {
        if let Ok(answer) = serde_json::from_str::<String>(&format!("\"{text}\"")) {
            return (!is_placeholder_done(&answer)).then_some(answer);
        }
        text = &text[..text.rfind('\\')?];
    }
    None
}

pub(super) fn ready_reply(raw: &str) -> bool {
    raw.trim().eq_ignore_ascii_case("READY") ||
        matches!(extract_decision(raw), Ok(AgentDecision::Done { summary, .. }) if summary.trim().eq_ignore_ascii_case("READY"))
}

#[cfg(test)]
pub(super) fn model_error(raw: &str, model: &str) -> String {
    if let Some(quota) = provider_limit(raw, model) { return quota; }
    let low = raw.to_ascii_lowercase();
    if ["network is unreachable","connection refused","connection reset","dns error",
        "failed to connect","error sending request","no such host","internet disconnected",
        "network error","connection timed out"].iter().any(|e|low.contains(e)) {
        return "Network connection weak or unavailable. Check your internet and retry.".into();
    }
    if low.contains("timeout") || low.contains("timed out") {
        return "Model took too long. Check the connection or choose another model in Settings.".into();
    }
    if ["unauthorized","sign in","not authenticated","401","invalid api key"].iter().any(|e|low.contains(e)) {
        return format!("Sign in again for {model} in Settings.");
    }
    format!("{model} unavailable. Choose a working model in Settings.")
}

pub(super) fn provider_limit(raw: &str, provider: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let label = if ["quota reached", "quota exceeded", "quota exhausted", "insufficient_quota",
        "usage limit reached", "hit your usage limit", "exceeded your current quota"]
        .iter().any(|p| lower.contains(p)) {
        "quota reached"
    } else if ["rate limit reached", "rate limit exceeded", "rate_limit_exceeded",
        "too many requests", "http 429"].iter().any(|p| lower.contains(p)) {
        "rate limited"
    } else {
        return None;
    };
    let reset = lower.split_once("resets in ").and_then(|(_, s)| s.split_whitespace().next())
        .map(|s| s.trim_end_matches(['.', ',', '"']))
        .filter(|s| s.len() <= 24 && s.starts_with(|c: char| c.is_ascii_digit())
            && s.ends_with(['s', 'm', 'h', 'd'])
            && s.chars().all(|c| c.is_ascii_digit() || "smhd".contains(c)));
    Some(match reset {
        Some(delay) => format!("{provider} {label}. Resets in {delay}. Switch providers or retry later."),
        None => format!("{provider} {label}. Switch providers or retry later."),
    })
}

pub(super) fn is_placeholder_done(summary: &str) -> bool {
    let s = summary.trim();
    if s.is_empty() {
        return true;
    }
    let alnum = s.chars().filter(|c| c.is_alphanumeric()).count();
    if alnum < 2 {
        return true;
    }
    matches!(
        s.to_ascii_lowercase().as_str(),
        "..." | "…" | "concise verified result" | "<verified summary>"
    )
}

/// Whether a confirmation also says that something went wrong, so it must be shown.
pub(super) fn mentions_problem(summary: &str) -> bool {
    let low = summary.to_ascii_lowercase().replace('’', "'");
    low.split(|c: char| !c.is_alphanumeric() && c != '\'').any(|word| {
        ["n't", "fail", "error", "permission"].iter().any(|part| word.contains(part))
            || ["not", "no", "cannot", "unable", "missing", "instead", "but", "however", "unconfirmed"].contains(&word)
    })
}

pub(super) fn is_clarification_or_incomplete(summary: &str) -> bool {
    let s = summary.trim();
    let low = s.to_ascii_lowercase();
    s.ends_with('?')
        || missing_draw_tool(s)
        || low.starts_with("incomplete:")
        || low.contains("is incomplete")
        || low.contains("please specify")
        || low.contains("haven't said what")
        || low.contains("what would you like me to")
        || low.contains("unable to verify")
        || low.contains("cannot verify")
        || low.contains("canvas is blank")
        || low.contains("nothing was drawn")
}

/// Whether the model stops although nothing keeps it from doing the work: it reports what is still missing, or
/// asks for details it could choose itself.
pub(super) fn gives_up(goal: &str, summary: &str) -> bool {
    let goal = goal.trim().to_lowercase();
    if goal.ends_with('?') || goal.split_whitespace().count() < 2 { return false; }
    let low = summary.to_lowercase().replace('’', "'");
    const NEEDS_USER: &[&str] = &["password", "passwort", "protected", "sign in", "log in", "anmelden", "captcha", "permission", "blocked",
        "administrator", "are you sure", "confirm", "bestätig", "two-factor", "did not send", "didn't send"];
    if NEEDS_USER.iter().any(|w| low.contains(w)) { return false; }
    const UNDONE: &[&str] = &["not been", "hasn't", "haven't", "have not", "has not", "not yet", "isn't done", "is not done", "still needs", "needs the content",
        "not fully", "only partly", "only have fragments", "tell me", "i can open", "i can write", "i don't have a", "i still don't have", "what should i", "what do you want",
        "which one", "noch nicht", "sag mir", "was soll ich", "nicht vollständig"];
    UNDONE.iter().any(|w| low.contains(w))
}

pub(super) const GO_ON: &str = "[NOT FINISHED]: You stopped although nothing keeps you from doing it. The words were heard by a speech recognizer, so read them by sound and by the conversation so far. Do the work now with real steps. Choose missing details yourself, look facts up if they are needed, and write good content. Report back only when it is visibly done, or when only the user can go on (a password, a choice that can't be undone).";

pub(super) fn is_mutating_desktop_tool(tool: &str) -> bool {
    !matches!(
        tool,
        "done"
            | "inspect"
            | "screenshot"
            | "snippet"
            | "watch_dom"
            | "wait"
            | "list_windows"
            | "list_files"
            | "list_apps"
            | "read_file"
            | "memory_read"
            | "memory_search"
            | "clipboard_read"
    )
}

pub(super) fn is_non_nav_interaction_tool(tool: &str) -> bool {
    matches!(
        tool,
        "click"
            | "type_text"
            | "clipboard_write"
            | "clipboard_copy_files"
            | "scroll"
            | "drag"
            | "drag_drop"
            | "draw_strokes"
            | "whiteboard"
            | "picture"
            | "hotkey"
            | "annotate_screen"
            | "toggle"
            | "select"
            | "expand"
            | "snippet"
    )
}

pub(super) fn goal_requires_post_nav_action(goal: &str) -> bool {
    let low = goal.trim().to_ascii_lowercase();
    const POST_NAV_NEEDLES: &[&str] = &[
        "write ",
        "type ",
        "bullet",
        "summary",
        "paragraph",
        "essay",
        "draft",
        "paste",
        "dictate",
        "click ",
        "press ",
        "select ",
        "toggle ",
        "scroll ",
        "switch account",
        "sort by",
        "filter ",
        "highlight",
        "annotate",
        "point out",
        "circle ",
        "draw ",
        "sketch",
        "diagram",
        "drag",
        "copy ",
        "download",
        "export ",
        "how many",
        "play ",
        "pause",
        "send ",
        "delete ",
        "rename ",
    ];
    POST_NAV_NEEDLES.iter().any(|p| low.contains(p))
}

pub(super) fn should_reject_missing_highlight_done(goal: &str, summary: &str) -> bool {
    if is_clarification_or_incomplete(summary) {
        return false;
    }
    let sum_low = summary.to_ascii_lowercase();
    const BLOCKER_WORDS: &[&str] = &[
        "could not", "couldn't", "cannot", "can't", "unable", "blocked", "not found",
        "not visible", "clarify", "permission", "sign in", "log in", "missing",
    ];
    if BLOCKER_WORDS.iter().any(|p| sum_low.contains(p)) {
        return false;
    }
    let low = goal.trim().to_ascii_lowercase();
    ["highlight", "annotate", "point out", "circle the"]
        .iter()
        .any(|p| low.contains(p))
}

pub(super) fn should_reject_nav_only_done(goal: &str, summary: &str) -> bool {
    if is_clarification_or_incomplete(summary) {
        return false;
    }
    let sum_low = summary.to_ascii_lowercase();
    const BLOCKER_WORDS: &[&str] = &[
        "could not", "couldn't", "cannot", "can't", "unable", "blocked", "not found",
        "not visible", "clarify", "permission", "sign in", "log in", "missing",
    ];
    if BLOCKER_WORDS.iter().any(|p| sum_low.contains(p)) {
        return false;
    }
    goal_requires_post_nav_action(goal)
}

/// An answer in plain words instead of JSON: "That is the weather widget of Windows."
/// Only for a question, and not if it announces what it is going to do.
pub(super) fn plain_answer(goal: &str, raw: &str) -> Option<String> {
    const ASKS: &[&str] = &["what", "what's", "whats", "who", "where", "when", "why", "how", "which", "explain", "was", "wer", "wo", "wann", "warum",
        "wieso", "wie", "welche", "welcher", "welches", "erklar", "erklare"];
    const ANNOUNCES: &[&str] = &["i'll ", "i will ", "i'm going to", "let me ", "ich werde ", "ich öffne ", "opening ", "first,", "sure"];
    let text = raw.trim();
    let low = text.to_lowercase();
    let asked = goal.contains('?') || goal.split_whitespace()
        .any(|w| ASKS.contains(&opendive_core::german::fold(w.trim_matches(|c: char| !c.is_alphanumeric())).as_str()));
    let plain = asked && !text.contains(['{', '}', '`']) && text.split_whitespace().count() >= 3 && text.chars().count() <= 1200;
    (plain && !ANNOUNCES.iter().any(|a| low.starts_with(a))).then(|| text.to_string())
}

/// Strips a premature inline `{"tool":"done"}` at the end of a `steps` batch when:
/// 1. The batch ran an observation tool (`screenshot`/`inspect`/`list_files`/`read_file`/etc.)
///    whose output the model hasn't even seen yet, OR
/// 2. The batch ONLY navigated (`open_url`/`switch_tab`/`open_app`/...) while NO content/UI
///    interaction has run yet and the user's goal explicitly requires post-navigation work!
pub(super) fn should_strip_premature_batch_done(
    batch_steps: &[PlannedStep],
    goal: &str,
    prior_non_nav_actions: bool,
) -> Option<String> {
    if batch_steps.len() < 2 || batch_steps.last()?.tool != "done" {
        return None;
    }
    let preceding = &batch_steps[..batch_steps.len() - 1];
    let has_observation = preceding.iter().any(|s| {
        matches!(s.tool.as_str(), "screenshot" | "inspect")
    });
    if has_observation {
        return Some(
            "Your batch included an observation tool (screenshot/inspect) before inline done — you must read its output first.".into(),
        );
    }
    let has_nav = preceding.iter().any(|s| {
        matches!(
            s.tool.as_str(),
            "open_url" | "switch_tab" | "open_app" | "open_path" | "window_control" | "focus_window"
        )
    });
    let has_interaction = preceding.iter().any(|s| is_non_nav_interaction_tool(&s.tool));
    if has_nav && !has_interaction && !prior_non_nav_actions && goal_requires_post_nav_action(goal) {
        return Some(
            "Your batch only navigated/opened the page and prematurely appended done before executing the remaining user actions.".into(),
        );
    }
    None
}

/// Detects when a low-reasoning model claims `done` with 0 executed desktop actions
/// despite an explicit imperative desktop-action goal (e.g. "scroll down, click Issues",
/// "draw a house", "type hello and paste screenshot", "calculate 7*8 by clicking buttons").
pub(super) fn should_reject_unexecuted_done(goal: &str, summary: &str) -> bool {
    if is_clarification_or_incomplete(summary) {
        return false;
    }
    let sum_low = summary.to_ascii_lowercase();
    let truthful_blocker = [
        "could not",
        "couldn't",
        "cannot",
        "can't",
        "unable",
        "blocked",
        "not found",
        "not visible",
        "clarify",
        "permission",
        "sign in",
        "log in",
        "missing",
    ];
    if truthful_blocker.iter().any(|p| sum_low.contains(p)) {
        return false;
    }
    let low = goal.to_ascii_lowercase();
    let reply_only_opt_out = [
        "no desktop action",
        "no actions needed",
        "reply only",
        "just reply",
        "just answer",
        "just tell me",
        "what is on",
        "what's on",
        "what is open",
    ];
    if reply_only_opt_out.iter().any(|p| low.contains(p)) {
        return false;
    }
    // Only let "without clicking" / "don't click" opt out when NO other visual/UI action
    // (highlight, annotate, scroll, write, drag, etc.) was requested!
    let click_opt_out = ["without clicking", "do not click", "don't click"];
    let wants_non_click_action = [
        "highlight", "annotate", "point out", "circle", "scroll", "write", "type", "paste",
        "copy", "draw", "drag", "snippet", "screenshot",
    ]
    .iter()
    .any(|v| low.contains(v));
    if !wants_non_click_action && click_opt_out.iter().any(|p| low.contains(p)) {
        return false;
    }
    const ACTION_VERBS: &[&str] = &[
        "scroll",
        "click",
        "press",
        "type",
        "write",
        "paste",
        "copy",
        "draw",
        "sketch",
        "fill",
        "toggle",
        "select",
        "drag",
        "snippet",
        "screenshot",
        "annotate",
        "highlight",
        "clear",
        "delete",
        "submit",
        "calculate",
        "multiply",
        "divide",
        "subtract",
    ];
    let tokens: Vec<&str> = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for (i, &tok) in tokens.iter().enumerate() {
        if ACTION_VERBS.contains(&tok) {
            return true;
        }
        if tok == "paint" {
            let prev = i.checked_sub(1).and_then(|j| tokens.get(j).copied()).unwrap_or("");
            if !matches!(prev, "open" | "launch" | "start" | "close" | "focus" | "ms" | "microsoft" | "in") {
                return true;
            }
        }
    }
    false
}

/// Detects when the model claims a requested document, link, file, or control is absent
/// from the screen so we can auto-verify once with a fast 360p SoM screenshot + 160-node DOM.
pub(super) fn should_visually_verify_missing_claim(summary: &str) -> bool {
    let low = summary.to_ascii_lowercase();
    [
        "not on the screen",
        "not on screen",
        "not visible",
        "not found",
        "cannot find",
        "can't find",
        "couldn't find",
        "could not find",
        "cannot see",
        "can't see",
        "don't see",
        "do not see",
        "not present",
        "not shown",
        "not listed",
        "no documents",
        "no files",
        "no download",
        "isn't on screen",
        "aren't on screen",
        "are not on screen",
        "isn't visible",
        "aren't visible",
    ]
    .iter()
    .any(|p| low.contains(p))
}

pub(super) fn retry_initial_turn(diag: &FailureDiagnosis, attempts: u8, round: usize, dispatched: usize) -> bool {
    matches!(diag, FailureDiagnosis::Offline) && attempts < 3 && round == 1 && dispatched == 0
}
