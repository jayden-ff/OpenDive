use super::*;
#[cfg(target_os = "macos")]
#[tokio::test]
async fn inspect_reports_missing_accessibility_permission() {
    if opendive_uia::ax::trusted() { return; }
    let uia = opendive_uia::UiaEngine::start().unwrap();
    let executor = super::ToolExecutor::new(uia, None, opendive_cursor::AppCatalog::new_indexed());
    let result = executor.execute("inspect", &serde_json::json!({}), None, &Default::default()).await;
    assert!(result.err().unwrap().to_string().contains("Accessibility permission is off"));
}

#[test]
fn app_control_reaches_the_app_and_reports_when_it_cannot() {
    let hub = SteeringHub::new();
    let hide = serde_json::json!({"action": "hide_notch"});
    assert!(app_control(&hide, Some(&hub)).is_err(), "nothing is listening");
    let mut app = hub.subscribe_app_commands();
    assert_eq!(app_control(&hide, Some(&hub)).unwrap(), "Hid the notch.");
    assert_eq!(app.try_recv().unwrap(), AppCommand::HideNotch);
    assert!(app_control(&serde_json::json!({"action": "start_listening"}), Some(&hub)).is_err());
    assert!(app_control(&hide, None).is_err());
}

#[test]
fn action_captions_do_not_echo_typed_text_clipboard_or_url_secrets() {
    use super::action_caption;
    let args = serde_json::json!({
        "url": "https://user:secret@www.example.com/private?token=key",
        "text": "secret", "paste": true, "direction": "down"
    });
    assert_eq!(action_caption("open_url", &args), "Opening example.com");
    assert_eq!(action_caption("type_text", &args), "Typing");
    assert_eq!(action_caption("clipboard_write", &args), "Pasting");
    assert_eq!(action_caption("scroll", &args), "Scrolling down");
}


use opendive_uia::{Rect, WindowInfo};

#[test]
fn blender_and_canvas_apps_compute_viewport_hover_center() {
    let mut snap = UiSnapshot::default();
    snap.window = WindowInfo {
        hwnd: 1,
        title: "Blender 4.2".into(),
        process_name: "blender.exe".into(),
        rect: Rect { left: 0, top: 0, right: 2000, bottom: 1000 },
        is_foreground: true,
        ..Default::default()
    };
    assert_eq!(viewport_hover_point(&snap), Some((840, 460)));

    snap.window.title = "Main: Excalidraw Whiteboard".into();
    snap.window.process_name = "Dia.exe".into();
    assert_eq!(viewport_hover_point(&snap), Some((1000, 500)));

    snap.window.title = "Untitled - Notepad".into();
    snap.window.process_name = "Notepad.exe".into();
    assert_eq!(viewport_hover_point(&snap), None);
}

#[test]
fn parses_blender_middle_and_modifier_viewport_drags() {
    let mut snap = UiSnapshot::default();
    snap.window = WindowInfo {
        hwnd: 1,
        title: "Blender 5.3".into(),
        process_name: "blender.exe".into(),
        rect: Rect { left: 0, top: 0, right: 2000, bottom: 1000 },
        is_foreground: true,
        ..Default::default()
    };

    // Omitting from_x/from_y in Blender with dx/dy auto-targets 3D viewport center + MMB relative orbit!
    let orbit = parse_drag_request(
        &serde_json::json!({"dx": 240, "dy": -60}),
        Some(&snap),
    )
    .unwrap();
    assert_eq!((orbit.fx, orbit.fy), (840, 460));
    assert_eq!((orbit.tx, orbit.ty), (1080, 400));
    assert_eq!(orbit.button, MouseButton::Middle);
    assert!(orbit.relative);
    assert_eq!(orbit.hold_ms, Some(36));

    // Shift + Middle pan
    let pan = parse_drag_request(
        &serde_json::json!({"button": "middle", "modifiers": "shift", "dx": -150, "dy": 80}),
        Some(&snap),
    )
    .unwrap();
    assert_eq!(pan.button, MouseButton::Middle);
    assert_eq!(pan.modifiers.as_deref(), Some("shift"));
    assert!(pan.relative);

    // Explicit Left drag on Blender's XYZ Navigation Gizmo keeps exact coords with 36ms hold!
    let gizmo = parse_drag_request(
        &serde_json::json!({"from_x": 1480, "from_y": 170, "to_x": 1360, "to_y": 210}),
        Some(&snap),
    )
    .unwrap();
    assert_eq!(gizmo.button, MouseButton::Left);
    assert!(!gizmo.relative);
    assert_eq!(gizmo.hold_ms, Some(36));
    assert_eq!(gizmo.step_ms, Some(8));
}

