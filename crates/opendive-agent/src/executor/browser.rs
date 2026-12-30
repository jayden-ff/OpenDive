//! Finds windows and tabs that are open already.

use super::*;

pub(super) fn is_channel(snap: &UiSnapshot) -> bool {
    snap.nodes.iter().any(|n| n.role == "doc" && n.value.as_deref().is_some_and(|url|
        url.starts_with("https://www.youtube.com/@") && url.contains("/videos")))
}

pub(super) fn is_youtube_search(snap: &UiSnapshot) -> bool {
    snap.nodes.iter().any(|n| {
        n.role == "doc"
            && n.value
                .as_deref()
                .is_some_and(|url| url.contains("youtube.com/results?"))
    })
}

pub(super) fn first_video(snap: &UiSnapshot) -> Option<&str> {
    snap.nodes.iter().find(|n| n.role == "link" && n.value.as_deref().is_some_and(|v|
        v.starts_with("https://www.youtube.com/watch?"))).map(|n| n.name.as_str())
}

pub(super) fn channel_loading(snap: &UiSnapshot) -> bool {
    is_channel(snap) && first_video(snap).is_none()
}

/// A page that has begun to load and shows almost nothing yet.
pub(super) fn page_is_empty(snap: &UiSnapshot) -> bool {
    if !opendive_uia::is_browser_process(&snap.window.process_name) { return false; }
    let Some(page) = snap.nodes.iter().filter(|n| n.role == "doc").max_by_key(|n| n.rect.area()) else { return false };
    page.value.as_deref().is_some_and(|url| url.starts_with("http"))
        && snap.nodes.iter().filter(|n| n.id != page.id && {
            let (x, y) = n.center();
            page.rect.contains_point(x, y)
        }).count() < 3
}

pub(crate) fn is_reuse_window_app(app_low: &str) -> bool {
    [
        "blender", "spotify", "discord", "slack", "obsidian", "notion", "figma", "dia", "chrome",
        "edge", "msedge", "firefox", "brave", "arc", "teams", "steam", "obs",
    ]
    .iter()
    .any(|k| app_low == *k)
}

pub(super) fn is_slow_launch_app(app_low: &str) -> bool {
    ["blender", "capcut", "gimp", "krita", "photoshop", "obs", "unity", "unreal"]
        .iter()
        .any(|k| app_low.contains(k))
}

pub(super) fn is_self_target_query(q: &str) -> bool {
    let compact: String = q
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    matches!(compact.as_str(), "opendive" | "opendiveexe" | "opendivecomputer")
}

/// Returns a site-matching query when `open_url` targets a root app/site homepage that should
/// switch to an already-open tab instead of spawning a duplicate tab (unless `new_tab: true`).
pub(super) fn reusable_tab_query_for_url(url: &str, args: &Value) -> Option<String> {
    if args.get("new_tab").and_then(|v| v.as_bool()) == Some(true) {
        return None;
    }
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    // Never reuse a tab for explicit "create new" domains, search queries, or specific deep pages
    if lower.contains('?')
        || lower.contains("docs.new")
        || lower.contains("sheets.new")
        || lower.contains("slides.new")
        || lower.contains("forms.new")
        || lower.contains("meet.new")
        || lower.contains("cal.new")
        || lower.contains("repo.new")
    {
        return None;
    }
    let after_scheme = trimmed.split_once("://").map_or(trimmed, |(_, r)| r);
    let path = after_scheme
        .split_once('/')
        .map_or("", |(_, p)| p.trim_matches('/'));
    // Allow root homepages ("", "/", "/feed", "/home") to reuse existing tabs; let deep URLs open directly
    if !path.is_empty() && !matches!(path.to_ascii_lowercase().as_str(), "home" | "feed" | "app") {
        return None;
    }
    site_key_from_url(trimmed)
}

pub(super) fn site_key_from_url(url: &str) -> Option<String> {
    let after_scheme = url.trim().split_once("://").map_or(url.trim(), |(_, r)| r);
    let host = after_scheme
        .split(['/', '?', '#'])
        .next()?
        .rsplit('@')
        .next()?
        .split(':')
        .next()?
        .trim()
        .trim_start_matches("www.")
        .to_ascii_lowercase();
    if host.is_empty() || !host.contains('.') {
        return None;
    }
    match host.as_str() {
        "web.whatsapp.com" | "whatsapp.com" => Some("whatsapp".into()),
        "mail.google.com" => Some("gmail".into()),
        "docs.google.com" => Some("google docs".into()),
        "sheets.google.com" => Some("google sheets".into()),
        "slides.google.com" => Some("google slides".into()),
        "drive.google.com" => Some("google drive".into()),
        "calendar.google.com" => Some("google calendar".into()),
        "gemini.google.com" => Some("gemini".into()),
        "youtube.com" | "m.youtube.com" => Some("youtube".into()),
        "x.com" | "twitter.com" => Some("twitter".into()),
        "github.com" => Some("github".into()),
        "excalidraw.com" => Some("excalidraw".into()),
        "linkedin.com" => Some("linkedin".into()),
        "chess.com" => Some("chess".into()),
        "krillion.io" => Some("krillion".into()),
        "chatgpt.com" => Some("chatgpt".into()),
        "claude.ai" => Some("claude".into()),
        "figma.com" => Some("figma".into()),
        "notion.so" => Some("notion".into()),
        "reddit.com" => Some("reddit".into()),
        "netflix.com" => Some("netflix".into()),
        "twitch.tv" => Some("twitch".into()),
        "instagram.com" => Some("instagram".into()),
        "perplexity.ai" => Some("perplexity".into()),
        other => {
            let label = other.split('.').next()?.trim();
            (label.len() >= 3 && label != "web" && label != "app").then(|| label.to_string())
        }
    }
}

