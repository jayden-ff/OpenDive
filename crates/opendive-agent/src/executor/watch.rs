//! Waiting until something appears, changes or goes away.

use super::*;

#[derive(Debug, Clone)]
pub(super) struct DomWatchSpec {
    pub(super) wait_for_button: Option<String>,
    pub(super) wait_for: Option<String>,
    pub(super) wait_gone: Option<String>,
    pub(super) watch_id: Option<String>,
    pub(super) watch_name: Option<String>,
    pub(super) watch_text: Option<String>,
    pub(super) current_value: Option<String>,
}

impl DomWatchSpec {
    pub(super) fn describe(&self) -> String {
        if let Some(ref s) = self.wait_for_button {
            return format!("enabled button '{s}'");
        }
        if let Some(ref s) = self.wait_for {
            return format!("appear '{s}'");
        }
        if let Some(ref s) = self.wait_gone {
            return format!("disappear '{s}'");
        }
        if let Some(ref s) = self.watch_text {
            return format!("change/new reply after '{s}'");
        }
        let target = self
            .watch_name
            .as_deref()
            .or(self.watch_id.as_deref())
            .unwrap_or("element");
        if let Some(ref cur) = self.current_value {
            format!("'{target}' change from '{cur}'")
        } else {
            format!("'{target}' change")
        }
    }
}

pub(super) fn text_matches_needle(haystack: &str, needle: &str) -> bool {
    let n = needle.trim().to_ascii_lowercase();
    if n.is_empty() {
        return false;
    }
    let h = haystack.to_ascii_lowercase();
    // For short single alphanumeric words (e.g. "RARE", "PLAY", "DONE"), require word boundaries
    // so "RARE" matches "RARE · 60" but NEVER falsely matches "rarer"!
    let single_short_word = n.len() <= 7 && n.chars().all(|c| c.is_ascii_alphanumeric());
    if single_short_word {
        let bytes = h.as_bytes();
        let nb = n.as_bytes();
        let mut start = 0usize;
        while let Some(pos) = h[start..].find(&n) {
            let abs = start + pos;
            let end = abs + nb.len();
            let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
            let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if left_ok && right_ok {
                return true;
            }
            start = abs + 1;
        }
        return false;
    }
    h.contains(&n)
}

/// For `wait_for` (appear), skip matching the typed `value` of a focused `edit` input so
/// `type_text("Siam") -> wait(wait_for="Siam")` waits for real search results rather than
/// immediately matching the search input box itself! Still matches `edit.name` (e.g. "Your answer").
pub(super) fn node_matches_wait_for(node: &UiNode, spec_pattern: &str) -> Option<String> {
    let ignore_value = node.role == "edit" && node.has_focus;
    for part in spec_pattern.split('|').map(str::trim).filter(|s| !s.is_empty()) {
        if text_matches_needle(&node.name, part)
            || (!ignore_value
                && node
                    .value
                    .as_deref()
                    .is_some_and(|v| text_matches_needle(v, part)))
            || text_matches_needle(&node.automation_id, part)
        {
            return Some(part.to_string());
        }
    }
    None
}

pub(super) fn node_matches_any_needle(node: &UiNode, spec_pattern: &str) -> Option<String> {
    for part in spec_pattern.split('|').map(str::trim).filter(|s| !s.is_empty()) {
        if text_matches_needle(&node.name, part)
            || node
                .value
                .as_deref()
                .is_some_and(|v| text_matches_needle(v, part))
            || text_matches_needle(&node.automation_id, part)
        {
            return Some(part.to_string());
        }
    }
    None
}

pub(super) fn node_matches_substring(node: &UiNode, needle_low: &str) -> bool {
    node_matches_any_needle(node, needle_low).is_some()
}

pub(super) fn node_state_signature(node: &UiNode) -> String {
    format!(
        "{}|{}|{}",
        node.name.trim(),
        node.value.as_deref().unwrap_or("").trim(),
        node.state.as_deref().unwrap_or("").trim()
    )
}

