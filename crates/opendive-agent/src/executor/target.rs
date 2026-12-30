//! Where keys, scrolling and clicks go.

use super::*;

pub(crate) fn extract_hotkey_string(args: &Value) -> String {
    let val = args
        .get("keys")
        .or_else(|| args.get("key"))
        .or_else(|| args.get("combo"));
    match val {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
            .collect::<Vec<_>>()
            .join("+"),
        _ => String::new(),
    }
}

/// Normalizes LLM `scroll.amount` into natural mouse-wheel notches (`1..=8`):
/// - Models frequently pass pixel distances (`300`, `500`, `650`) instead of notches; convert
///   values `>= 30` at ~150 px/notch so a 600px request scrolls ~4 notches (~half page) rather
///   than slamming 100 notches (10+ full pages!).
/// - Standard notch counts (`1..=29`) clamp cleanly to `1..=8` (~2=little, 3=normal, 6=a lot).
pub(crate) fn normalize_scroll_ticks(raw: i32) -> i32 {
    if raw <= 0 {
        3
    } else if raw >= 30 {
        ((raw + 75) / 150).clamp(1, 8)
    } else {
        raw.clamp(1, 8)
    }
}

/// Matches a window query against a live `WindowInfo`, handling both plain titles/process names
/// AND the `"Title (process)"` format printed in the compact DOM's `OPEN:` list
/// (e.g. `"Untitled - Paint (mspaint)"`, `"Remote Desktop Connection (mstsc)"`).
/// GeoGebra and Desmos turn typed text into a formula while it is being typed.
pub(super) fn formula_editor(snap: &UiSnapshot) -> bool {
    let title = snap.window.title.to_lowercase();
    let page = snap.nodes.iter().find(|n| n.role == "doc").and_then(|n| n.value.as_deref()).unwrap_or("").to_lowercase();
    ["geogebra", "desmos"].iter().any(|name| title.contains(name) || page.contains(name))
}

/// Picks the best screen `(x, y)` coordinate to receive a hardware scroll wheel event.
/// When no explicit `id`/`name`/`(x, y)` is passed (including instant `"scroll down"` voice
/// commands), automatically detects open popups/overlays/dropdowns (e.g. YouTube's right-anchored
/// Accounts menu, year picker dropdowns, or scrollable modal lists) so the wheel scrolls the
/// active popup instead of hitting the locked background page at `window.rect.center()`.
pub(crate) fn resolve_scroll_target_point(
    snap: &UiSnapshot,
    id: Option<&str>,
    name: Option<&str>,
    explicit_xy: Option<(i32, i32)>,
) -> Result<((i32, i32), &'static str)> {
    resolve_scroll_target_detailed(snap, id, name, explicit_xy, false, None)
        .map(|(pt, kind, _)| (pt, kind))
}

