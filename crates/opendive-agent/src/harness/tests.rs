use super::*;
#[test]
fn an_answer_in_plain_words_counts() {
    assert!(plain_answer("What is this? Look at my cursor", "That is the weather widget of Windows.").is_some());
    for raw in ["", "Let me open the page first.", "{\"steps\":[", "Sure!", "I'll click it now for you"] {
        assert!(plain_answer("what is this", raw).is_none(), "{raw}");
    }
    assert!(plain_answer("open Paint", "That is a drawing program.").is_none());
}

#[test]
fn readiness_and_status_are_distinct() {
    assert!(super::ready_reply(r#"{"done":"READY"}"#));
    assert!(!super::ready_reply(r#"{"tool":"click","args":{}}"#));
    assert!(!super::ready_reply("not ready"));
    assert!(super::model_error("dns error", "Test").contains("Network"));
    assert!(!super::model_error("quota exceeded", "Test").contains("Network"));
    assert!(super::model_error("invalid model", "Test").contains("Settings"));
    assert_eq!(super::public_plan(r#"{"thought":"Choose shapes","steps":["#).as_deref(),Some("Choose shapes"));
    assert!(super::public_plan(r#"{"thought":"Choos"#).is_none());
}

#[test]
fn a_missing_canvas_report_is_not_success() {
    assert!(super::drawing_request("Open paint? And draw a Lamborghini"));
    assert!(!super::drawing_request("Open the drawer"));
    for goal in ["deschide Paint și desenează-mi o casă.", "Desenează o casă 3D în Paint.", "Nu ai desenat o casă 3D, ci una 2D.", "Poți să-mi desenezi un copac?"] {
        assert!(super::drawing_request(goal), "{goal}");
    }
    for goal in ["Închide Paint.", "Salvează desenul", "caută pe YouTube o muzică plăcută."] {
        assert!(!super::drawing_request(goal) && !super::drawing_follow_up(goal), "{goal}");
    }
    for goal in ["Mai încearcă odată.", "Nu, vreau o casă 3D.", "Colorează acoperișul cu roșu"] {
        assert!(super::drawing_follow_up(goal), "{goal}");
    }
    assert!(super::is_clarification_or_incomplete(
        "Paint is open, but I can’t draw on its canvas with the tools available in this session."));
}

#[test]
fn quota_notices_keep_the_reset_time_and_drop_the_upsell() {
    let warning = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h13m56s.";
    assert_eq!(super::provider_limit(warning, "Antigravity").unwrap(),
        "Antigravity quota reached. Resets in 1h13m56s. Switch providers or retry later.");
    assert!(super::provider_limit("HTTP 429 Too Many Requests", "API").is_some());
    assert!(super::provider_limit("invalid JSON", "API").is_none());
}

#[test]
fn answers_can_be_read_while_they_arrive() {
    let part = super::partial_answer;
    assert_eq!(part(r#"{"done":"Red, gre"#).as_deref(), Some("Red, gre"));
    assert_eq!(part("```json\n{ \"thought\": \"Say \\\"done\\\"\", \"done\" : \"Red").as_deref(), Some("Red"));
    assert_eq!(part(r#"{"done":"Say \"hi\" now"}"#).as_deref(), Some("Say \"hi\" now"));
    // Escapes cut in half.
    assert_eq!(part(r#"{"done":"One line\"#).as_deref(), Some("One line"));
    assert_eq!(part(r#"{"done":"Smile \ud83d\ude"#).as_deref(), Some("Smile "));
    // No answer yet, or a claim about steps that have not run.
    for raw in [r#"{"quiet":true,"done":"Opened GitHub"}"#, "", "{", r#"{"do"#, r#"{"done":"#, r#"{"done":""#, r#"{"done":"..."#, r#"{"thought":"The done"#,
        r#"{"tool":"click","args":{"done":"x"}}"#,
        r#"{"steps":[{"tool":"done","args":{"summary":"Opened it"}}]}"#] {
        assert_eq!(part(raw), None, "{raw}");
    }
    // Every prefix of a full answer only ever adds to what is on screen.
    let full = r#"{"thought":"x","done":"Caf\u00e9 \ud83d\ude00 costs \"5\"\nBye"}"#;
    let mut last = String::new();
    for (i, _) in full.char_indices() {
        if let Some(now) = part(&full[..i]) {
            assert!(now.starts_with(&last), "{last:?} -> {now:?}");
            last = now;
        }
    }
    assert_eq!(last, "Café 😀 costs \"5\"\nBye");

    let mut live = super::LiveStatus { draft_text: last, ..Default::default() };
    live.publish_reply("Done");
    assert!(live.draft_text.is_empty());
}

#[test]
fn confirmations_that_mention_a_problem_are_shown() {
    for text in ["Opened GitHub", "Switched to Notes.", "Opened https://github.com", "Paused the video"] {
        assert!(!super::mentions_problem(text), "{text}");
    }
    for text in ["Opened Chrome, but the page is blank", "Chrome launched, but I can’t confirm the window",
        "Opened Safari instead", "Accessibility permission missing", "Opened it; sign-in failed", "Page not found"] {
        assert!(super::mentions_problem(text), "{text}");
    }
    let mut live = super::LiveStatus { output_quiet: true, ..Default::default() };
    live.publish_reply("42");
    assert!(!live.output_quiet, "a new reply is shown unless marked");
}

#[test]
fn compact_caption_is_short_lived_and_does_not_echo_payloads() {
    let mut live = super::LiveStatus { running: true, ..Default::default() };
    live.begin_tool("type_text", &serde_json::json!({"text":"private input"}));
    assert_eq!(live.compact_tool().unwrap().1, "Typing");
    live.begin_tool("screenshot", &serde_json::Value::Null);
    live.tool_text = "Captured (124ms)".into();
    assert_eq!(live.compact_tool().unwrap().1, "Capturing screen");
    live.activity = super::Activity::Thinking;
    assert!(live.compact_tool().is_some());
    live.tool_caption.as_mut().unwrap().1 -= std::time::Duration::from_secs(1);
    assert!(live.compact_tool().is_none());
    live.running = false;
    assert!(live.compact_tool().is_none());
}

#[test]
fn activity_and_reply_clock_are_independent() {
    let mut live = super::LiveStatus::default();
    live.begin_tool("open_url", &serde_json::Value::Null);
    assert_eq!(live.activity, super::Activity::Acting);
    live.publish_reply("Opened");
    let clock = live.output_clock.clone();
    assert!(chrono::NaiveTime::parse_from_str(&clock, "%H:%M:%S").is_ok());
    live.begin_tool("watch_dom", &serde_json::Value::Null);
    assert_eq!(live.activity, super::Activity::Watching);
    assert_eq!(live.output_clock, clock);
    assert_eq!(live.output_text, "Opened");
    #[cfg(target_os = "linux")]
    {
        for tool in ["hotkey", "press_key", "hold_key", "type_text"] {
            live.begin_tool("click", &serde_json::Value::Null);
            live.begin_tool(tool, &serde_json::json!({"keys":"space"}));
            assert!(live.tool_text.is_empty() && live.action_flash.is_none(), "{tool}");
        }
        for tool in [
            "inspect", "screenshot", "snippet", "wait", "watch_dom", "list_windows",
            "list_apps", "list_files", "read_file", "memory_search", "memory_read", "clipboard_read",
        ] {
            live.begin_tool("click", &serde_json::Value::Null);
            assert!(live.action_flash.is_some());
            live.begin_tool(tool, &serde_json::Value::Null);
            assert!(live.tool_text.is_empty() && live.action_flash.is_none(), "{tool}");
            assert!(matches!(live.activity, Activity::Reading | Activity::Watching), "{tool}");
            assert_eq!(live.output_text, "Opened");
        }
    }
    live.begin_tool("screenshot", &serde_json::Value::Null);
    assert_eq!(live.activity, super::Activity::Reading);
}



#[test]
fn merges_multi_clause_voice_instructions_without_erasing_earlier_clauses() {
    let m1 = merge_voice_clauses("Niko Omilana", "And play his most popular video");
    let m2 = merge_voice_clauses(&m1, "And comment Good video.");
    assert_eq!(m2, "Niko Omilana. And play his most popular video. And comment Good video.");
    assert!(is_explicit_correction("Actually open Spotify instead"));
    assert!(!is_explicit_correction("And play his most popular video"));
    // Redirecting keeps what it is about.
    let said = |text: &str, utterance| SteerEvent { text: text.into(), word_count: text.split_whitespace().count(), is_final: true, session: Some(1), utterance: Some(utterance), ..SteerEvent::text_final(text, 1) };
    let mut input = said("Klick auf das erste Video", 1);
    let mut before = String::new();
    apply_cumulative_voice_update(&mut input, &mut before, &said("Nein, das andere", 2));
    assert_eq!(input.text, "Klick auf das erste Video. Nein, das andere");
}

#[test]
fn join_voice_noun_phrase_across_silence() {
    assert_eq!(super::merge_voice_clauses("Can you draw a", "car like a Lamborghini"), "Can you draw a car like a Lamborghini");
}

#[cfg(target_os = "linux")]
#[test]
fn unchanged_speech_seals_only_its_own_partial_without_replacing_the_goal() {
    let mut input = SteerEvent::voice_partial("Draw a house. And add a window", "And add a window", 7)
        .in_session(4).in_utterance(2).with_revision(3);
    let end = SteerEvent::utterance_end("And add a window", 4, 4)
        .in_session(4).in_utterance(2);
    for stale in [
        end.clone().in_utterance(1),
        end.clone().in_session(5).in_utterance(2),
        end.clone().with_revision(1),
    ] {
        assert!(consume_unchanged_end(&mut input, &stale));
        assert!(!input.is_final);
    }
    let updated = SteerEvent::voice_final("And add a window upstairs", 5)
        .in_session(4).in_utterance(2).with_revision(4);
    assert!(!consume_unchanged_end(&mut input, &updated));
    assert!(!input.is_final);
    assert!(consume_unchanged_end(&mut input, &end));
    assert!(input.is_final);
    assert_eq!(input.revision, 4);
    assert_eq!(input.text, "Draw a house. And add a window");
    assert!(consume_unchanged_end(&mut input, &end));
}

#[cfg(target_os = "linux")]
#[test]
fn immediate_correction_keeps_the_goal_and_updates_only_the_new_clause() {
    let mut input = SteerEvent::voice_final("Draw a house", 3).in_session(1).in_utterance(1);
    let mut prefix = String::new();
    let part = SteerEvent::voice_partial("Actually, make it", "make it", 3).in_session(1).in_utterance(2);
    apply_cumulative_voice_update(&mut input, &mut prefix, &part);
    let end = SteerEvent::voice_final("Actually, make it red", 4).in_session(1).in_utterance(2);
    apply_cumulative_voice_update(&mut input, &mut prefix, &end);
    assert_eq!(input.text, "Draw a house. Actually, make it red");
}

#[test]
fn typed_refinement_preserves_the_voice_goal() {
    let mut input = SteerEvent::voice_final("Draw a house", 3).in_session(1);
    let edit = SteerEvent::text_final("make it red", 3).in_session(2);
    apply_cumulative_voice_update(&mut input, &mut String::new(), &edit);
    assert_eq!(input.text, "Draw a house. make it red");
}

#[test]
fn multi_clause_streaming_partials_never_erase_earlier_clause() {
    let mut input = SteerEvent::voice_final("Open Google Docs.", 3)
        .in_session(10)
        .in_utterance(1);
    let mut prefix = String::new();

    let p1 = SteerEvent::voice_partial("and type heading", "and type heading", 3)
        .in_session(10)
        .in_utterance(2);
    apply_cumulative_voice_update(&mut input, &mut prefix, &p1);
    assert_eq!(input.text, "Open Google Docs. and type heading");

    // Second partial of utterance #2 must KEEP "Open Google Docs." intact!
    let p2 = SteerEvent::voice_partial("and type heading one what's up", "one what's up", 6)
        .in_session(10)
        .in_utterance(2);
    apply_cumulative_voice_update(&mut input, &mut prefix, &p2);
    assert_eq!(input.text, "Open Google Docs. and type heading one what's up");

    // Explicit correction replaces cleanly
    let corr = SteerEvent::voice_final("Actually open YouTube instead.", 4)
        .in_session(10)
        .in_utterance(3);
    apply_cumulative_voice_update(&mut input, &mut prefix, &corr);
    assert_eq!(input.text, "Actually open YouTube instead.");
    assert!(prefix.is_empty());
}

#[test]
fn flags_clarification_questions_as_not_completed() {
    assert!(is_clarification_or_incomplete("Your request ('Send') is incomplete — please specify who to send to."));
    assert!(is_clarification_or_incomplete("What would you like me to write?"));
    assert!(!is_clarification_or_incomplete("Typed and sent 'Who is this?' in WhatsApp."));
}

#[test]
fn attaches_canvas_auto_vision_for_excalidraw_even_with_many_toolbar_nodes() {
    use opendive_uia::{UiNode, WindowInfo};
    let mut snap = UiSnapshot::default();
    snap.window = WindowInfo {
        title: "Main: Excalidraw Whiteboard".into(),
        process_name: "Dia.exe".into(),
        ..Default::default()
    };
    for i in 0..30 {
        snap.nodes.push(UiNode {
            id: format!("e{i}"),
            role: "btn".into(),
            name: format!("Tool {i}"),
            automation_id: String::new(),
            value: None,
            state: None,
            rect: opendive_uia::Rect::default(),
            actions: vec![opendive_uia::UiAction::Invoke],
            has_focus: false,
            is_enabled: true,
            runtime_id: Vec::new(),
            ..Default::default()
        });
    }
    assert!(needs_canvas_vision(&snap, "Draw a circle", 1));
    assert!(needs_canvas_vision(&snap, "Color it green", 2));

    snap.window.title = "Main: LinkedIn Feed".into();
    assert!(!needs_canvas_vision(&snap, "Scroll down", 1));
    assert!(needs_canvas_vision(&snap, "Highlight the setup.exe file", 1));
}

#[test]
fn computes_exact_ms_paint_palette_swatch_coordinates() {
    use opendive_uia::{Rect, UiNode};
    let node = |name: &str, cx: i32, cy: i32| UiNode {
        id: "e1".into(),
        role: "rad".into(),
        name: name.into(),
        automation_id: String::new(),
        value: None,
        state: None,
        rect: Rect { left: cx - 20, top: cy - 20, right: cx + 20, bottom: cy + 20 },
        actions: vec![],
        has_focus: false,
        is_enabled: true,
        runtime_id: Vec::new(),
        ..Default::default()
    };
    let mut snap = UiSnapshot::default();
    snap.nodes.push(node("Color 1: Black", 1742, 381));
    snap.nodes.push(node("Color 2: White", 1742, 457));
    snap.nodes.push(node("Edit colors", 2326, 419));

    let hint = paint_palette_hint(&snap).unwrap();
    assert!(hint.contains("DarkRed(1907,376)"), "hint={hint}");
    assert!(hint.contains("Brown(1907,419)"), "hint={hint}");
    assert!(hint.contains("Cream(2052,419)"), "hint={hint}");
    assert!(hint.contains("SkyBlue(2150,419)"), "hint={hint}");
}

#[test]
fn requires_visual_verify_for_drawing_and_canvas_creation_batches_only() {
    let step = |tool: &str| PlannedStep {
        tool: tool.into(),
        args: serde_json::json!({}),
    };

    // Any draw_strokes batch (even with trailing done!) MUST trigger visual verification
    assert!(is_visual_creation_batch(
        &[step("click"), step("draw_strokes"), step("click"), step("done")],
        true,
        "Make a 3D house colored",
    ));
    assert!(is_visual_creation_batch(
        &[step("draw_strokes"), step("done")],
        false,
        "Sketch a star",
    ));

    // Canvas drag or multi-step Blender hotkey creation triggers visual verify
    assert!(is_visual_creation_batch(
        &[step("drag"), step("done")],
        true,
        "Draw a box",
    ));
    assert!(is_visual_creation_batch(
        &[step("hotkey"), step("hotkey"), step("hotkey"), step("done")],
        true,
        "Build a 3D house mesh in Blender",
    ));

    // Non-creation 1-step canvas actions and non-canvas apps stay 0ms overhead!
    assert!(!is_visual_creation_batch(
        &[step("hotkey"), step("done")],
        true,
        "Undo in Paint",
    ));
    assert!(!is_visual_creation_batch(
        &[step("click"), step("type_text"), step("done")],
        false,
        "Search LinkedIn",
    ));
}

#[test]
fn detects_continuous_until_stop_conversation_goals() {
    assert!(is_continuous_until_stop_goal(
        "Text my friend Ali and hold a convo with him until I say stop"
    ));
    assert!(is_continuous_until_stop_goal("Keep replying to him until I stop"));
    assert!(is_continuous_until_stop_goal("Keep playing Krillion until I say stop"));
    assert!(!is_continuous_until_stop_goal("Text Ali hey what's up"));
    assert!(is_placeholder_done("..."));
    assert!(is_placeholder_done("…"));
    assert!(is_placeholder_done(""));
    assert!(!is_placeholder_done("Opened Downloads."));
}

#[test]
fn watermarked_precompaction_preserves_inflight_delta_and_skips_short_runs() {
    let turn = |g: &str, s: &str| SessionTurn {
        goal: g.into(),
        summary: s.into(),
    };

    // Short 1-turn run pays zero background compaction overhead
    assert!(build_precompaction_input(
        None,
        &[turn("Open WhatsApp", "Opened WhatsApp")],
        1,
        &["open_url: WhatsApp".into()],
        1,
        "Open WhatsApp",
    )
    .is_none());

    // Long session builds compact digest across turns + actions
    let history = vec![
        turn("Open WhatsApp", "Opened WhatsApp Web tab"),
        turn("Message Saim", "Sent 'meeting at 8pm' to Saim"),
        turn("Open YouTube", "Playing Lofi Girl"),
        turn("Open Excalidraw", "Drew architecture boxes"),
    ];
    let actions = vec![
        "open_url: WhatsApp".into(),
        "type_text: meeting at 8pm".into(),
        "open_url: YouTube".into(),
        "draw_strokes: 2 boxes".into(),
    ];
    let digest = build_precompaction_input(None, &history, 4, &actions, 4, "Color boxes").unwrap();
    assert!(digest.contains("Message Saim"));
    assert!(digest.contains("meeting at 8pm"));

    // Suppose background compaction captured turns 1..2 (actions 1..2), while turns 3..4 ran concurrently!
    let compacted = CompactedMemory {
        summary: "- Opened WhatsApp Web and told Saim 'meeting at 8pm'".into(),
        covered_turns: 2,
        covered_actions: 2,
        elapsed_ms: 950,
        watermark_intent_generation: 0,
    };
    let rendered = format_session_memory_block(Some(&compacted), &history, 4, &actions, 4, true);
    assert!(rendered.contains("[PRE-COMPACTED SESSION SUMMARY (through turn 2)]"));
    assert!(rendered.contains("meeting at 8pm"));
    assert!(rendered.contains("[RECENT TURNS SINCE COMPACTION]"));
    assert!(rendered.contains("3. User: \"Open YouTube\""));
    assert!(rendered.contains("4. User: \"Open Excalidraw\""));
    // Turns 1..2 MUST NOT be duplicated verbatim after the summary
    assert!(!rendered.contains("1. User: \"Open WhatsApp\""));
    assert!(rendered.contains("draw_strokes: 2 boxes"));
    assert!(!rendered.contains("open_url: WhatsApp"));
}

#[test]
fn computes_dynamic_chess_blender_and_excalidraw_layout_hints() {
    use opendive_uia::{Rect, UiNode, WindowInfo};

    // 1. Chess.com 1088x1088 square board
    let mut chess = UiSnapshot::default();
    chess.window = WindowInfo {
        title: "Main: Play Chess Online - Chess.com".into(),
        process_name: "Dia.exe".into(),
        ..Default::default()
    };
    chess.nodes.push(UiNode {
        id: "e16".into(),
        role: "doc".into(),
        name: "Chess.com".into(),
        automation_id: String::new(),
        value: Some("https://www.chess.com/play/computer".into()),
        state: None,
        rect: Rect { left: 470, top: 90, right: 3052, bottom: 1804 },
        actions: vec![],
        has_focus: false,
        is_enabled: true,
        runtime_id: vec![],
        ..Default::default()
    });
    chess.nodes.push(UiNode {
        id: "e20".into(),
        role: "img".into(),
        name: String::new(),
        automation_id: String::new(),
        value: None,
        state: None,
        rect: Rect { left: 916, top: 222, right: 2004, bottom: 1310 },
        actions: vec![],
        has_focus: false,
        is_enabled: true,
        runtime_id: vec![],
        ..Default::default()
    });
    let ch = chess_board_hint(&chess).unwrap();
    assert!(ch.contains("a=984"), "ch={ch}");
    assert!(ch.contains("e=1528"), "ch={ch}");
    assert!(ch.contains("2=1106"), "ch={ch}");
    assert!(ch.contains("4=834"), "ch={ch}");

    // 2. Blender workspace coords
    let mut bl = UiSnapshot::default();
    bl.window = WindowInfo {
        title: "Blender 5.3.1".into(),
        process_name: "blender.exe".into(),
        rect: Rect { left: 0, top: 0, right: 3000, bottom: 1800 },
        ..Default::default()
    };
    let bh = blender_workspace_hint(&bl).unwrap();
    assert!(bh.contains("3D Viewport=(1260,828)"), "bh={bh}");
    assert!(bh.contains("Scripting Text Editor=(1560,810)"), "bh={bh}");

    // 3. Excalidraw layout coords
    let mut ex = UiSnapshot::default();
    ex.window = WindowInfo {
        title: "Main: Excalidraw Whiteboard".into(),
        process_name: "Dia.exe".into(),
        ..Default::default()
    };
    ex.nodes.push(UiNode {
        id: "e16".into(),
        role: "doc".into(),
        name: "Excalidraw".into(),
        automation_id: String::new(),
        value: Some("https://excalidraw.com/".into()),
        state: None,
        rect: Rect { left: 470, top: 90, right: 3050, bottom: 1800 },
        actions: vec![],
        has_focus: false,
        is_enabled: true,
        runtime_id: vec![],
        ..Default::default()
    });
    let eh = excalidraw_canvas_hint(&ex).unwrap();
    assert!(eh.contains("Left slot="), "eh={eh}");
    assert!(eh.contains("Right slot="), "eh={eh}");
}

#[test]
fn mid_turn_dom_change_never_breaks_chained_or_semantic_waits() {
    let semantic_wait = PlannedStep {
        tool: "wait".into(),
        args: serde_json::json!({"wait_for": "DESCEND ▼|SURFACE ▲", "ms": 7500}),
    };
    let cv_wait = PlannedStep {
        tool: "wait".into(),
        args: serde_json::json!({"until_change": true, "delay_ms": 450, "ms": 3500}),
    };
    // Standalone non-semantic wait at idx 0 converts when DOM already changed mid-turn
    assert!(should_convert_mid_turn_wait(true, 0, &cv_wait));
    assert!(!should_convert_mid_turn_wait(false, 0, &cv_wait));
    // Chained wait at idx > 0 (e.g. click -> click -> wait, or type_text -> wait) NEVER converts!
    assert!(!should_convert_mid_turn_wait(true, 1, &cv_wait));
    assert!(!should_convert_mid_turn_wait(true, 2, &cv_wait));
    // Semantic DOM predicate wait NEVER converts even at idx == 0!
    assert!(!should_convert_mid_turn_wait(true, 0, &semantic_wait));
    assert!(!should_convert_mid_turn_wait(true, 1, &semantic_wait));
}

#[test]
fn chess_live_game_state_detects_turn_and_checkmate() {
    use opendive_uia::{Rect, UiNode};
    let txt = |name: &str| UiNode {
        id: "e1".into(),
        role: "text".into(),
        name: name.into(),
        automation_id: String::new(),
        value: None,
        state: None,
        rect: Rect::default(),
        actions: vec![],
        has_focus: false,
        is_enabled: true,
        runtime_id: vec![],
        ..Default::default()
    };
    let mut snap = UiSnapshot::default();
    assert!(chess_live_game_state(&snap).contains("No readable move list"));
    snap.nodes.push(txt("Starting Position"));
    assert!(chess_live_game_state(&snap).contains("WHITE TO MOVE NOW"));
    snap.nodes.push(txt("1."));
    assert!(chess_live_game_state(&snap).contains("Incomplete row"));
    snap.nodes.clear();

    snap.nodes.extend([txt("1."), txt("e4"), txt("c5"), txt("2."), txt("Bc4")]);
    assert!(chess_live_game_state(&snap).contains("White 'Bc4'"));

    snap.nodes.push(txt("Nc6"));
    let st = chess_live_game_state(&snap);
    assert!(st.contains("WHITE TO MOVE NOW"), "st={st}");
    assert!(st.contains("Nc6"), "st={st}");

    snap.nodes.push(txt("Rematch"));
    assert!(chess_live_game_state(&snap).contains("GAME OVER"));
}

#[test]
fn rejects_premature_chess_done_until_game_over_visible() {
    use opendive_uia::{Rect, UiNode, WindowInfo};
    let mut snap = UiSnapshot::default();
    snap.window = WindowInfo {
        title: "Main: Play Chess Online - Chess.com".into(),
        process_name: "Dia.exe".into(),
        ..Default::default()
    };
    assert!(should_reject_premature_chess_done(
        &snap,
        "Checkmate the bot as fast as you can"
    ));
    assert!(!should_reject_premature_chess_done(&snap, "Open Chess.com"));
    assert!(!should_reject_premature_chess_done(&snap, "Estimate window size"));

    snap.nodes.push(UiNode {
        id: "e50".into(),
        role: "btn".into(),
        name: "Rematch".into(),
        automation_id: String::new(),
        value: None,
        state: None,
        rect: Rect::default(),
        actions: vec![],
        has_focus: false,
        is_enabled: true,
        runtime_id: vec![],
        ..Default::default()
    });
    assert!(!should_reject_premature_chess_done(
        &snap,
        "Checkmate the bot as fast as you can"
    ));
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn early_dispatch_requires_a_matching_contiguous_successful_prefix() {
    let mut early = EarlySteps::default();
    assert!(!early.accepts(2));
    let first = PlannedStep { tool: "list_apps".into(), args: serde_json::json!({}) };
    let next = PlannedStep { tool: "list_windows".into(), args: serde_json::json!({}) };
    early.sent.push(first.clone());
    assert!(!early.accepts(1));
    assert!(early.accepts(2));
    assert!(!early.accepts(3));
    let final_plan = AgentDecision::Steps { thought: None, steps: vec![first, next.clone()] };
    assert!(early.agrees(&final_plan));
    assert!(!early.agrees(&AgentDecision::Steps { thought: None, steps: vec![next] }));
    early.failed = true;
    assert!(!early.accepts(2));
    assert!(!early.agrees(&final_plan));
}

#[test]
fn productive_tasks_continue_beyond_24_but_idle_plans_stop() {
    let mut progress = Progress::default();
    for i in 0..40 {
        assert!(!progress.stalled("organize"));
        progress.observe(&PlannedStep { tool:"click".into(), args:serde_json::json!({"id":i}) }, false);
    }
    for _ in 0..3 {
        assert!(!progress.stalled("organize"));
        progress.observe(&PlannedStep { tool:"inspect".into(), args:serde_json::json!({}) }, false);
    }
    assert!(progress.stalled("organize"));
    assert!(!progress.stalled("new request"));
}

#[cfg(target_os = "linux")]
#[test]
fn silent_voice_replies_do_not_hide_action_failures() {
    assert!(silent_voice_reply("IGNORE_SPEECH", true));
    assert!(silent_voice_reply("No action taken.", true));
    assert!(!silent_voice_reply("No action taken. Access denied.", true));
}

#[test]
fn strips_premature_inline_done_after_navigation_or_observation() {
    let mk = |tool: &str, args: serde_json::Value| PlannedStep {
        tool: tool.into(),
        args,
    };
    // Demo 4 failure: open_url("docs.new") + done when user asked to write 3 bullets!
    assert!(should_strip_premature_batch_done(
        &[
            mk("open_url", serde_json::json!({"url": "https://docs.new"})),
            mk("done", serde_json::json!({"summary": "Opened doc and wrote bullets."})),
        ],
        "Open a new Google Doc (docs.new) and write a 3-bullet summary of OpenDive.",
        false
    ).is_some());

    // Demo 2 failure: switch_tab("YouTube") + done when user asked to click avatar & scroll!
    assert!(should_strip_premature_batch_done(
        &[
            mk("switch_tab", serde_json::json!({"target": "YouTube"})),
            mk("done", serde_json::json!({"summary": "Scrolled accounts list."})),
        ],
        "Open YouTube, click my profile avatar, open Switch account, and scroll through the accounts list.",
        false
    ).is_some());

    // Demo 1 waste: observation tool (screenshot/inspect) followed by inline done!
    assert!(should_strip_premature_batch_done(
        &[
            mk("screenshot", serde_json::json!({"resolution": "360p"})),
            mk("done", serde_json::json!({"summary": "Done"})),
        ],
        "Highlight how many stars it has.",
        true
    ).is_some());

    // Legit 1-shot navigation (no post-nav interaction asked): MUST NOT strip!
    assert!(should_strip_premature_batch_done(
        &[
            mk("open_url", serde_json::json!({"url": "https://www.youtube.com/results?search_query=MrBeast"})),
            mk("done", serde_json::json!({"summary": "Searched MrBeast on YouTube."})),
        ],
        "Open YouTube and search MrBeast",
        false
    ).is_none());

    // Legit complete batch with actual typing + done: MUST NOT strip!
    assert!(should_strip_premature_batch_done(
        &[
            mk("clipboard_write", serde_json::json!({"text": "- Fast", "paste": true})),
            mk("done", serde_json::json!({"summary": "Wrote 3 bullets."})),
        ],
        "Open docs.new and write a 3-bullet summary.",
        false
    ).is_none());
}

#[test]
fn rejects_zero_action_hallucinated_done_for_action_goals() {
    assert!(should_reject_unexecuted_done(
        "Open https://github.com/jayden-ff/OpenDive, scroll down 600px, click the Issues tab, then click Code",
        "Scrolled down and back up, opened Issues, then returned to Code."
    ));
    assert!(should_reject_unexecuted_done(
        "Calculate 7 times 8 by clicking buttons in Calculator",
        "The result is 56."
    ));
    assert!(should_reject_unexecuted_done(
        "Open https://github.com/jayden-ff/OpenDive and highlight its star count on screen without clicking the Star button.",
        "annotated"
    ));
    assert!(!should_reject_unexecuted_done(
        "Reply with a short greeting only, no desktop actions needed",
        "Hello!"
    ));
    assert!(!should_reject_unexecuted_done(
        "What's on screen right now?",
        "GitHub is open."
    ));
    assert!(!should_reject_unexecuted_done(
        "Open Paint",
        "Opened Paint."
    ));
    assert!(!should_reject_unexecuted_done(
        "Click the missing button",
        "Could not find that button; please clarify."
    ));
}

#[test]
fn offline_retries_are_bounded_and_never_replay_actions() {
    use FailureDiagnosis::*;
    for n in 0..3 {
        assert!(retry_initial_turn(&Offline, n, 1, 0));
    }
    assert!(!retry_initial_turn(&Offline, 3, 1, 0));
    assert!(!retry_initial_turn(&Offline, 0, 1, 1));
    assert!(!retry_initial_turn(&Offline, 0, 2, 0));
    for reason in [InvalidModel, AuthRequired, QuotaExceeded] {
        assert!(!retry_initial_turn(&reason, 0, 1, 0));
    }
}

#[test]
fn spoken_object_completes_a_paused_drawing() {
    assert_eq!(merge_voice_clauses("Draw me a...", "Two-story house."), "Draw me a Two-story house.");
}

#[cfg(target_os = "linux")]
#[test]
fn keyboard_observation_requires_plain_keys_and_a_fresh_frame() {
    let action = |tool: &str, args| PlannedStep { tool: tool.to_string(), args };
    let key = |k| action("hotkey", serde_json::json!({"keys":k}));
    let frame = || action("screenshot", serde_json::json!({"resolution":"360p"}));
    assert!(keys_then_frame(&[key("Left"), key("left"), key("z"), key("space"), frame()]));
    assert!(keys_then_frame(&[action("press", serde_json::json!({"key":"up"})), frame()]));
    assert!(!keys_then_frame(&[frame()]));
    assert!(!keys_then_frame(&[key("down"), key("right")]));
    for k in ["ctrl+w", "alt+tab", "tab", "delete", "enter", "esc", ""] {
        assert!(!keys_then_frame(&[key(k), frame()]));
    }
    for step in [
        action("hotkey", serde_json::json!({"keys":"left","expect_text":"Ready"})),
        action("hotkey", serde_json::json!({"keys":"left","x":400,"y":500})),
        action("wait", serde_json::json!({"ms":50})),
        action("type_text", serde_json::json!({"text":"x"})),
    ] {
        assert!(!keys_then_frame(&[key("right"), step, frame()]));
    }
    assert!(!keys_then_frame(&[key("left"), action("screenshot", serde_json::json!({"copy_to_clipboard":true}))]));
}

#[test]
fn canvas_strokes_skip_only_redundant_settles() {
    assert!(!needs_input_settle(true, "drag"));
    assert!(!needs_input_settle(true, "draw_strokes"));
    assert!(needs_input_settle(true, "hotkey"));
    assert!(needs_input_settle(false, "drag"));
    assert!(needs_input_settle(true, "click"));
}

#[test]
fn only_retarget_a_stationary_popup_after_a_miss_outside_it() {
    use crate::fixture::{Dive4Fixture, FixtureScene};
    let scene = Dive4Fixture::new(FixtureScene::SwitcherPopupOpen { mirrored:false }).snapshot();
    let retry = |pt| should_retarget_scroll(Some(&scene),Some(&scene),Some(pt),Some(scene.window.rect));
    assert!(retry((700,450)));
    assert!(!retry((1550,350)));
    let mut next = scene.clone();
    next.window.hwnd += 1;
    assert!(!should_retarget_scroll(Some(&scene),Some(&next),Some((700,450)),Some(scene.window.rect)));
}

#[test]
fn view_baseline_survives_intervening_turns_and_ignores_failed_delivery() {
    use opendive_cursor::cv_watch::{LumaFrame, CV_H, CV_W};
    let frame = || LumaFrame::from_luma(7, (0, 0, 1280, 720), vec![12; CV_W * CV_H]);
    let mut vb = ViewBaseline::default();
    vb.queue(Some(("k1".into(), frame())));
    // Failed turn drops requested_view without promoting delivered baseline!
    let _failed = vb.take_for_turn(false);
    assert!(vb.delivered().is_none());

    // Successful delivery promotes baseline and survives an intervening non-screenshot turn!
    vb.queue(Some(("k1".into(), frame())));
    let sent = vb.take_for_turn(false);
    vb.commit_delivered(sent);
    assert_eq!(vb.delivered().map(|(k, _)| k.as_str()), Some("k1"));

    let intervening = vb.take_for_turn(false);
    assert!(intervening.is_none());
    vb.commit_delivered(intervening);
    assert_eq!(vb.delivered().map(|(k, _)| k.as_str()), Some("k1"));

    // Session reset clears prior delivered baseline.
    let _ = vb.take_for_turn(true);
    assert!(vb.delivered().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn only_stopped_codex_needs_an_early_standby() {
    use opendive_core::ProviderKind;
    assert!(replenish_stopped_codex(&ProviderKind::Codex, true));
    assert!(!replenish_stopped_codex(&ProviderKind::Codex, false));
    assert!(!replenish_stopped_codex(&ProviderKind::Claude, true));
}

#[test]
fn standby_session_prewarm_waits_for_rollover_window() {
    for turn in 0..6 {
        assert!(
            !should_prewarm_standby_session(turn, 7),
            "turn {turn} should reuse active session without creating a standby session"
        );
    }
    for turn in 6..=10 {
        assert!(should_prewarm_standby_session(turn, 7));
    }
}
