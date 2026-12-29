use super::*;

pub(super) fn composer(s: &CompanionState, k: &Kit, stack: bool) -> El {
    let mic_skin = if s.voice_ui.listening {
        ButtonSkin::for_variant(k, ButtonVariant::Neutral)
            .fill(text_primary()).ink(bg_void()).icon(bg_void())
    } else {
        ButtonSkin::for_variant(k, ButtonVariant::GhostMuted).icon(text_muted()).ink(text_muted())
    };

    let input = TextInput::new(&s.goal_edit)
        .width(None)
        .height(38.).plain().text_style(ui_style(16., 430.).lh(22.))
        .placeholder(if s.live_status.running { "Add a correction…" } else { "Describe a task…" })
        .on_edit(|s: &mut CompanionState| &mut s.goal_edit)
        .on_change(|s: &mut CompanionState, _| s.handle_goal_changed())
        .on_submit(|s: &mut CompanionState, _| s.submit_goal())
        .label("Command prompt")
        .build(k);

    let action = if s.live_status.running { "Send" } else { "Run" };
    let run_btn = IconButton::new(&ICON_RUN)
        .control_size(ControlSize::ExtraLarge)
        .side(38.)
        .skin(ButtonSkin::for_variant(k, ButtonVariant::Contrast).fill(acting()).sheen(None).shadows(Vec::new()).icon(bg_void()))
        .label(action)
        .help(action)
        .on_press(|s: &mut CompanionState| s.submit_goal())
        .build(k)
        .radius(19.)
        .key("btn-run");

    let voice = if s.voice_ui.listening { "Listening" } else { "Voice" };
    let mic_btn = if stack {
        IconButton::new(&ICON_MIC)
            .control_size(ControlSize::ExtraLarge)
            .side(38.)
            .skin(mic_skin)
            .label(voice)
            .help(voice)
            .on_press(|s: &mut CompanionState| s.toggle_voice())
            .build(k)
            .radius(19.)
    } else {
        Button::new(voice)
            .icon(&ICON_MIC)
            .control_size(ControlSize::Large)
            .skin(mic_skin)
            .on_press(|s: &mut CompanionState| s.toggle_voice())
            .build(k)
            .radius(14.)
    }.key("btn-voice");

    let (run_btn, mic_btn) = (run_btn.press_scale(0.96), mic_btn.press_scale(0.96));
    let mut top_row = row()
        .w_full()
        .gap(8.0)
        .items_center();
    let field = if stack && s.live_status.running {
        top_row = top_row.child(el().grow(1.));
        Some(input)
    } else {
        top_row = top_row.child(el().grow(1.).shrink().min_w(0.).child(input));
        None
    };
    top_row = top_row.child(mic_btn).child(run_btn);

    if s.live_status.running {
        let stop_btn = Button::new("Stop")
            .icon(&ICON_STOP)
            .skin(ButtonSkin::for_variant(k, ButtonVariant::Neutral)
                .fill(warning_color().alpha(0.12)).ink(warning_color()).icon(warning_color()))
            .control_size(ControlSize::Large)
            .on_press(|s: &mut CompanionState| s.stop_active())
            .build(k)
            .key("btn-stop");
        top_row = top_row.child(stop_btn);
    }

    // The harness may retain its cold-start label after the first token.
    // Only the selected provider's live startup guard owns that notification.
    let message = if s.live_status.running {
        let status = &s.live_status.status_text;
        let startup = ProviderKind::all_byos().iter()
            .filter_map(opendive_providers::ProviderEngine::cli_startup_label)
            .any(|label| label == status.as_str());
        (!startup).then_some(status)
    }
        else if !s.voice_ui.partial_transcript.is_empty() && !s.at_home() { Some(&s.voice_ui.partial_transcript) }
        else { s.toast.as_ref() };
    let mut panel = col().w_full().px(28.).pb(26.).pt(14.).gap(10.);
    if let Some(ref net_msg) = s.live_status.network_prompt {
        let badge = s
            .live_status
            .network_badge
            .as_deref()
            .unwrap_or("Network notice");
        panel = panel.child(
            row()
                .w_full()
                .px(12.)
                .py(8.)
                .gap(8.)
                .items_center()
                .fill(bg_surface())
                .radius(10.)
                .border(1., border_strong())
                .child(
                    text(badge.to_string())
                        .font(ui_style(11.5, 650.))
                        .color(warning_color()),
                )
                .child(
                    text(net_msg.clone())
                        .grow(1.)
                        .shrink()
                        .min_w(0.)
                        .font(ui_style(12., 450.))
                        .color(text_muted())
                        .truncate(),
                ),
        );
    }
    if let Some(ref lens_label) = s.active_lens_label {
        panel = panel.child(
            row()
                .w_full()
                .px(12.)
                .py(7.)
                .gap(8.)
                .items_center()
                .justify_between()
                .fill(bg_surface())
                .radius(10.)
                .border(1., border_strong())
                .child(
                    text(lens_label.clone())
                        .grow(1.)
                        .shrink()
                        .min_w(0.)
                        .font(ui_style(11.8, 550.))
                        .color(text_muted())
                        .truncate(),
                )
                .child(
                    Button::new("Clear")
                        .variant(ButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .on_press(|s: &mut CompanionState| s.clear_lens())
                        .build(k)
                        .key("btn-clear-lens"),
                ),
        );
    }
    if s.live_status.running && !s.live_status.thinking_text.is_empty()
        && !s.live_status.thinking_text.starts_with("First-time CLI startup · ") {
        panel = panel.child(text(s.live_status.thinking_text.clone())
            .font(ui_style(13., 500.)).color(text_primary()).truncate());
    }
    if let Some(msg) = message {
        panel = panel.child(text(msg.clone()).font(ui_style(13., 440.).lh(18.)).color(text_muted()).truncate().help(msg.clone()));
    }
    if stack {
        panel = panel.px(12.).pb(12.);
    }
    if let Some(input) = field {
        top_row = col().w_full().gap(8.).child(input).child(top_row);
    }
    let frame = top_row.key("composer-frame").pl(16.).pr(9.).py(9.)
        .fill(bg_elevated()).radius(28.)
        .border(1., if s.goal_edit.focused { accent().alpha(0.8) } else { border_strong() });
    panel.child(frame)
}

pub(super) fn build_timeline_pane(s: &CompanionState, k: &Kit, stack: bool) -> El {
    let selected = s
        .selected_run_id
        .as_deref()
        .and_then(|id| s.runs.iter().find(|r| r.run_id == id))
        .or_else(|| s.runs.last());

    let Some(run) = selected else { return el() };

    let run_id = run.run_id.clone();
    let json_id = run_id.clone();
    let state = match run.success { Some(true) => "Completed", Some(false) => "Stopped", None => "Running" };
    let is_latest = s.runs.last().is_some_and(|l| l.run_id == run.run_id);
    let shown_model = if is_latest && run.model != s.cfg_snapshot.model {
        format!("{} (next: {})", short_model(&run.model), s.cfg_snapshot.model_display_name())
    } else {
        short_model(&run.model)
    };
    let inset = if stack { 16. } else { 32. };
    let duration = run.total_ms.map(|ms| format!(" in {:.1} s", ms as f64 / 1000.)).unwrap_or_default();
    let size = if stack { 26. } else if run.goal.chars().count() > 90 { 30. } else { 40. };
    let description = col().w_full().gap(10.)
        .child(text(run.goal.clone()).key("run-goal").w_full().max_w(860.).max_lines(3)
            .font(ui_style(size, 420.).lh((size * 1.14_f32).round())).color(text_primary()).help(run.goal.clone()))
        .child(row().w_full().gap(8.).items_center()
            .child(text(format!("{state}{duration}")).font(ui_style(15., 600.).lh(20.))
                .color(if run.success.is_some() { run_tone(run.success) } else { acting() }))
            .child(text(shown_model).truncate().grow(1.).shrink().min_w(0.)
                .font(ui_style(15., 430.).lh(20.)).color(text_dim())));
    let actions = row().gap(5.).items_center().flex_wrap()
        .child(Button::new(if s.details {"Summary"} else {"Details"})
            .variant(ButtonVariant::Neutral).on_press(|s: &mut CompanionState| s.details = !s.details).build(k).key("details"))
        .child(Button::new("Copy run").help("Copy run as Markdown").icon(&ICON_COPY).variant(ButtonVariant::GhostMuted)
            .on_press(move |s: &mut CompanionState| {
                if let Some(r) = s.runs.iter().find(|r| r.run_id == run_id) { s.copy_text(&r.to_markdown(), "Markdown"); }
            }).build(k).key("copy-md"))
        .child(Button::new("Copy data").help("Copy run as JSON").variant(ButtonVariant::GhostMuted)
            .on_press(move |s: &mut CompanionState| {
                if let Some(r) = s.runs.iter().find(|r| r.run_id == json_id) { s.copy_text(&r.to_json_pretty(), "run data"); }
            }).build(k).key("copy-json"));

    let mut header = col().w_full().px(inset).pt(if stack { 12. } else { 20. }).pb(10.).gap(16.)
        .child(description);
    if let Some(strip) = Strip::of(run) {
        header = header.child(strip.view());
    }
    let header = header.child(actions.w_full());

    let mut feed = col().w_full().px(inset).pt(6.).pb(14.).gap(0.);
    let mut said = String::new();
    for (idx, ev) in run.events.iter().enumerate() {
        if !s.details {
            if let Some(line) = Line::of(ev, &mut said) {
                feed = feed.child(line.view(stack).key(format!("event-{}", ev.id)));
            }
            continue;
        }
        let (tone, tag) = match ev.kind {
            TraceEventKind::ContextHandoff => (text_primary(), "Handoff"),
            TraceEventKind::ReadinessCheck => (text_muted(), "Ready"),
            TraceEventKind::LocalDecision => (text_primary(), "Local"),
            TraceEventKind::WordSteer | TraceEventKind::UserUtterance => (text_primary(), "Voice or text"),
            TraceEventKind::DomChangeSteer => (text_primary(), "Screen change"),
            TraceEventKind::DomSnapshot => (text_muted(), "Screen snapshot"),
            TraceEventKind::ModelThought => (text_primary(), "Thought"),
            TraceEventKind::StreamAction => (text_primary(), "Stream"),
            TraceEventKind::ToolCall => (text_primary(), "Tool call"),
            TraceEventKind::ToolResult => (text_primary(), "Result"),
            TraceEventKind::Verification => (text_primary(), "Verification"),
            TraceEventKind::LensSelection => (text_primary(), "Lens"),
            TraceEventKind::Error => (warning_color(), "Error"),
            TraceEventKind::RunCompleted => (success_color(), "Completed"),
            TraceEventKind::RunCancelled => (warning_color(), "Cancelled"),
            _ => (text_muted(), "Info"),
        };

        let event_id = ev.id.clone();
        let copy_lbl = format!("Step {} {}", ev.step, tag);
        let time_str = ev.timestamp.format("%H:%M:%S%.3f").to_string();

        let mut card_inner = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .py(16.)
            .gap(10.)
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_center()
                    .flex_wrap()
                    .child(pill_badge(&format!("Step {} · {}", ev.step, tag), tone))
                    .child(if stack {
                        el().grow(1.)
                    } else {
                        text(ev.title.clone()).help(ev.title.clone())
                            .font(ui_style(13., 550.).lh(17.)).color(text_primary())
                            .truncate().grow(1.).shrink().min_w(0.)
                    })
                    .child(
                        text(match ev.duration_ms {
                            Some(ms) => format!("{} ms  ·  {}", ms, time_str),
                            None => time_str,
                        })
                        .font(ui_style(11.0, 400.0).lh(14.0))
                        .color(text_dim()),
                    )
                    .child(
                        Button::new("Copy")
                            .variant(ButtonVariant::GhostMuted)
                            .control_size(ControlSize::Small)
                            .on_press(move |s: &mut CompanionState| {
                                if let Some(ev) = s.runs.iter().flat_map(|r| &r.events).find(|e| e.id == event_id) {
                                    s.copy_text(&ev.to_markdown(), &copy_lbl);
                                }
                            })
                            .build(k)
                            .key(format!("copy-ev-{idx}")),
                    ),
            );

        if stack {
            card_inner = card_inner.child(text(ev.title.clone()).w_full().wrap()
                .font(ui_style(14., 550.).lh(19.)).color(text_primary()));
        }
        if let Some(ref args) = ev.tool_args {
            let pretty = serde_json::to_string_pretty(args).unwrap_or_default();
            card_inner = card_inner.child(code_block(&pretty, text_primary()));
        }

        if !ev.content.trim().is_empty() {
            let is_code = matches!(
                ev.kind,
                TraceEventKind::DomSnapshot | TraceEventKind::DomChangeSteer
            );
            if is_code {
                card_inner = card_inner.child(code_block(ev.content.trim(), text_muted()));
            } else {
                card_inner = card_inner.child(
                    text(ev.content.trim().to_string())
                        .font(ui_style(14., 420.).lh(20.))
                        .color(text_primary().alpha(0.9))
                        .wrap(),
                );
            }
        }

        let card = row()
            .key(format!("ev-card-{}", ev.id))
            .w_full()
            .border_sides([1., 0., 0., 0.], border_subtle())
            .child(card_inner);

        feed = feed.child(card);
    }

    col()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .w_full()
        .child(header)
        .child(
            feed.key(format!("feed-{}-{}", run.run_id, s.details)).grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: run.success.is_none(), ..ScrollSpec::default() }).clip_rounded(0.),
        )
}