pub(super) fn site_tab_title_aliases(key: &str) -> &'static [&'static str] {
    match key {
        "whatsapp" | "whats app" => &["whatsapp"],
        "youtube" | "you tube" | "yt" => &["youtube"],
        "gmail" | "google mail" => &["gmail", "inbox"],
        "x" | "twitter" => &["/ x", "twitter"],
        "github" | "git hub" => &["github"],
        "excalidraw" => &["excalidraw"],
        "linkedin" | "linked in" => &["linkedin"],
        "chess" | "chess.com" => &["chess"],
        "krillion" | "krillian" => &["krillion"],
        "chatgpt" | "chat gpt" => &["chatgpt"],
        "claude" => &["claude"],
        "gemini" => &["gemini"],
        "google docs" | "docs" => &["google docs"],
        "google drive" | "drive" => &["google drive"],
        "google calendar" | "calendar" => &["google calendar"],
        _ => &[],
    }
}

pub(super) fn best_browser_window(windows: Vec<WindowInfo>) -> Option<WindowInfo> {
    windows.into_iter().filter(|w| {
        let title = w.title.trim().to_ascii_lowercase();
        let name = w.process_name.to_ascii_lowercase();
        let browser = if cfg!(any(target_os = "macos", target_os = "linux")) {
            opendive_uia::is_browser_process(&name)
        } else {
            matches!(name.trim_end_matches(".exe"), "dia" | "chrome" | "chromium" | "msedge"
                | "arc" | "brave" | "firefox" | "opera" | "vivaldi" | "zen")
        };
        browser && w.hwnd != 0 && !title.is_empty()
            && !title.contains("drag destination") && !title.starts_with("devtools -")
            && !opendive_uia::is_video_window(&title)
            && (w.is_minimized || (w.rect.width() >= 240 && w.rect.height() >= 160))
    }).max_by_key(|w| (w.is_foreground, !w.is_minimized,
        i64::from(w.rect.width()) * i64::from(w.rect.height())))
}

pub(super) fn window_matches_query(w: &WindowInfo, query_low: &str) -> bool {
    let q = query_low.trim();
    if q.is_empty() {
        return false;
    }
    let title = w.title.to_ascii_lowercase();
    let proc = w.process_name.to_ascii_lowercase();
    let proc_stem = proc.trim_end_matches(".exe");
    if title.contains(q) || proc.contains(q) {
        return true;
    }
    if !proc_stem.is_empty() {
        let formatted = format!("{title} ({proc_stem})");
        if formatted.contains(q) {
            return true;
        }
    }
    if let Some(open) = q.rfind('(') {
        if q.ends_with(')') {
            let base = q[..open].trim();
            let paren = q[open + 1..q.len() - 1].trim().trim_end_matches(".exe");
            let base_ok = !base.is_empty() && (title.contains(base) || proc.contains(base));
            let paren_ok = paren.is_empty() || proc.contains(paren) || proc_stem == paren;
            if base_ok && paren_ok {
                return true;
            }
            if base.is_empty() && !paren.is_empty() && (proc.contains(paren) || proc_stem == paren) {
                return true;
            }
        }
    }
    false
}

pub(crate) fn is_chromium_or_browser(process_name: &str) -> bool {
    let p = process_name.to_ascii_lowercase();
    if cfg!(target_os = "linux") && opendive_uia::is_browser_process(&p) {
        return true;
    }
    // VS Code's Mac process is only called "Code".
    if cfg!(target_os = "macos") && (p == "code" || opendive_uia::is_browser_process(process_name)) {
        return true;
    }
    [
        "chrome", "msedge", "dia", "arc", "brave", "firefox", "opera", "vivaldi", "electron",
        "t3 code", "code.exe", "discord", "spotify", "slack", "notion", "obsidian", "figma",
    ]
    .iter()
    .any(|k| p.contains(k))
}