pub(crate) fn has_semantic_dom_watch(args: &Value) -> bool {
    parse_dom_watch_spec(args, None).is_some()
}

pub(super) fn parse_explicit_cv_region(args: &Value) -> Option<(i32, i32, i32, i32)> {
    let arr = args.get("region").and_then(|v| v.as_array())?;
    if arr.len() < 4 {
        return None;
    }
    let x = arr[0].as_i64()? as i32;
    let y = arr[1].as_i64()? as i32;
    let w = arr[2].as_i64()? as i32;
    let h = arr[3].as_i64()? as i32;
    (w >= 24 && h >= 24).then_some((x, y, w, h))
}

pub(super) fn chess_board_cv_region(snap: &UiSnapshot) -> Option<(i32, i32, i32, i32)> {
    let title = snap.window.title.to_ascii_lowercase();
    let doc_url = snap
        .nodes
        .iter()
        .find(|n| n.role == "doc")
        .and_then(|n| n.value.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !title.contains("chess.com")
        && !title.contains("lichess")
        && !doc_url.contains("chess.com")
        && !doc_url.contains("lichess.org")
    {
        return None;
    }
    snap.nodes
        .iter()
        .find(|n| {
            n.role == "img"
                && n.rect.width() >= 260
                && n.rect.height() >= 260
                && (n.rect.width() - n.rect.height()).abs() <= 24
        })
        .map(|n| (n.rect.left, n.rect.top, n.rect.width(), n.rect.height()))
}

pub(super) fn parse_dom_watch_spec(args: &Value, last_snap: Option<&UiSnapshot>) -> Option<DomWatchSpec> {
    let get_str = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|k| {
            args.get(*k)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
        })
    };
    let get_str_or_pipe = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|k| {
            let val = args.get(*k)?;
            if let Some(s) = val.as_str() {
                let t = s.trim();
                return (!t.is_empty()).then(|| t.to_string());
            }
            if let Some(arr) = val.as_array() {
                let joined: Vec<&str> = arr
                    .iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .collect();
                return (!joined.is_empty()).then(|| joined.join("|"));
            }
            None
        })
    };
    let wait_for_button = get_str_or_pipe(&["wait_for_button"]);
    let wait_for = get_str_or_pipe(&["wait_for", "until_appears", "appear"]);
    let wait_gone = get_str_or_pipe(&["wait_gone", "until_gone", "disappear"]);
    let watch_id = get_str(&["watch_id", "id"]);
    let watch_name = get_str(&["watch_name", "name"]);
    let watch_text = get_str(&["watch_text", "last_message"]);
    let mut current_value = get_str(&["current_value", "current", "from_value"]);

    if wait_for_button.is_none() && wait_for.is_none()
        && wait_gone.is_none()
        && watch_id.is_none()
        && watch_name.is_none()
        && watch_text.is_none()
    {
        return None;
    }

    // If caller passed watch_id/watch_name without explicit current_value, snapshot its current
    // text/value/state from `last_snap` automatically!
    if current_value.is_none() && (watch_id.is_some() || watch_name.is_some()) {
        if let Some(node) = last_snap.and_then(|s| s.find_node(watch_id.as_deref(), watch_name.as_deref())) {
            current_value = Some(node_state_signature(node));
        }
    }

    Some(DomWatchSpec {
        wait_for_button,
        wait_for,
        wait_gone,
        watch_id,
        watch_name,
        watch_text,
        current_value,
    })
}

/// Match only a unique enabled action, even if the same words appear in surrounding text.
pub(crate) fn enabled_button<'a>(snap: &'a UiSnapshot, alternatives: &str) -> Option<&'a UiNode> {
    let mut candidates = snap.nodes.iter().filter(|node| {
        node.role == "btn" && node.is_enabled && !node.name.trim().is_empty()
            && alternatives.split('|').any(|n| n.trim().eq_ignore_ascii_case(node.name.trim()))
    });
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