fn run_tone(success: Option<bool>) -> Color {
    if success == Some(false) { warning_color() } else { text_primary() }
}

/// One line of a run. What the person says stands on the left, what OpenDive does on the right,
/// so it shows which action started before the sentence was over.
enum Line {
    Said(String),
    Did { what: String, ms: Option<u64> },
    Thought(String),
    Ended { what: String, trouble: bool },
}

impl Line {
    fn of(ev: &opendive_core::TraceEvent, said: &mut String) -> Option<Self> {
        let content = ev.content.trim();
        Some(match ev.kind {
            TraceEventKind::RunStarted | TraceEventKind::WordSteer => {
                let full = content.split(" | New:").next().unwrap_or_default()
                    .trim_start_matches("Goal: ").trim_start_matches("Full: ").trim_matches('"').trim();
                let new = full.strip_prefix(said.as_str()).unwrap_or(full).trim().to_owned();
                *said = full.to_owned();
                if new.is_empty() { return None; }
                Line::Said(new)
            }
            TraceEventKind::ToolResult if !content.is_empty() => Line::Did { what: content.to_owned(), ms: ev.duration_ms },
            TraceEventKind::ContextHandoff => Line::Thought(content.to_owned()),
            TraceEventKind::ModelThought if ev.title == "Plan Thought" => Line::Thought(content.to_owned()),
            TraceEventKind::Error => Line::Ended { what: content.to_owned(), trouble: true },
            TraceEventKind::RunCompleted => Line::Ended { what: content.to_owned(), trouble: false },
            TraceEventKind::RunCancelled => Line::Ended { what: content.to_owned(), trouble: true },
            _ => return None,
        })
    }