#[test]
fn guards_against_targeting_own_bua_dive_window_or_app() {
    assert!(is_self_target_query("OpenDive"));
    assert!(is_self_target_query("opendive.exe"));
    assert!(is_self_target_query("opendive"));
    assert!(!is_self_target_query("Dia"));
    assert!(!is_self_target_query("WhatsApp"));

    // Smart open_url reuse detects root app URLs vs search/creation/deep URLs
    assert_eq!(
        reusable_tab_query_for_url("https://web.whatsapp.com/", &serde_json::json!({})).as_deref(),
        Some("whatsapp")
    );
    assert_eq!(
        reusable_tab_query_for_url("https://excalidraw.com/", &serde_json::json!({})).as_deref(),
        Some("excalidraw")
    );
    assert!(reusable_tab_query_for_url(
        "https://web.whatsapp.com/",
        &serde_json::json!({"new_tab": true})
    )
    .is_none());
    assert!(reusable_tab_query_for_url(
        "https://www.youtube.com/results?search_query=lofi",
        &serde_json::json!({})
    )
    .is_none());
    assert!(reusable_tab_query_for_url("https://docs.new", &serde_json::json!({})).is_none());
}

#[test]
fn recognizes_chromium_and_electron_scroll_hosts() {
    assert!(is_chromium_or_browser("Dia.exe"));
    assert!(is_chromium_or_browser("chrome.exe"));
    assert!(is_chromium_or_browser("T3 Code.exe"));
    assert!(!is_chromium_or_browser("explorer.exe"));
}

#[test]
fn parses_draw_strokes_shapes_and_uia_highlight_annotations() {
    let strokes = parse_draw_strokes_args(&serde_json::json!({
        "shapes": [
            {"type": "circle", "cx": 500, "cy": 500, "rx": 60},
            {"type": "star", "cx": 700, "cy": 400, "r_outer": 40, "tips": 5}
        ],
        "strokes": [[[100, 100], [140, 80], [180, 100]]]
    }))
    .unwrap();
    assert_eq!(strokes.len(), 3);

    let mut snap = UiSnapshot::default();
    snap.nodes.push(UiNode {
        id: "e18".into(),
        role: "item".into(),
        name: "setup.exe".into(),
        automation_id: String::new(),
        value: None,
        state: None,
        rect: Rect { left: 400, top: 320, right: 640, bottom: 348 },
        actions: vec![opendive_uia::UiAction::Invoke],
        has_focus: false,
        is_enabled: true,
        runtime_id: Vec::new(),
        ..Default::default()
    });
    let ann = parse_annotation_args(
        &serde_json::json!({"id": "e18", "color": "green", "label": "setup.exe is here", "arrow": true}),
        Some(&snap),
        None,
    )
    .unwrap();
    assert_eq!(ann.len(), 2); // Box + pointer Arrow!

    let reg = parse_region_scope(&serde_json::json!({"name": "setup.exe"}), Some(&snap)).unwrap();
    assert!(matches!(reg, ScreenshotScope::Region { left: 384, top: 304, .. }));
}

