//! The one line of the notch. New words fade in where they are spoken and the line glides to keep
//! them in view. A different line drops in from above while the old one sinks away.
use super::Spring;
use fontdue::Font;
use opendive_cursor::typography::{draw_text, measure_text};
use tiny_skia::{Pixmap, PixmapPaint, FilterQuality, Transform};

const WORD: f32 = 0.16;
const SWAP: f32 = 0.2;
const FADE: f32 = 16.;

#[derive(Clone, Default)]
pub(super) struct Line {
    text: String,
    /// Seconds each word has been here.
    ages: Vec<f32>,
    old: String,
    age: f32,
    slide: Spring,
}

fn right_to_left(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FEFC}'))
}

impl Line {
    pub fn settled(text: &str) -> Self {
        let mut line = Self::default();
        line.set(text);
        line.ages.iter_mut().for_each(|a| *a = 9.);
        line.age = 9.;
        line.old.clear();
        line
    }

    fn set(&mut self, text: &str) {
        if text == self.text {
            return;
        }
        // The recognizer corrects the last words, so a shared beginning means the same sentence.
        let same = self.text.split_whitespace().zip(text.split_whitespace()).take_while(|(a, b)| a == b).count();
        let had = self.ages.len();
        let grows = same > 0 && same * 2 >= had;
        if !grows {
            self.old = std::mem::take(&mut self.text);
            self.age = 0.;
            self.slide = Spring::default();
            self.ages.clear();
        } else {
            self.ages.truncate(same);
        }
        let count = text.split_whitespace().count();
        // Words of a fresh line arrive together with it.
        self.ages.resize(count, if grows { 0. } else { 9. });
        self.text = text.to_owned();
    }

    /// `width` is the room in pixels. Returns true once nothing moves any more.
    pub fn advance(&mut self, text: &str, follow: bool, font: Option<&Font>, px: f32, width: f32, dt: f32, reduced: bool) -> bool {
        self.set(text);
        self.age += dt;
        self.ages.iter_mut().for_each(|a| *a += dt);
        if self.age >= SWAP || reduced {
            self.old.clear();
        }
        let over = (measure_text(&self.text, px, font) - width).max(0.);
        let slid = self.slide.advance(if follow { -over } else { 0. }, dt, reduced);
        // The spring's own rest is far below a pixel.
        slid && self.age >= SWAP && self.ages.iter().all(|a| *a >= WORD)
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.old.is_empty()
    }

    /// Paints into `width` pixels from `x`. Returns how far the text reaches.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, frame: &mut Pixmap, font: &Font, px: f32, x: f32, baseline: f32, width: f32, rgb: (u8, u8, u8), alpha: f32, scale: f32) -> f32 {
        let swap = (self.age / SWAP).clamp(0., 1.);
        let eased = 1. - (1. - swap).powi(3);
        if swap < 1. && !self.old.is_empty() {
            let cut = opendive_cursor::typography::fit(&self.old, px, Some(font), width);
            words(frame, font, &cut, &[], px, x, baseline + 7. * scale * eased, width, 0., rgb, alpha * (1. - eased), scale);
        }
        let (rise, alpha) = if self.age < SWAP { (-9. * scale * (1. - eased), alpha * eased) } else { (0., alpha) };
        let slide = self.slide.value;
        let full = measure_text(&self.text, px, Some(font));
        if full <= width || (slide < -0.5 && !right_to_left(&self.text)) {
            words(frame, font, &self.text, &self.ages, px, x, baseline + rise, width, slide, rgb, alpha, scale);
        } else {
            let cut = opendive_cursor::typography::fit(&self.text, px, Some(font), width);
            words(frame, font, &cut, &self.ages, px, x, baseline + rise, width, 0., rgb, alpha, scale);
        }
        full.min(width)
    }
}

#[allow(clippy::too_many_arguments)]
fn words(frame: &mut Pixmap, font: &Font, text: &str, ages: &[f32], px: f32, x: f32, baseline: f32, width: f32, slide: f32, rgb: (u8, u8, u8), alpha: f32, scale: f32) {
    if text.is_empty() || alpha <= 0.004 {
        return;
    }
    let (w, h) = (width.ceil() as u32 + 2, (px * 1.7).ceil() as u32);
    let Some(mut layer) = Pixmap::new(w.max(1), h.max(1)) else { return };
    let base = (px * 1.2) as i32;
    if right_to_left(text) || ages.iter().all(|a| *a >= WORD) {
        draw_text(&mut layer, font, text, px, slide.round() as i32, base, rgb);
    } else {
        let mut one = layer.clone();
        let mut start = 0;
        for (i, word) in text.split_inclusive(char::is_whitespace).enumerate() {
            let left = slide + measure_text(&text[..start], px, Some(font));
            start += word.len();
            let k = (ages.get(i).copied().unwrap_or(9.) / WORD).clamp(0., 1.);
            if left > width || k <= 0. {
                continue;
            }
            if k >= 1. {
                draw_text(&mut layer, font, word, px, left.round() as i32, base, rgb);
                continue;
            }
            one.fill(tiny_skia::Color::TRANSPARENT);
            draw_text(&mut one, font, word, px, left.round() as i32, base, rgb);
            layer.draw_pixmap(0, 0, one.as_ref(), &PixmapPaint { opacity: k, ..Default::default() }, Transform::identity(), None);
        }
    }
    if slide < -0.5 {
        // Older words leave under a soft edge.
        let fade = (FADE * scale).max(1.);
        for row in layer.data_mut().chunks_exact_mut(w as usize * 4) {
            for (i, pixel) in row.chunks_exact_mut(4).take(fade as usize).enumerate() {
                let k = i as f32 / fade;
                pixel.iter_mut().for_each(|c| *c = (*c as f32 * k) as u8);
            }
        }
    }
    let y = baseline - base as f32;
    // Whole pixels at rest keep the letters sharp.
    let y = if (y - y.round()).abs() < 0.02 { y.round() } else { y };
    frame.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint { opacity: alpha.min(1.), quality: FilterQuality::Bilinear, ..Default::default() },
        Transform::from_translate(x.round(), y), None);
}

#[test]
fn a_growing_sentence_keeps_its_words_and_glides() {
    let font = opendive_cursor::typography::ui_font(false);
    let mut line = Line::default();
    let step = |line: &mut Line, text: &str, seconds: f32| {
        for _ in 0..(seconds * 120.) as usize {
            line.advance(text, true, font, 14., 120., 1. / 120., false);
        }
    };
    step(&mut line, "open youtube", 0.4);
    assert!(line.old.is_empty() && line.ages.iter().all(|a| *a > WORD));
    line.advance("open youtube and go", true, font, 14., 120., 1. / 120., false);
    assert!(line.old.is_empty(), "the same sentence is not replaced");
    assert!(line.ages[0] > WORD && line.ages[3] < WORD);
    step(&mut line, "open youtube and go to the newest video", 1.);
    assert!(line.slide.value < -20.);
    line.advance("Clicking Search", false, font, 14., 120., 1. / 120., false);
    assert_eq!(line.old, "open youtube and go to the newest video");
    step(&mut line, "Clicking Search", 0.6);
    assert!(line.advance("Clicking Search", false, font, 14., 120., 1. / 120., false));
}