/// Evaluates a semantic parsed-DOM watch condition against a live `UiSnapshot`.
/// Returns `Some(reason)` the exact instant the condition triggers, or `None` to keep polling.
pub(super) fn eval_dom_watch_predicate(
    spec: &DomWatchSpec,
    snap: &UiSnapshot,
    baseline: Option<&UiSnapshot>,
) -> Option<String> {
    if let Some(ref names) = spec.wait_for_button {
        return enabled_button(snap, names).map(|n| format!("Enabled {} ({})", n.name, n.id));
    }
    if let Some(ref needle) = spec.wait_for {
        for part in needle.split('|').map(str::trim).filter(|s| !s.is_empty()) {
            if text_matches_needle(&snap.window.title, part) {
                return Some(format!("Window title now matches '{part}': \"{}\"", snap.window.title));
            }
        }
        for node in &snap.nodes {
            if let Some(matched) = node_matches_wait_for(node, needle) {
                return Some(format!(
                    "Element matching '{matched}' appeared: {} {} \"{}\"",
                    node.id, node.role, node.name
                ));
            }
        }
        return None;
    }

    if let Some(ref needle) = spec.wait_gone {
        let title_matches = needle
            .split('|')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .any(|part| text_matches_needle(&snap.window.title, part));
        let still_present = title_matches
            || snap
                .nodes
                .iter()
                .any(|n| node_matches_any_needle(n, needle).is_some());
        if !still_present {
            return Some(format!("Element matching '{needle}' disappeared from DOM."));
        }
        return None;
    }

    if let Some(ref anchor) = spec.watch_text {
        let low = anchor.to_ascii_lowercase();
        let tail_after = |s: &UiSnapshot| -> Option<Vec<String>> {
            let pos = s.nodes.iter().rposition(|n| node_matches_substring(n, &low))?;
            Some(
                s.nodes[(pos + 1)..]
                    .iter()
                    .filter(|n| !n.name.trim().is_empty())
                    .map(|n| format!("{}:{}", n.role, n.name.trim()))
                    .collect(),
            )
        };
        let base_tail = baseline.and_then(tail_after);
        let curr_tail = tail_after(snap);
        match (base_tail, curr_tail) {
            (Some(bt), Some(ct)) if ct != bt => {
                let newest = ct.last().cloned().unwrap_or_default();
                return Some(format!(
                    "New content appeared after '{anchor}' (latest: {newest})."
                ));
            }
            (Some(_), None) => {
                return Some(format!("Watched text '{anchor}' scrolled/changed in DOM."));
            }
            (None, _) => {
                if let Some(prev) = baseline {
                    if let Some(diff) = snap.diff_from(prev) {
                        return Some(format!("DOM changed while watching '{anchor}': {diff}"));
                    }
                }
            }
            _ => {}
        }
        return None;
    }

    // Element value/text/state change watch (`watch_id` / `watch_name` + `current_value`)
    let target_node = snap.find_node(spec.watch_id.as_deref(), spec.watch_name.as_deref());
    match (target_node, spec.current_value.as_deref()) {
        (Some(node), Some(cur)) => {
            let cur_low = cur.trim().to_ascii_lowercase();
            let sig = node_state_signature(node);
            let unchanged = sig.to_ascii_lowercase() == cur_low
                || node.name.trim().eq_ignore_ascii_case(cur.trim())
                || node
                    .value
                    .as_deref()
                    .is_some_and(|v| v.trim().eq_ignore_ascii_case(cur.trim()))
                || node
                    .state
                    .as_deref()
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case(cur.trim()));
            if !unchanged {
                return Some(format!(
                    "Watched element {} ({}) changed from '{}' -> '{}'",
                    node.id, node.role, cur, sig
                ));
            }
            None
        }
        (None, Some(cur)) => Some(format!(
            "Watched element (was '{cur}') is no longer present / replaced in DOM."
        )),
        _ => None,
    }
}