#[test]
fn evaluates_parsed_dom_watch_predicates_for_appear_gone_change_and_chat_reply() {
    let mk_node = |id: &str, role: &str, name: &str, val: Option<&str>| UiNode {
        id: id.into(),
        role: role.into(),
        name: name.into(),
        automation_id: String::new(),
        value: val.map(|s| s.into()),
        state: None,
        rect: Rect::default(),
        actions: vec![],
        has_focus: false,
        is_enabled: true,
        runtime_id: vec![],
        ..Default::default()
    };

    let mut round = UiSnapshot::default();
    let alternatives = serde_json::json!({"wait_for_button":["DESCEND ▼","SURFACE ▲"]});
    let spec = parse_dom_watch_spec(&alternatives, None).unwrap();
    round.nodes.push(mk_node("e1", "text", "SURFACE ▲", None));
    round.nodes.push(mk_node("e2", "btn", "DESCEND ▼", None));
    round.nodes[1].is_enabled = false;
    assert!(eval_dom_watch_predicate(&spec, &round, None).is_none());
    round.nodes.push(mk_node("e3", "btn", "SURFACE ▲", None));
    assert!(eval_dom_watch_predicate(&spec, &round, None).unwrap().contains("e3"));
    round.nodes[1].is_enabled = true;
    assert!(eval_dom_watch_predicate(&spec, &round, None).is_none());

    // 1. wait_for: triggers exact moment "DESCEND" button appears
    let mut s1 = UiSnapshot::default();
    s1.nodes.push(mk_node("e1", "text", "RARE · 60", None));
    let spec_appear = parse_dom_watch_spec(&serde_json::json!({"wait_for": "DESCEND"}), Some(&s1)).unwrap();
    assert!(eval_dom_watch_predicate(&spec_appear, &s1, Some(&s1)).is_none());
    let mut s2 = s1.clone();
    s2.nodes.push(mk_node("e2", "btn", "DESCEND ▼", None));
    assert!(eval_dom_watch_predicate(&spec_appear, &s2, Some(&s1)).is_some());

    // 2. wait_gone: triggers exact moment countdown disappears
    let mut c1 = UiSnapshot::default();
    c1.nodes.push(mk_node("e1", "text", "descending · the clock starts in 2", None));
    let spec_gone = parse_dom_watch_spec(&serde_json::json!({"wait_gone": "clock starts in"}), Some(&c1)).unwrap();
    assert!(eval_dom_watch_predicate(&spec_gone, &c1, Some(&c1)).is_none());
    let c2 = UiSnapshot::default();
    assert!(eval_dom_watch_predicate(&spec_gone, &c2, Some(&c1)).is_some());

    // 3. watch_id + current_value: triggers exact moment score changes from 205 -> 290
    let mut g1 = UiSnapshot::default();
    g1.nodes.push(mk_node("e28", "text", "205", None));
    let spec_chg = parse_dom_watch_spec(
        &serde_json::json!({"watch_id": "e28", "current_value": "205"}),
        Some(&g1),
    )
    .unwrap();
    assert!(eval_dom_watch_predicate(&spec_chg, &g1, Some(&g1)).is_none());
    let mut g2 = UiSnapshot::default();
    g2.nodes.push(mk_node("e28", "text", "290", None));
    assert!(eval_dom_watch_predicate(&spec_chg, &g2, Some(&g1)).is_some());

    // 4. watch_text: chat reply triggers exact moment new message arrives after our last text
    let mut chat1 = UiSnapshot::default();
    chat1.nodes.push(mk_node("e10", "text", "Hey what's up", None));
    let spec_chat = parse_dom_watch_spec(&serde_json::json!({"watch_text": "Hey what's up"}), Some(&chat1)).unwrap();
    assert!(eval_dom_watch_predicate(&spec_chat, &chat1, Some(&chat1)).is_none());
    let mut chat2 = chat1.clone();
    chat2.nodes.push(mk_node("e11", "text", "Yo not much, you?", None));
    let hit = eval_dom_watch_predicate(&spec_chat, &chat2, Some(&chat1)).unwrap();
    assert!(hit.contains("Yo not much, you?"));

    // 5. Word-boundary guard: wait_gone "RARE" MUST NOT be blocked by "▼ rarer answers sink deeper ▼"!
    let mut r_snap = UiSnapshot::default();
    r_snap.nodes.push(mk_node("e22", "text", "▼ rarer answers sink deeper ▼", None));
    let spec_rare = parse_dom_watch_spec(&serde_json::json!({"wait_gone": "RARE"}), Some(&r_snap)).unwrap();
    assert!(eval_dom_watch_predicate(&spec_rare, &r_snap, Some(&r_snap)).is_some());

    // 6. Multi-target pipe/array wait_for ("DESCEND|SURFACE")
    let mut sf_snap = UiSnapshot::default();
    sf_snap.nodes.push(mk_node("e34", "btn", "SURFACE ▲", None));
    let spec_multi = parse_dom_watch_spec(
        &serde_json::json!({"wait_for": "DESCEND|SURFACE"}),
        Some(&s1),
    )
    .unwrap();
    assert!(eval_dom_watch_predicate(&spec_multi, &sf_snap, Some(&s1)).is_some());
}