    fn view(self, stack: bool) -> El {
        let body = |line: String, weight: f32, color: Color| text(line).grow(1.).shrink().min_w(0.).wrap()
            .font(ui_style(17., weight).lh(24.)).color(color);
        let spoken = matches!(self, Line::Said(_));
        let inner = match self {
            Line::Said(words) => body(words, 420., text_primary()),
            Line::Did { what, ms } => row().w_full().gap(10.).items_start()
                .child(icon(&ICON_ARROW, 16.).color(acting()).mt(4.))
                .child(body(what, 600., text_primary()))
                .children(ms.map(|ms| text(format!("{ms} ms")).font(ui_style(14., 430.).lh(24.)).color(text_dim()))),
            Line::Thought(what) => row().w_full().pl(26.).child(body(what, 420., text_dim())),
            Line::Ended { what, trouble } => row().w_full().pl(26.)
                .child(body(what, 600., if trouble { warning_color() } else { text_primary() })),
        };
        // Words come in from the person's side, actions along the arrow's own line.
        let enter = if spoken { rune::Transition::offset(-14., 0.) } else { rune::Transition::offset(12., -12.) };
        let line = if stack {
            col().w_full().child(inner.w_full())
        } else if spoken {
            row().w_full().gap(24.).child(row().w_frac(0.4).child(inner)).child(el().grow(1.))
        } else {
            row().w_full().gap(24.).child(el().w_frac(0.4)).child(row().grow(1.).shrink().min_w(0.).child(inner))
        };
        line.py(7.).transition(enter.combined(rune::Transition::opacity()))
    }
}

