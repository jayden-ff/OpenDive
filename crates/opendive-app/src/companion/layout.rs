//! Responsive companion layout in logical points.
use super::*;

pub(super) const SIDEBAR: f32 = 240.;
const BAR: f32 = 46.;

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub compact: bool,
    pub stack: bool,
    width: f32,
    height: f32,
}

impl Layout {
    pub fn new((width, height): (f32, f32)) -> Self {
        let compact = width < 800. || height < 400.;
        let width = (width - if compact { 0. } else { SIDEBAR }).max(0.);
        Self {
            compact,
            stack: width < 500.,
            width,
            height: (height - 34. - if compact { BAR } else { 0. }).max(0.),
        }
    }

    /// What is left below a notice, so the words and the mark don't run into each other.
    pub fn under(self, notice: f32) -> Self {
        Self { height: (self.height - notice).max(0.), ..self }
    }

    pub fn home(self, s: &CompanionState, k: &Kit, motion: bool, composer: El) -> El {
        let pane = col().key("home").grow(1.).shrink().min_h(0.).min_w(0.).w_full().clip_rounded(0.);
        // Too low for a heading. Leave the lower edge clear for provider notices.
        if self.height < 232. {
            return pane.center().pb(36.).child(composer);
        }
        let small = self.width < 560.;
        let roomy = self.height > 430.;
        let inset = if self.stack { 12. } else { 28. };
        let listening = s.voice_ui.listening;
        let heard = s.voice_ui.partial_transcript.trim();
        let title = if listening && !heard.is_empty() { tail(heard, if small { 64 } else { 110 }) }
            else if listening { "Listening".to_owned() }
            else { "Say what you want done".to_owned() };
        let size = if small { 30. } else if listening && !heard.is_empty() { 38. } else if self.height > 560. { 54. } else { 40. };
        // Words of the person are regular, words of OpenDive are semibold, as on the notch.
        let weight = if listening && !heard.is_empty() { 420. } else { 640. };
        let shortcut = s.cfg_snapshot.hotkeys.toggle_notch.replace('+', " + ");
        let tip = if listening { "It starts while you are still speaking.".to_owned() }
            else { format!("Press {shortcut} and speak, or type below.") };

        let hero = crate::art::Hero {
            voice: listening.then(|| level(&s.voice_ui)),
            away: 0.,
            motion,
            calm: bg_elevated(),
            lit: text_primary(),
            hand: acting(),
        };
        let radius = hero.radius(self.width, self.height);
        let scenery = crate::art::hero(hero, (self.width, self.height)).key("home-mark");
        // The lit ring is as bright as the words, so they stay beside it while the microphone is on.
        let room = if listening && !small { (self.width - 2.15 * radius - inset).max(220.) } else { 700. };

        let mut words = col().w_full().px(inset).gap(10.)
            .child(text(title).key("home-heading").w_full().max_w(room).max_lines(if listening { 4 } else { 3 })
                .font(ui_style(size, weight).lh((size * 1.12).round())).color(text_primary()));
        if self.height > 275. {
            words = words.child(text(tip).key("home-hint").w_full().truncate()
                .font(ui_style(16., 430.).lh(22.)).color(text_muted()));
        }

        let mut lower = col().w_full().child(composer.max_w(796.));
        if roomy && !small {
            // Real commands that run without any model.
            let mut examples = row().key("home-examples").w_full().flex_wrap().px(inset + 7.).gap(6.);
            for line in ["Open YouTube", "Set the volume to 30", "Take a screenshot"] {
                examples = examples.child(row().key(format!("example-{line}")).role("button").label(line)
                    .px(9.).h(30.).radius(15.).items_center().hover(bg_hover()).press_scale(0.97)
                    .on_press(move |s: &mut CompanionState| s.goal_edit = TextEdit::new(line))
                    .child(text(line).font(ui_style(14., 430.).lh(19.)).color(text_muted())));
            }
            // A provider notice covers this corner. The composer must not move for it.
            if s.cli_starting() { examples = examples.opacity(0.).inert(); }
            lower = lower.child(examples);
        }

        let mut stack = col().w_full().grow(1.).shrink().min_h(0.).justify_end()
            .pb(if roomy && !small { 40. } else { 92. })
            .child(words).child(lower);
        if self.compact && self.height > 420. {
            stack = stack.child(super::shell::ultra_shortcut(s, k, "home-ultra-fast").w(164.).ml(inset));
        }
        pane.children((!small || self.height > 560.).then_some(scenery)).child(stack)
    }
}

/// The end of a long sentence, cut at a word, because the newest words matter.
fn tail(line: &str, max: usize) -> String {
    if line.chars().count() <= max { return line.to_owned(); }
    let mut kept: Vec<&str> = Vec::new();
    let mut length = 0;
    for word in line.split_whitespace().rev() {
        length += word.chars().count() + 1;
        if length > max && !kept.is_empty() { break; }
        kept.push(word);
    }
    kept.reverse();
    format!("… {}", kept.join(" "))
}

// Quantization suppresses background noise and unnecessary visual updates.
pub fn level(voice: &VoiceUiState) -> f32 {
    let peak = voice
        .waveform
        .iter()
        .rev()
        .take(4)
        .copied()
        .fold(0., f32::max);
    ((peak - 0.12).max(0.) * 12.).round().min(10.) / 10.
}

pub fn navigation(s: &CompanionState) -> El {
    let item = |key: &'static str, label: &'static str, active: bool| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .px(10.)
            .h(30.)
            .center()
            .radius(7.)
            .fill(if active {
                bg_hover()
            } else {
                Color::TRANSPARENT
            })
            .hover(bg_elevated())
            .press_scale(0.96)
            .child(text(label).font(ui_style(12., 550.)).color(if active {
                text_primary()
            } else {
                text_muted()
            }))
    };
    row()
        .key("compact-navigation")
        .w_full()
        .h(BAR)
        .px(10.)
        .gap(2.)
        .items_center()
        .fill(bg_sidebar())
        .border_sides([0., 0., 1., 0.], border_subtle())
        .child(
            item(
                "mobile-timeline",
                "Timeline",
                !s.menu_open && s.tab == ActiveTab::Timeline,
            )
            .on_press(|s: &mut CompanionState| {
                s.menu_open = false;
                s.fresh_session = false;
                s.tab = ActiveTab::Timeline;
            }),
        )
        .child(
            item(
                "mobile-settings",
                "Settings",
                !s.menu_open && s.tab == ActiveTab::Models,
            )
            .on_press(|s: &mut CompanionState| {
                s.menu_open = false;
                s.tab = ActiveTab::Models;
            }),
        )
        .child(
            item("mobile-recent", "Recent", s.menu_open)
                .on_press(|s: &mut CompanionState| s.menu_open = !s.menu_open),
        )
        .child(
            text(s.cfg_snapshot.model_effort_label())
                .pl(6.)
                .grow(1.)
                .min_w(0.)
                .shrink()
                .truncate()
                .font(ui_style(11., 450.))
                .color(text_dim()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_long_sentence_keeps_its_newest_words() {
        assert_eq!(tail("open the window", 40), "open the window");
        assert_eq!(tail("open the calculator and type nine", 14), "… and type nine");
    }

    #[test]
    fn navigation_and_fields_adapt_to_window_size() {
        assert!(Layout::new((799., 720.)).compact);
        assert!(!Layout::new((800., 720.)).compact);
        assert!(Layout::new((900., 399.)).compact);
        assert!(Layout::new((499., 720.)).stack);
        assert!(!Layout::new((500., 720.)).stack);
    }
}