#[test]
fn scroll_auto_targets_youtube_accounts_popup_and_dropdown_overlays() {
    let mut snap = UiSnapshot::default();
    snap.window = WindowInfo {
        hwnd: 1,
        title: "YouTube - Dia".into(),
        process_name: "Dia.exe".into(),
        rect: Rect { left: 0, top: 0, right: 1920, bottom: 1080 },
        is_foreground: true,
        ..Default::default()
    };
    // Simulate YouTube's right-anchored Accounts channel list popup (x=1420..1760)
    for (i, label) in [
        "Ali Sharjeel @AwesomeAliTV",
        "GameSome @GameSomeTV",
        "Calrunner @calrunnerr",
        "Algorizz @Algorizz",
        "Ideali @idealii",
        "MinuteTale @MinuteTale.",
    ]
    .iter()
    .enumerate()
    {
        let top = 180 + (i as i32) * 68;
        snap.nodes.push(opendive_uia::UiNode {
            id: format!("e{}", i + 10),
            role: "item".into(),
            name: (*label).into(),
            rect: Rect { left: 1420, top, right: 1760, bottom: top + 60 },
            is_enabled: true,
            ..Default::default()
        });
    }
    let (pt, kind) = resolve_scroll_target_point(&snap, None, None, None).unwrap();
    assert_eq!(kind, "popup_column");
    assert!(pt.0 >= 1420 && pt.0 <= 1760, "expected scroll inside right popup, got {:?}", pt);
    assert!(pt.1 >= 180 && pt.1 <= 620, "expected scroll vertically centered in popup, got {:?}", pt);

    // Explicit (x, y) overrides auto-detection
    let (xy_pt, xy_kind) = resolve_scroll_target_point(&snap, None, None, Some((300, 400))).unwrap();
    assert_eq!((xy_pt, xy_kind), ((300, 400), "coords"));

    // Explicit UiLayer::Menu dropdown overlay takes top priority
    let mut dd = snap.clone();
    dd.nodes.push(opendive_uia::UiNode {
        id: "e50".into(),
        role: "list".into(),
        name: "Year".into(),
        rect: Rect { left: 420, top: 240, right: 620, bottom: 520 },
        layer: Some(opendive_uia::UiLayer::Menu),
        actions: vec![opendive_uia::UiAction::Scroll],
        is_enabled: true,
        ..Default::default()
    });
    let (dd_pt, dd_kind) = resolve_scroll_target_point(&dd, None, None, None).unwrap();
    assert_eq!(dd_kind, "overlay");
    assert_eq!(dd_pt, (520, 380));
}

#[test]
fn cursor_only_tracks_spatial_actions() {
    for tool in [
        "screenshot", "snippet", "inspect", "watch_dom", "wait", "read_file", "list_apps",
        "list_windows", "memory_search", "clipboard_read",
    ] {
        assert_eq!(tool_cue(tool), ToolCue::Passive, "{tool}");
    }
    for tool in ["hotkey", "press", "hold_key", "key", "type_text", "press_key", "keypress", "escape"] {
        assert_eq!(tool_cue(tool), ToolCue::Keyboard, "{tool}");
    }
    for tool in ["open_app", "open_url", "window_control", "clipboard_write", "unknown"] {
        assert_eq!(tool_cue(tool), ToolCue::Status, "{tool}");
    }
    for tool in ["click", "click_number", "drag_drop", "annotate_screen", "toggle", "scroll", "highlight", "drag", "draw_strokes"] {
        assert_eq!(tool_cue(tool), ToolCue::Spatial, "{tool}");
    }
}

