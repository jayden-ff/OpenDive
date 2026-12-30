use super::*;

pub(super) fn build_custom_titlebar(s: &CompanionState, leading: f32, trailing: f32) -> El {
    #[cfg(not(target_os = "macos"))]
    let win_btn = |key: &'static str, ic: &'static Icon, hover_bg: Color, label: &'static str| {
        row()
            .key(key)
            .w(42.0)
            .h(34.0)
            .center()
            .fill(Color::TRANSPARENT)
            .hover(hover_bg)
            .role("button")
            .label(label)
            .child(icon(ic, 12.5).color(text_muted()))
    };

    let status_pill = if s.recording_hotkey {
        row()
            .px(8.0)
            .py(2.0)
            .radius(5.0)
            .fill(text_primary().alpha(0.14))
            .border(1.0, text_primary().alpha(0.55))
            .child(
                text("Recording shortcut · Press keys (Esc to cancel)")
                    .font(ui_style(10.5, 500.0).lh(13.0))
                    .color(text_primary()),
            )
    } else {
        el()
    };

    let kill_switch = if s.live_status.running || s.voice_ui.listening {
        row()
            .key("titlebar-kill-switch")
            .h(25.)
            .px(10.)
            .mr(8.0)
            .gap(5.0)
            .items_center()
            .radius(6.0)
            .fill(warning_color().alpha(0.12))
            .hover(warning_color().alpha(0.22))
            .role("button")
            .label("Stop execution and mic")
            .on_press(|s: &mut CompanionState| s.stop_active())
            .child(icon(&ICON_STOP, 11.).color(warning_color()))
            .child(
                text("Stop")
                    .font(ui_style(12., 560.).lh(15.))
                    .color(warning_color()),
            )
    } else {
        el()
    };

    let bar = row()
        .key("custom-titlebar")
        .pl(leading).pr(trailing)
        .w_full()
        .h(34.0)
        .fill(bg_void())
        .items_center()
        .child(
            row()
                .grow(1.0)
                .h_full()
                .px(12.0)
                .gap(8.0)
                .items_center()
                .window_drag()
                .child(status_pill)
                .child(el().grow(1.0)),
        )
        .child(kill_switch);

    #[cfg(target_os = "macos")]
    return bar;

    #[cfg(not(target_os = "macos"))]
    bar
        .child(
            win_btn("win-min", &ICON_WIN_MIN, bg_hover(), "Minimize")
                .on_press(|_: &mut CompanionState, tx: &mut Tx| tx.minimize()),
        )
        .child(
            win_btn("win-max", &ICON_WIN_MAX, bg_hover(), "Maximize")
                .on_press(|_: &mut CompanionState, tx: &mut Tx| tx.toggle_maximized()),
        )
        .child(
            win_btn("win-close", &ICON_WIN_CLOSE, Color::srgb(0xB91C1C), "Close")
                .on_press(|s: &mut CompanionState, tx: &mut Tx| {
                    // `close_window` skips the close-request hook, so check here as well.
                    if !s.hide_to_tray(crate::notch::tray_ready()) {
                        tx.close_window();
                    }
                }),
        )
}