/// The run on one line, drawn from its real times. Cream ticks are words, orange blocks are actions,
/// dim blocks are the model thinking.
struct Strip {
    words: Vec<f32>,
    actions: Vec<[f32; 2]>,
    thoughts: Vec<[f32; 2]>,
    seconds: f32,
}

impl Strip {
    /// Pauses between two commands of one session are cut to this many seconds.
    const PAUSE: f32 = 2.;

    fn of(run: &RunTrace) -> Option<Self> {
        let mut spans = Vec::new();
        for ev in &run.events {
            let end = (ev.timestamp - run.started_at).num_milliseconds().max(0) as f32 / 1000.;
            let start = (end - ev.duration_ms.unwrap_or(0) as f32 / 1000.).max(0.);
            let lane = match ev.kind {
                TraceEventKind::RunStarted | TraceEventKind::WordSteer => 0,
                TraceEventKind::ToolResult => 1,
                TraceEventKind::ModelThought => 2,
                TraceEventKind::RunCompleted | TraceEventKind::RunCancelled => 3,
                _ => continue,
            };
            spans.push((if matches!(lane, 0 | 3) { end } else { start }, end, lane));
        }
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut words, mut actions, mut thoughts) = (Vec::new(), Vec::new(), Vec::new());
        let (mut reached, mut cut) = (0_f32, 0_f32);
        for (start, end, lane) in spans {
            cut += (start - reached - Self::PAUSE).max(0.);
            reached = reached.max(end);
            let span = [start - cut, end - cut];
            match lane { 0 => words.push(span[0]), 1 => actions.push(span), 2 => thoughts.push(span), _ => {} }
        }
        let seconds = reached - cut;
        (seconds > 0.05 && !actions.is_empty()).then_some(Self { words, actions, thoughts, seconds })
    }

    fn view(self) -> El {
        let label = format!("{:.1} s", self.seconds);
        let (cream, orange, dim, line) = (text_primary(), acting(), border_strong(), border_subtle());
        let picture = rune::canvas_with(move |[w, h], _| {
            let x = |t: f32| (t / self.seconds).clamp(0., 1.) * (w - 3.);
            let middle = h / 2.;
            let mut shape = rune::Shape::new().rect([0., middle - 0.5, w, 1.], line);
            let block = |span: &[f32; 2]| [x(span[0]), (x(span[1]) - x(span[0])).max(3.)];
            for span in &self.thoughts {
                let [left, wide] = block(span);
                shape = shape.rect([left, middle + 5., wide, 4.], dim);
            }
            for span in &self.actions {
                let [left, wide] = block(span);
                shape = shape.rect([left, middle + 5., wide, middle - 5.], orange);
            }
            for at in &self.words {
                shape = shape.rect([x(*at), 0., 3., middle - 5.], cream);
            }
            shape
        }).key("run-strip").w_full().h(44.).label("Words above, actions below, over time");
        let note = |line: &str, color: Color| text(line.to_owned()).font(ui_style(13., 450.).lh(17.)).color(color);
        col().w_full().gap(6.).child(picture)
            .child(row().w_full().gap(14.)
                .child(note("You spoke", text_primary())).child(note("OpenDive acted", acting()))
                .child(el().grow(1.)).child(note(&label, text_dim())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opendive_core::TraceEvent;

    fn at(run: &RunTrace, ms: i64, mut ev: TraceEvent) -> TraceEvent {
        ev.timestamp = run.started_at + chrono::Duration::milliseconds(ms);
        ev
    }

    #[test]
    fn the_strip_keeps_real_times_and_cuts_long_pauses() {
        let mut run = RunTrace::new("open notes", "local", "none", "low");
        let events = [
            at(&run, 200, TraceEvent::new(0, TraceEventKind::RunStarted, "", "Goal: open")),
            at(&run, 500, TraceEvent::new(0, TraceEventKind::ToolResult, "", "Opened Notes").with_duration(100)),
            at(&run, 60_500, TraceEvent::new(1, TraceEventKind::ToolResult, "", "Closed Notes").with_duration(500)),
        ];
        run.events.extend(events);
        let strip = Strip::of(&run).unwrap();
        assert!((strip.words[0] - 0.2).abs() < 0.01);
        assert!((strip.actions[0][0] - 0.4).abs() < 0.01 && (strip.actions[0][1] - 0.5).abs() < 0.01);
        assert!((strip.actions[1][0] - 2.5).abs() < 0.01, "{:?}", strip.actions);
        assert!((strip.seconds - 3.).abs() < 0.01);
    }

    #[test]
    fn spoken_lines_show_only_the_new_words() {
        let mut said = String::new();
        let mut words = |content: &str| match Line::of(&TraceEvent::new(0, TraceEventKind::WordSteer, "", content), &mut said) {
            Some(Line::Said(words)) => words,
            _ => String::new(),
        };
        assert_eq!(words("Goal: open youtube"), "open youtube");
        assert_eq!(words("Full: \"open youtube and play\" | New: \"and play\""), "and play");
        assert_eq!(words("Full: \"open youtube and play\""), "");
        assert_eq!(words("Full: \"something else\""), "something else");
    }
}