/// Extended D4.3 scroll target resolver that also returns the resolved panel bounding box,
/// honors a recently verified scroll panel, and refuses to fall back to `window_center` when
/// `require_panel_target` is true (e.g. `"scroll this list"` when the popup is unresolved).
pub(crate) fn resolve_scroll_target_detailed(
    snap: &UiSnapshot,
    id: Option<&str>,
    name: Option<&str>,
    explicit_xy: Option<(i32, i32)>,
    require_panel_target: bool,
    verified_panel: Option<(opendive_uia::Rect, (i32, i32))>,
) -> Result<((i32, i32), &'static str, opendive_uia::Rect)> {
    let win = snap.window.rect;
    let rail = snap.nodes.iter().find(|n| {
        matches!(n.automation_id.as_str(), "main-menu" | "navigation-rail" | "side-menu")
            && n.role == "menu" && !n.rect.is_empty()
    }).map(|n| n.rect);
    let in_rail = |n: &UiNode| rail.is_some_and(|r| {
        let (x, y) = n.center();
        x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
    });
    let chart_doc = snap.nodes.iter().find(|n| n.role == "doc" && !n.rect.is_empty()
        && (n.value.as_deref().is_some_and(|s| s.starts_with("https://studio.youtube.com/") && s.contains("/analytics"))
            || snap.nodes.iter().any(|c| matches!(c.role.as_str(), "chart" | "graph") && !c.rect.is_empty())));
    let gutter = |doc: &UiNode| {
        let r = doc.rect;
        let right = r.right.min(win.right);
        let top = r.top.max(win.top);
        let bottom = r.bottom.min(win.bottom);
        ((right - (r.width() / 32).clamp(16, 96), top + (bottom - top) / 4), "document_gutter", r)
    };
    if let Some(pt) = explicit_xy {
        // Recover the full live popup for explicit points rather than testing a synthetic patch.
        if let Ok((_, kind, rect)) = resolve_scroll_target_detailed(snap, None, None, None, true, None) {
            if pt.0 >= rect.left && pt.0 < rect.right && pt.1 >= rect.top && pt.1 < rect.bottom {
                return Ok((pt, kind, rect));
            }
        }
        if require_panel_target {
            return Err(anyhow!("panel_unresolved: previous panel no longer contains the target"));
        }
        if let Some(doc) = chart_doc {
            let (x,y) = doc.center();
            if (i64::from(pt.0) - i64::from(x)).abs() < 24 && (i64::from(pt.1) - i64::from(y)).abs() < 24 {
                return Ok(gutter(doc));
            }
        }
        let r = opendive_uia::Rect {
            left: pt.0 - 160,
            top: pt.1 - 160,
            right: pt.0 + 160,
            bottom: pt.1 + 160,
        };
        return Ok((pt, "coords", r));
    }
    if id.is_some() || name.is_some() {
        let node = snap
            .find_node(id, name)
            .ok_or_else(|| anyhow!("Scroll target missing"))?;
        if node.role == "doc" && chart_doc.is_some() && !require_panel_target {
            return Ok(gutter(node));
        }
        if require_panel_target && (node.role == "doc" || in_rail(node)) {
            return Err(anyhow!("panel_unresolved: expected a popup or scroller"));
        }
        return Ok((node.center(), "element", node.rect));
    }

    let win_w = win.width().max(1);
    let win_h = win.height().max(1);

    // 0. Recently verified panel for contextual follow-ups ("more down") when still inside window!
    if let Some((vrect, vpt)) = verified_panel {
        if !vrect.is_empty()
            && vpt.0 >= win.left
            && vpt.0 <= win.right
            && vpt.1 >= win.top
            && vpt.1 <= win.bottom
        {
            return Ok((vpt, "verified_panel", vrect));
        }
    }

    // 1. Explicit floating overlay/popup menu or dialog (e.g. dropdown list, Accounts popover)
    let overlay_nodes: Vec<&opendive_uia::UiNode> = snap
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.layer,
                Some(opendive_uia::UiLayer::Menu | opendive_uia::UiLayer::Dialog | opendive_uia::UiLayer::Sheet)
            ) && !in_rail(n) && !n.rect.is_empty()
                && n.rect.width() < (win_w * 85) / 100
        })
        .collect();
    if let Some(container) = overlay_nodes
        .iter()
        .filter(|n| n.rect.height() >= 80 && n.rect.width() >= 90)
        .max_by_key(|n| {
            (
                n.has_focus as i32,
                n.actions.contains(&opendive_uia::UiAction::Scroll) as i32,
                n.rect.width() * n.rect.height(),
            )
        })
    {
        return Ok((container.center(), "overlay", container.rect));
    }
    if overlay_nodes.len() >= 3 {
        let l = overlay_nodes.iter().map(|n| n.rect.left).min().unwrap_or(win.left);
        let t = overlay_nodes.iter().map(|n| n.rect.top).min().unwrap_or(win.top);
        let r = overlay_nodes.iter().map(|n| n.rect.right).max().unwrap_or(win.right);
        let b = overlay_nodes.iter().map(|n| n.rect.bottom).max().unwrap_or(win.bottom);
        if (b - t) >= 80 && (r - l) < (win_w * 75) / 100 {
            let rect = opendive_uia::Rect { left: l, top: t, right: r, bottom: b };
            return Ok((rect.center(), "overlay_menu", rect));
        }
    }

    if let Some(doc) = chart_doc.filter(|_| !require_panel_target && !snap.nodes.iter().any(|n|
        n.has_focus && matches!(n.role.as_str(), "list" | "menu" | "item" | "combo") && !in_rail(n))) {
        return Ok(gutter(doc));
    }

    // 2. Narrow scrollable sub-container (dropdown list, Accounts scroller, modal pane)
    let focused_pt = snap
        .nodes
        .iter()
        .find(|n| n.has_focus && !n.rect.is_empty())
        .map(|n| n.center());
    let mut scroll_containers: Vec<(&opendive_uia::UiNode, i32)> = snap
        .nodes
        .iter()
        .filter(|n| {
            n.actions.contains(&opendive_uia::UiAction::Scroll)
                && !n.rect.is_empty()
                && n.rect.width() >= 100
                && n.rect.height() >= 100
                && !in_rail(n)
                && n.rect.width() < (win_w * 78) / 100
        })
        .map(|n| {
            let contains_focus = focused_pt.is_some_and(|(fx, fy)| {
                fx >= n.rect.left && fx <= n.rect.right && fy >= n.rect.top && fy <= n.rect.bottom
            });
            let is_popup_role = matches!(n.role.as_str(), "list" | "menu" | "combo");
            let score = (contains_focus as i32) * 1000
                + (is_popup_role as i32) * 200
                + (n.rect.height() * 100 / win_h);
            (n, score)
        })
        .collect();
    scroll_containers.sort_by_key(|(_, sc)| std::cmp::Reverse(*sc));
    if let Some((best, _)) = scroll_containers.first() {
        return Ok((best.center(), "scrollable_panel", best.rect));
    }

    // 2b. Focused floating popup/group/dialog container (e.g. YouTube's "Accounts" switcher
    //     exposed as `group "Back Accounts ..." *FOCUS*` whose items are mostly `text` nodes
    //     rather than >=4 `menu`/`link` rows — MUST beat unfocused sidebars like YouTube's Guide!).
    let top_chrome_cutoff = win.top + 92;
    let max_popup_w = ((win_w * 35) / 100).clamp(460, 720);
    if let Some(foc_popup) = snap
        .nodes
        .iter()
        .filter(|n| {
            n.has_focus
                && !n.rect.is_empty()
                && !in_rail(n)
                && matches!(n.role.as_str(), "group" | "dialog" | "menu" | "list" | "pane")
                && n.rect.top >= top_chrome_cutoff
                && n.rect.width() >= 180
                && n.rect.width() <= max_popup_w + 120
                && n.rect.height() >= 180
        })
        .min_by_key(|n| (n.rect.width() as i64) * (n.rect.height() as i64))
    {
        return Ok((foc_popup.center(), "focused_popup", foc_popup.rect));
    }

    // 3. Narrow floating vertical popup column (e.g. YouTube's "Accounts" channel switcher where
    //    Chromium exposes stacked `menu`/`item`/`link`/`btn` rows without advertising `UiLayer::Menu`
    //    or `ScrollPattern`).
    //    D4.3 CRITICAL: Keep `has_focus` STRICTLY above `menu_role` and `count` so a focused popup
    //    ALWAYS beats a denser inset sidebar regardless of left/right monitor layout!
    let popup_rows: Vec<&opendive_uia::UiNode> = snap
        .nodes
        .iter()
        .filter(|n| {
            matches!(n.role.as_str(), "menu" | "item" | "link" | "btn")
                && !n.rect.is_empty()
                && !in_rail(n)
                && n.rect.top >= top_chrome_cutoff
                && n.rect.width() >= 90
                && n.rect.width() <= max_popup_w
                && n.rect.height() >= 20
                && n.rect.height() <= 140
        })
        .collect();
    // (has_focus, has_menu_role, count, l, t, r, b)
    let mut best_cluster: Option<(bool, bool, usize, i32, i32, i32, i32)> = None;
    for anchor in &popup_rows {
        let mut count = 0usize;
        let mut l = anchor.rect.left;
        let mut r = anchor.rect.right;
        let mut t = anchor.rect.top;
        let mut b = anchor.rect.bottom;
        let mut has_focus = anchor.has_focus;
        let mut has_menu_role = anchor.role == "menu";
        for other in &popup_rows {
            if (other.rect.left - anchor.rect.left).abs() <= 48
                && (other.rect.right - anchor.rect.right).abs() <= 64
            {
                count += 1;
                l = l.min(other.rect.left);
                r = r.max(other.rect.right);
                t = t.min(other.rect.top);
                b = b.max(other.rect.bottom);
                has_focus |= other.has_focus;
                has_menu_role |= other.role == "menu";
            }
        }
        let span_h = b - t;
        let span_w = r - l;
        // Exclude unfocused flush-left navigation sidebars; focused columns are ALWAYS eligible
        // even when mirrored onto the left side of the window!
        let is_unfocused_left_edge = l <= win.left + 32 && !has_focus && !has_menu_role;
        if count >= 4 && span_h >= 160 && span_w <= max_popup_w + 40 && !is_unfocused_left_edge {
            let key = (has_focus, has_menu_role, count);
            let take = match best_cluster {
                None => true,
                Some((bf, bm, bc, ..)) => key > (bf, bm, bc),
            };
            if take {
                best_cluster = Some((has_focus, has_menu_role, count, l, t, r, b));
            }
        }
    }
    if let Some((_, _, _, l, t, r, b)) = best_cluster {
        let rect = opendive_uia::Rect { left: l, top: t, right: r, bottom: b };
        return Ok((rect.center(), "popup_column", rect));
    }

    // 4. Focused control inside a dropdown/list below the top bar
    if let Some(foc) = snap.nodes.iter().find(|n| {
        n.has_focus
            && !n.rect.is_empty()
            && !in_rail(n)
            && n.rect.top > top_chrome_cutoff
            && matches!(n.role.as_str(), "menu" | "list" | "item" | "combo")
    }) {
        return Ok((foc.center(), "focused_list", foc.rect));
    }

    if require_panel_target {
        return Err(anyhow!(
            "panel_unresolved: active list or popup could not be resolved; refusing to scroll window center"
        ));
    }

    Ok((win.center(), "window_center", win))
}

#[cfg(any(windows, target_os = "linux"))]
pub(super) fn independent_target(nodes: &[UiNode], x: i32, y: i32) -> Result<Option<&UiNode>> {
    use opendive_uia::UiAction;
    let mut candidates = nodes.iter().filter(|node| node.rect.contains_point(x, y)
        && (node.is_protected || node.role == "edit" || node.actions.iter().any(|a|
            matches!(a, UiAction::Invoke | UiAction::Select | UiAction::Toggle))));
    anyhow::ensure!(!candidates.clone().any(|n| !n.is_enabled || n.is_protected),
        "Protected or disabled target");
    let Some(target) = candidates.clone().min_by_key(|n| n.rect.area()) else { return Ok(None) };
    anyhow::ensure!(!candidates.any(|n| n.id != target.id && n.rect.area() == target.rect.area()),
        "Ambiguous controls under the agent cursor");
    Ok(Some(target))
}