pub(super) fn build_sidebar(s: &CompanionState, k: &Kit, blurred: bool, has_titlebar: bool) -> El {
    let titlebar = has_titlebar.then(|| {
        row().key("sidebar-titlebar").w_full().h(34.).window_drag()
    });
    let brand = row().key("sidebar-brand").w_full().px(20.).gap(9.).items_center()
        .child(crate::art::sidebar_mark(34.))
        .child(text("OpenDive").font(ui_style(18., 620.).lh(24.)).color(text_primary()))
        .child(pill_badge(APP_SHORT_VERSION, text_muted()));
    let brand = if has_titlebar {
        // Preserve the logo center and navigation position below the 34-point strip.
        brand.h(64.).pb(8.)
    } else {
        brand.h(72.).window_drag()
    };

    let model = row().key("sidebar-model").w_full().h(56.).px(11.).gap(8.)
        .items_center().radius(10.).hover(bg_hover()).role("button").label("Change model")
        .on_press(|s: &mut CompanionState| {
            s.menu_open = false;
            s.tab = ActiveTab::Models;
            s.settings_page = 0;
        })
        .child(col().grow(1.).shrink().min_w(0.).gap(3.)
            .child(text(s.cfg_snapshot.model_effort_label()).truncate()
                .font(ui_style(13.5, 550.).lh(17.)).color(text_primary()))
            .child(text(s.cfg_snapshot.provider.short_name()).truncate()
                .font(ui_style(12., 450.).lh(16.)).color(text_dim())))
        .child(icon(&ICON_NEXT, 14.).color(text_dim()));

    let nav_item = |label: &'static str, ic: &'static Icon, tab: ActiveTab, key: &'static str| {
        let active = s.tab == tab;
        row()
            .key(key).role("button").label(label)
            .w_full().h(37.).px(12.).gap(10.).items_center().radius(9.)
            .fill(if active { bg_elevated() } else { Color::TRANSPARENT })
            .hover(bg_hover())
            .on_press(move |s: &mut CompanionState| {
                { s.menu_open = false; }
                if tab == ActiveTab::Timeline { s.fresh_session = false; }
                s.tab = tab;
            })
            .child(icon(ic, 17.0).color(if active { text_primary() } else { text_muted() }))
            .child(
                text(label)
                    .font(ui_style(14., if active { 560. } else { 450. }).lh(19.))
                    .color(if active { text_primary() } else { text_muted() }),
            )
    };

    let new_session = row().key("new-session-btn").role("button").label("New session")
        .w_full().h(38.).px(12.).gap(10.).radius(10.).items_center()
        .hover(bg_hover()).press_scale(0.98)
        .on_press(|s: &mut CompanionState| {
            s.menu_open = false;
            s.tab = ActiveTab::Timeline;
            if let Some(d) = &s.deps {
                d.new_session_signal.store(true, Ordering::SeqCst);
                // What is still running or being said belongs to the old session.
                if d.harness.status().running { d.hub.request_cancel(); }
                d.voice.stop_listening();
                d.voice.clear_transcript();
                s.voice_ui = d.companion_voice();
                crate::notch::wake();
            }
            s.fresh_session = true;
            s.details = false;
            s.toast = Some("Next command starts a new session. Saved memory stays available.".into());
        })
        .child(icon(&ICON_NEW, 17.).color(accent()))
        .child(text("New session").font(ui_style(14., 560.)).color(accent()));

    let nav = col()
        .w_full()
        .px(12.)
        .gap(3.)
        .child(new_session)
        .child(nav_item("Timeline", &ICON_TIMELINE, ActiveTab::Timeline, "nav-timeline"))
        .child(nav_item("Settings", &ICON_MODELS, ActiveTab::Models, "nav-models"));

    let mut runs_list = col().w_full().gap(4.);
    if s.runs.is_empty() {
        runs_list = runs_list.child(text("Your tasks will appear here.")
            .font(ui_style(13., 420.).lh(18.)).color(text_dim()).wrap().px(11.).py(6.));
    }
    for run in s.runs.iter().rev().take(24) {
        let id = run.run_id.clone();
        let selected = !s.fresh_session && s.tab == ActiveTab::Timeline && s.selected_run_id.as_ref() == Some(&id);
        let count = run.events.iter().filter(|e| e.kind == TraceEventKind::RunStarted).count();
        let label = if count > 1 { format!("{count} commands") } else { short_model(&run.model) };
        let status = match run.success { Some(true) => "Completed", Some(false) => "Stopped", None => "Running" };
        let duration = run.total_ms.map(|ms| format!("{:.1} s", ms as f64 / 1000.))
            .unwrap_or_else(|| status.into());
        runs_list = runs_list.child(
            row().key(format!("run-{id}")).role("button").label(format!("{status} · {}", run.goal))
                .w_full().px(11.).py(10.).gap(10.).radius(9.)
                .fill(if selected { bg_elevated() } else { Color::TRANSPARENT })
                .hover(bg_hover())
                .on_press(move |s: &mut CompanionState| {
                    s.menu_open = false;
                    s.fresh_session = false;
                    s.selected_run_id = Some(id.clone());
                    s.tab = ActiveTab::Timeline;
                })
                .child(el().size(6., 6.).mt(6.).radius(3.).fill(run_color(run.success)))
                .child(col().grow(1.).shrink().min_w(0.).gap(4.)
                    .child(text(run.goal.clone()).truncate().font(ui_style(13.5, 500.).lh(18.))
                        .color(if selected { text_primary() } else { text_muted() }))
                    .child(text(format!("{label}  ·  {duration}")).truncate()
                        .font(ui_style(12., 420.).lh(16.)).color(text_dim()))),
        );
    }

    let shortcut = if s.recording_hotkey {
        "Press keys…".to_string()
    } else {
        s.cfg_snapshot.hotkeys.toggle_notch.replace('+', " + ")
    };
    let shortcut_button = row().key("footer-hotkey-recorder").w_full()
        .h(40.).px(10.).gap(10.).radius(9.).items_center().hover(bg_hover())
        .role("button").label("Change microphone shortcut")
        .help("Record a new shortcut. Press Esc to cancel.")
        .on_press(|s: &mut CompanionState| s.start_recording_hotkey())
        .child(icon(&ICON_MIC, 17.).color(if s.voice_ui.listening { accent() } else { text_muted() }))
        .child(text("Voice").font(ui_style(13., 500.)).color(text_muted()))
        .child(el().grow(1.))
        .child(row().px(7.).py(4.).radius(6.).shrink().min_w(0.)
            .fill(bg_elevated())
            .child(text(shortcut).font(ui_style(11.5, 500.).lh(14.)).truncate()
                .color(if s.recording_hotkey { accent() } else { text_muted() })));

    let ultra_button = ultra_shortcut(s, k, "sidebar-ultra-fast").w_full();

    let feedback_button = row().key("sidebar-feedback").w_full()
        .h(36.).px(10.).gap(9.).radius(9.).items_center().hover(bg_hover())
        .role("button").label("Feedback / Complaints")
        .help("Open the OpenDive feedback & complaints form in your default browser.")
        .on_press(|s: &mut CompanionState| {
            s.menu_open = false;
            if s.deps.is_some() {
                if let Err(err) = opendive_cursor::AppCatalog::open_url(FEEDBACK_FORM_URL) {
                    s.toast = Some(format!("Couldn't open feedback form: {err}"));
                } else {
                    s.toast = Some("Opened Feedback / Complaints form in your browser.".into());
                }
            } else {
                s.toast = Some("Opened Feedback / Complaints form in your browser.".into());
            }
        })
        .child(icon(&ICON_FEEDBACK, 15.5).color(text_muted()))
        .child(text("Feedback / Complaints").truncate().font(ui_style(12.5, 500.).lh(16.)).color(text_muted()))
        .child(el().grow(1.))
        .child(icon(&ICON_EXTERNAL, 13.).color(text_dim()));

    let footer = col().w_full().px(12.).pt(8.).pb(12.).gap(5.)
        .border_sides([1., 0., 0., 0.], border_subtle());
    let footer = footer.child(ultra_button).child(shortcut_button).child(model).child(feedback_button);

    let sidebar = if blurred && cfg!(target_os = "macos") {
        col().fill(bg_sidebar().alpha(0.90)).system_material(rune::SystemMaterial::Sidebar)
    } else if blurred {
        col().fill(bg_sidebar().alpha(0.88))
    } else {
        col().fill(bg_sidebar())
    };
    sidebar
        .key("sidebar")
        .w(layout::SIDEBAR)
        .h_full()
        .border_sides([0., 1., 0., 0.], border_subtle())
        .children(titlebar)
        .child(brand)
        .child(nav)
        .child(text("Recent").px(23.).pt(24.).pb(9.)
            .font(ui_style(12.5, 520.).lh(17.)).color(text_dim()))
        .child(
            runs_list
                .px(12.)
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec::default()).clip_rounded(0.),
        )
        .child(footer)
}