#[test]
fn keeps_an_oversized_sketch_inside_blank_paper() {
    let mut args = serde_json::json!({"strokes":[[[100,100],[1500,500]]],"smooth":false});
    fit_paper(&mut args, [800,600,1800,1200]);
    let points = parse_draw_strokes_args(&args).unwrap();
    assert!(points[0].iter().all(|&(x,y)| x>800 && x<1800 && y>600 && y<1200));
    assert_eq!(points[0][0].0+points[0][1].0,2600);
}

#[test]
fn browser_focus_filters_drag_helpers_and_process_substrings() {
    let mut main = WindowInfo {
        hwnd: 1, title: "Main: Repo".into(), process_name: "Dia".into(),
        rect: opendive_uia::Rect { left: 0, top: 0, right: 1200, bottom: 800 },
        ..Default::default()
    };
    let helper = WindowInfo { title: "Dia New Window Drag Destination".into(),
        hwnd: 2, is_foreground: true, ..main.clone() };
    let other = WindowInfo { process_name: "Obsidian".into(), ..main.clone() };
    assert!(best_browser_window(vec![other, helper.clone()]).is_none());
    main.is_minimized = true;
    assert_eq!(best_browser_window(vec![helper, main]).unwrap().hwnd, 1);
}

#[test]
fn window_matches_query_handles_open_list_process_suffixes() {
    let paint = WindowInfo {
        hwnd: 10,
        title: "Untitled - Paint".into(),
        process_name: "mspaint.exe".into(),
        ..Default::default()
    };
    let rdp = WindowInfo {
        hwnd: 11,
        title: "Remote Desktop Connection".into(),
        process_name: "mstsc.exe".into(),
        ..Default::default()
    };
    assert!(window_matches_query(&paint, "untitled - paint (mspaint)"));
    assert!(window_matches_query(&paint, "paint (mspaint.exe)"));
    assert!(window_matches_query(&paint, "paint"));
    assert!(!window_matches_query(&paint, "untitled - paint (chrome)"));
    assert!(window_matches_query(&rdp, "remote desktop connection (mstsc)"));
    assert!(window_matches_query(&rdp, "mstsc"));
}

#[test]
fn studio_rail_is_not_a_popup_and_document_center_avoids_chart() {
    use opendive_uia::{Rect, UiLayer};
    let mut s = UiSnapshot::default();
    s.window.rect = Rect {left:0,top:0,right:3072,bottom:1824};
    s.nodes.push(UiNode { role:"menu".into(), automation_id:"main-menu".into(),
        layer:Some(UiLayer::Menu), rect:Rect {left:500,top:600,right:890,bottom:1416}, ..Default::default() });
    s.nodes.push(UiNode {id:"e16".into(),role:"doc".into(),has_focus:true,
        value:Some("https://studio.youtube.com/video/abc/analytics/hub".into()),
        rect:Rect {left:448,top:104,right:3072,bottom:1800}, ..Default::default() });
    for (id,point) in [(None,None),(Some("e16"),None),(None,Some((1760,952)))] {
        let ((x,_),kind) = resolve_scroll_target_point(&s,id,None,point).unwrap();
        assert_eq!(kind, "document_gutter");
        assert!(x > 2900 && x < 3072);
    }
    assert!(resolve_scroll_target_detailed(&s,None,None,None,true,None).is_err());
}

#[test]
fn scroll_ticks_normalize_pixel_values_and_clamp_overshooting_notches() {
    assert_eq!(normalize_scroll_ticks(0), 3);
    assert_eq!(normalize_scroll_ticks(2), 2);
    assert_eq!(normalize_scroll_ticks(3), 3);
    assert_eq!(normalize_scroll_ticks(6), 6);
    assert_eq!(normalize_scroll_ticks(15), 8);
    // Pixel-style LLM amounts (>= 30) convert smoothly (~150px/notch) instead of scrolling 10 pages!
    assert_eq!(normalize_scroll_ticks(300), 2);
    assert_eq!(normalize_scroll_ticks(500), 3);
    assert_eq!(normalize_scroll_ticks(650), 4);
    assert_eq!(normalize_scroll_ticks(2000), 8);
}