pub(super) fn ultra_fast_switch(s: &CompanionState, k: &Kit, key: &'static str) -> El {
    Switch::new(s.cfg_snapshot.ultra_fast_mode)
        .key(key)
        .label("Ultra-fast mode")
        .hide_label()
        .track_on_color(switch_on())
        .on_toggle(CompanionState::toggle_ultra_fast)
        .build(k)
}

pub(super) fn ultra_shortcut(s: &CompanionState, k: &Kit, key: &'static str) -> El {
    let ink = if s.cfg_snapshot.ultra_fast_mode { text_primary() } else { text_muted() };
    // Keep the entire row inside the switch's keyboard and pointer target.
    ultra_fast_switch(s, k, key)
        .h(40.).px(10.).justify_end().items_center()
        .radius(9.).hover(bg_hover())
        .child(row().pin(Some(10.), Some(0.), None, Some(0.)).items_center().gap(10.)
            .a11y_hidden()
            .child(icon(&ICON_BOLT, 17.).color(ink))
            .child(text("Ultra-fast").font(ui_style(13., 500.)).color(ink)))
}

/// Stands above every page once a new version is downloaded, so nobody has to look for it in Settings.
pub(super) fn update_notice(s: &CompanionState, k: &Kit, stack: bool) -> El {
    let blocked = s.restart_blocked();
    let line = if blocked { "You can restart once this task is done and the microphone is off." }
        else { "Restarting takes a few seconds. Your settings stay." };
    let words = col().grow(1.).shrink().min_w(0.).gap(1.)
        .child(text("A new version is ready").font(ui_style(15., 620.).lh(20.)).color(text_primary()).truncate())
        .child(text(line).font(ui_style(13.5, 430.).lh(18.)).color(text_muted()).wrap().w_full());
    let button = Button::new(if stack { "Restart" } else { "Restart and update" })
        .variant(ButtonVariant::Contrast).control_size(ControlSize::Large).disabled(blocked)
        .on_press(|s: &mut CompanionState| s.restart_for_update()).build(k).key("btn-restart-update");
    row().key("update-notice").role("status").label("A new version is ready").w_full()
        .px(if stack { 16. } else { 32. }).py(11.).gap(14.).items_center()
        .fill(bg_elevated())
        .child(icon(&ICON_ARROW, 20.).color(acting()))
        .child(words).child(button)
        .transition(rune::Transition::offset(0., -16.).combined(rune::Transition::opacity()))
}