#[test]
fn annotate_screen_parses_rect_arrays_inherits_top_color_and_blocks_wrong_monitor_coords() {
    let mut upper_win = UiSnapshot::default();
    upper_win.window.rect = opendive_uia::Rect {
        left: -381,
        top: -2171,
        right: 3481,
        bottom: -61,
    };

    // Gemini-style `rect: [x1, y1, x2, y2]` with top-level color inheritance
    let tr = ShotTransform {
        orig_left: -381,
        orig_top: -2171,
        orig_width: 3862,
        orig_height: 2110,
        img_width: 854,
        img_height: 467,
    };
    let args = serde_json::json!({
        "color": "#ffaa00",
        "items": [{"label": "Releases (6)", "rect": [2210, -960, 2620, -760]}]
    });
    let parsed = parse_annotation_args(&args, Some(&upper_win), Some(tr)).unwrap();
    assert_eq!(parsed.len(), 1);
    match &parsed[0] {
        AnnotationItem::Box { x, y, width, height, color, label, .. } => {
            assert_eq!((*x, *y, *width, *height), (2210, -960, 410, 200));
            assert_eq!(color.as_deref(), Some("#ffaa00"));
            assert_eq!(label.as_deref(), Some("Releases (6)"));
        }
        other => panic!("expected Box, got {other:?}"),
    }

    // Zero-math `img_rect` converts exact 480p image pixels -> exact upper-monitor screen coords!
    let img_args = serde_json::json!({
        "img_rect": [570, 270, 665, 318],
        "label": "Releases"
    });
    let img_parsed = parse_annotation_args(&img_args, Some(&upper_win), Some(tr)).unwrap();
    match &img_parsed[0] {
        AnnotationItem::Box { x, y, width, height, .. } => {
            assert_eq!((*x, *y, *width, *height), (2197, -951, 429, 217));
        }
        other => panic!("expected Box, got {other:?}"),
    }
    assert_eq!(extract_annotation_uia_keyword("Releases (6)").as_deref(), Some("Releases"));
    assert_eq!(extract_annotation_uia_keyword("Releases section").as_deref(), Some("Releases"));

    // Wrong-monitor unconverted positive coords on upper monitor MUST be rejected
    let oob = serde_json::json!({
        "items": [{"label": "1 star", "x": 608, "y": 55, "width": 61, "height": 17}]
    });
    assert!(parse_annotation_args(&oob, Some(&upper_win), Some(tr)).is_err());
}

#[test]
fn foveated_crop_clamps_to_negative_multi_monitor_and_edge_bounds() {
    // Upper-right negative-Y monitor [1920, -1080 .. 3840, 0]
    let mon = (1920, -1080, 3840, 0);
    // Near top-left corner: must stay strictly inside window bounds
    let tl = compute_foveated_crop((1960, -1050), mon, 448);
    assert_eq!(tl, (1920, -1080, 2368, -632));
    // Near bottom-right corner: must not spill past bottom or right
    let br = compute_foveated_crop((3810, -20), mon, 448);
    assert_eq!(br, (3392, -448, 3840, 0));
    // Center point: exact 448x448 tile around center
    let mid = compute_foveated_crop((2880, -540), mon, 448);
    assert_eq!(mid, (2656, -764, 3104, -316));
}

#[test]
#[cfg(any(windows, target_os = "linux"))]
fn independent_click_respects_hit_bounds_and_protection() {
    let button = UiNode {
        id: "button".into(), actions: vec![opendive_uia::UiAction::Invoke],
        is_enabled: true, rect: opendive_uia::Rect { left: 10, top: 20, right: 90, bottom: 60 },
        ..Default::default()
    };
    let mut nodes = vec![button.clone()];
    assert_eq!(independent_target(&nodes, 20, 30).unwrap().unwrap().id, "button");
    assert!(independent_target(&nodes, 9, 30).unwrap().is_none());
    nodes.push(UiNode { id: "other".into(), ..button });
    assert!(independent_target(&nodes, 20, 30).is_err());
    nodes[1].rect.right = 40;
    nodes[1].is_protected = true;
    assert!(independent_target(&nodes, 20, 30).is_err());
}
