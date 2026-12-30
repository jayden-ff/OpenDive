//! Finished content that goes in with one paste: whiteboards for Excalidraw and pictures from SVG.

use anyhow::{Context, Result};
use serde_json::{json, Value};

/// Background and border of the cards, in Excalidraw's own colours.
const COLORS: [(&str, &str, &str); 6] = [
    ("blue", "#a5d8ff", "#1971c2"),
    ("green", "#b2f2bb", "#2f9e44"),
    ("yellow", "#ffec99", "#f08c00"),
    ("red", "#ffc9c9", "#e03131"),
    ("purple", "#d0bfff", "#6741d9"),
    ("gray", "#e9ecef", "#495057"),
];
const CARD: f64 = 300.0;
const PAD: f64 = 18.0;
const GAP: f64 = 70.0;
const INK: &str = "#1e1e1e";

/// Breaks text into lines of `width` pixels. The hand-drawn font is about 0.55 em wide.
fn wrap(text: &str, size: f64, width: f64) -> String {
    let room = ((width / (size * 0.55)) as usize).max(8);
    let mut lines: Vec<String> = Vec::new();
    for part in text.lines() {
        let mut line = String::new();
        for word in part.split_whitespace() {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > room {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() { line.push(' '); }
            line.push_str(word);
        }
        lines.push(line);
    }
    lines.join("\n")
}

struct Board { elements: Vec<Value>, count: usize }

impl Board {
    fn add(&mut self, mut element: Value) -> String {
        self.count += 1;
        let id = format!("od-{}-{}", self.count, uuid::Uuid::new_v4().simple());
        element["id"] = json!(id);
        for (key, value) in [("angle", json!(0)), ("opacity", json!(100)), ("roughness", json!(1)), ("strokeWidth", json!(2)), ("strokeStyle", json!("solid")),
            ("fillStyle", json!("solid")), ("seed", json!(self.count)), ("version", json!(1)), ("versionNonce", json!(self.count)), ("isDeleted", json!(false)),
            ("locked", json!(false)), ("link", Value::Null), ("frameId", Value::Null), ("updated", json!(1)), ("groupIds", json!([])),
            ("backgroundColor", json!("transparent")), ("strokeColor", json!(INK)), ("boundElements", json!([])), ("roundness", Value::Null)]
        {
            if element.get(key).is_none() { element[key] = value; }
        }
        self.elements.push(element);
        id
    }

    /// Adds text and returns its height.
    fn text(&mut self, text: &str, (x, y): (f64, f64), size: f64, width: f64, align: &str, group: &str, color: &str) -> f64 {
        if text.trim().is_empty() { return 0.0; }
        let text = wrap(text, size, width);
        let height = text.lines().count() as f64 * size * 1.25;
        self.add(json!({"type": "text", "x": x, "y": y, "width": width, "height": height, "text": text, "originalText": text, "fontSize": size, "fontFamily": 5,
            "textAlign": align, "verticalAlign": "top", "containerId": null, "lineHeight": 1.25, "autoResize": false, "strokeColor": color, "groupIds": [group]}));
        height
    }

    fn arrow(&mut self, from: &str, to: &str, start: (f64, f64), end: (f64, f64), label: Option<&str>) {
        let (dx, dy) = (end.0 - start.0, end.1 - start.1);
        let id = self.add(json!({"type": "arrow", "x": start.0, "y": start.1, "width": dx.abs(), "height": dy.abs(), "points": [[0, 0], [dx, dy]],
            "startArrowhead": null, "endArrowhead": "arrow", "lastCommittedPoint": null, "elbowed": false, "roundness": {"type": 2},
            "startBinding": {"elementId": from, "focus": 0, "gap": 6}, "endBinding": {"elementId": to, "focus": 0, "gap": 6}}));
        for element in &mut self.elements {
            if element["id"] == from || element["id"] == to {
                element["boundElements"].as_array_mut().expect("set above").push(json!({"id": id, "type": "arrow"}));
            }
        }
        if let Some(label) = label.filter(|l| !l.is_empty()) {
            self.text(label, (start.0 + dx / 2.0 - 60.0, start.1 + dy / 2.0 - 28.0), 16.0, 120.0, "center", &id, "#495057");
        }
    }
}

struct Card<'a> { heading: String, text: &'a str, color: usize }

impl Card<'_> {
    fn height(&self) -> f64 {
        let part = |t: &str, size: f64| if t.trim().is_empty() { 0.0 } else { wrap(t, size, CARD - 2.0 * PAD).lines().count() as f64 * size * 1.25 };
        let (heading, text) = (part(&self.heading, 24.0), part(self.text, 18.0));
        2.0 * PAD + heading + text + if heading > 0.0 && text > 0.0 { 10.0 } else { 0.0 }
    }

    fn put(&self, board: &mut Board, x: f64, y: f64, height: f64) -> String {
        let (_, fill, line) = COLORS[self.color];
        let group = uuid::Uuid::new_v4().to_string();
        let id = board.add(json!({"type": "rectangle", "x": x, "y": y, "width": CARD, "height": height, "backgroundColor": fill, "strokeColor": line,
            "roundness": {"type": 3}, "groupIds": [group]}));
        let used = board.text(&self.heading, (x + PAD, y + PAD), 24.0, CARD - 2.0 * PAD, "center", &group, line);
        board.text(self.text, (x + PAD, y + PAD + used + if used > 0.0 { 10.0 } else { 0.0 }), 18.0, CARD - 2.0 * PAD, "left", &group, INK);
        id
    }
}

/// The clipboard text Excalidraw turns into shapes when it is pasted.
pub fn whiteboard(args: &Value) -> Result<String> {
    let cards: Vec<Card> = args["cards"].as_array().context("whiteboard needs 'cards'")?.iter().enumerate().map(|(i, c)| Card {
        // A date and a name, "1931 | New building", stand below each other.
        heading: c["heading"].as_str().unwrap_or("").replace(" | ", "\n"),
        text: c["text"].as_str().or(c.as_str()).unwrap_or(""),
        color: c["color"].as_str().and_then(|n| COLORS.iter().position(|(name, ..)| *name == n)).unwrap_or(i % 5),
    }).filter(|c| !c.heading.trim().is_empty() || !c.text.trim().is_empty()).collect();
    anyhow::ensure!(!cards.is_empty(), "whiteboard needs at least one card with a heading or text");
    let layout = args["layout"].as_str().unwrap_or("grid");
    let mut board = Board { elements: Vec::new(), count: 0 };
    let title = args["title"].as_str().unwrap_or("");
    let mut places: Vec<(String, f64, f64, f64)> = Vec::new();

    if layout == "mindmap" {
        let (left, right): (Vec<_>, Vec<_>) = cards.iter().enumerate().partition(|(i, _)| i % 2 == 1);
        let tall = |side: &[(usize, &Card)]| side.iter().map(|(_, c)| c.height() + 30.0).sum::<f64>() - 30.0;
        let (w, h) = (320.0, wrap(title, 28.0, 240.0).lines().count() as f64 * 35.0 + 60.0);
        let group = uuid::Uuid::new_v4().to_string();
        let middle = board.add(json!({"type": "ellipse", "x": -w / 2.0, "y": -h / 2.0, "width": w, "height": h, "backgroundColor": "#e9ecef", "groupIds": [group]}));
        board.text(title, (-120.0, -h / 2.0 + 30.0), 28.0, 240.0, "center", &group, INK);
        for (side, sign) in [(&right, 1.0), (&left, -1.0)] {
            let mut y = -tall(side) / 2.0;
            for (_, card) in side {
                let height = card.height();
                let x = if sign > 0.0 { w / 2.0 + 130.0 } else { -w / 2.0 - 130.0 - CARD };
                let id = card.put(&mut board, x, y, height);
                board.arrow(&middle, &id, (sign * (w / 2.0 + 6.0), 0.0), (if sign > 0.0 { x - 6.0 } else { x + CARD + 6.0 }, y + height / 2.0), None);
                y += height + 30.0;
            }
        }
    } else {
        let per_row = match cards.len() { 1..=4 => cards.len(), 5 | 6 | 9 => 3, _ => 4 };
        let wide = per_row as f64 * (CARD + GAP) - GAP;
        let group = uuid::Uuid::new_v4().to_string();
        let mut y = board.text(title, (0.0, 0.0), 40.0, wide.max(CARD), "center", &group, INK);
        if y > 0.0 { y += 40.0; }
        let in_line = matches!(layout, "timeline" | "flow");
        for (n, row) in cards.chunks(per_row).enumerate() {
            let turned = n % 2 == 1;
            let height = row.iter().map(Card::height).fold(0.0, f64::max);
            for (i, card) in row.iter().enumerate() {
                // A line of cards turns at the end of a row, so no arrow has to cross the board.
                let column = if in_line && turned { per_row - 1 - i } else { i };
                let x = column as f64 * (CARD + GAP);
                places.push((card.put(&mut board, x, y, height), x, y, height));
            }
            y += height + GAP;
        }
        let mut links: Vec<(usize, usize, Option<&str>)> = args["links"].as_array().into_iter().flatten()
            .filter_map(|l| Some((l[0].as_u64()? as usize, l[1].as_u64()? as usize, l[2].as_str()))).collect();
        if links.is_empty() && in_line {
            links = (1..places.len()).map(|i| (i - 1, i, None)).collect();
        }
        for (from, to, label) in links {
            let (Some(a), Some(b)) = (places.get(from).cloned(), places.get(to).cloned()) else { continue };
            if from == to { continue; }
            let (start, end) = if a.2 == b.2 {
                let right = b.1 > a.1;
                ((a.1 + if right { CARD + 6.0 } else { -6.0 }, a.2 + a.3 / 2.0), (b.1 + if right { -6.0 } else { CARD + 6.0 }, b.2 + b.3 / 2.0))
            } else {
                let down = b.2 > a.2;
                ((a.1 + CARD / 2.0, if down { a.2 + a.3 + 6.0 } else { a.2 - 6.0 }), (b.1 + CARD / 2.0, if down { b.2 - 6.0 } else { b.2 + b.3 + 6.0 }))
            };
            board.arrow(&a.0, &b.0, start, end, label);
        }
    }
    Ok(json!({"type": "excalidraw/clipboard", "elements": board.elements, "files": {}}).to_string())
}

/// Draws an SVG on white, as large as fits into `max`. Returns width, height and RGBA pixels.
pub fn picture(svg: &str, max: (u32, u32)) -> Result<(u32, u32, Vec<u8>)> {
    use resvg::{tiny_skia, usvg};
    static FONTS: std::sync::LazyLock<usvg::FontdbResolver> = std::sync::LazyLock::new(usvg::FontdbResolver::system);
    let mut svg = svg.trim().to_string();
    if !svg.contains("xmlns=") { svg = svg.replacen("<svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"", 1); }
    // Nothing is loaded from the disk or the network.
    let options = usvg::Options { font_family: "Arial".into(), ..Default::default() };
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver { resolve_string: Box::new(|_, _, _| None), ..Default::default() },
        font: &*FONTS,
    };
    let tree = usvg::Tree::from_str(&svg, &options, &resolvers).context("the SVG is not valid")?;
    let size = tree.size();
    let scale = (max.0 as f32 / size.width()).min(max.1 as f32 / size.height());
    let (w, h) = ((size.width() * scale).round().max(1.0) as u32, (size.height() * scale).round().max(1.0) as u32);
    let mut pixels = tiny_skia::Pixmap::new(w, h).context("the picture is too large")?;
    pixels.fill(tiny_skia::Color::WHITE);
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixels.as_mut());
    Ok((w, h, pixels.take()))
}

/// "1152 × 648px" in the status bar of Paint.
pub fn paper_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once('×')?;
    let number = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>().trim_end_matches("px").parse::<u32>().ok();
    Some((number(w)?, number(h)?)).filter(|(w, h)| (50..=4000).contains(w) && (50..=4000).contains(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whiteboard_becomes_shapes_without_overlaps() {
        for layout in ["timeline", "grid", "mindmap"] {
            let cards: Vec<Value> = (0..5).map(|i| json!({"heading": format!("19{i}0"), "text": "The school gets a new building with a library. ".repeat(i + 1)})).collect();
            let text = whiteboard(&json!({"title": "100 years of our school", "layout": layout, "cards": cards})).unwrap();
            if let Ok(dir) = std::env::var("OPENDIVE_BOARDS") { std::fs::write(format!("{dir}/{layout}.json"), &text).unwrap(); }
            let board: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(board["type"], "excalidraw/clipboard");
            let of = |kind: &str| board["elements"].as_array().unwrap().iter().filter(|e| e["type"] == kind).cloned().collect::<Vec<_>>();
            let boxes = of("rectangle");
            assert_eq!(boxes.len(), 5);
            assert_eq!(of("arrow").len(), match layout { "timeline" => 4, "grid" => 0, _ => 5 });
            let n = |e: &Value, k: &str| e[k].as_f64().unwrap();
            if layout == "timeline" {
                assert!(of("arrow").iter().all(|a| n(a, "width") < 1.0 || n(a, "height") < 1.0), "only straight arrows");
            }
            for (i, a) in boxes.iter().enumerate() {
                for b in &boxes[i + 1..] {
                    let apart = n(a, "x") + n(a, "width") < n(b, "x") || n(b, "x") + n(b, "width") < n(a, "x")
                        || n(a, "y") + n(a, "height") < n(b, "y") || n(b, "y") + n(b, "height") < n(a, "y");
                    assert!(apart, "{layout}");
                }
            }
        }
        assert!(whiteboard(&json!({"cards": []})).is_err());
    }

    #[test]
    fn a_picture_is_drawn_on_white_and_loads_nothing() {
        let svg = r##"<svg viewBox="0 0 200 100"><rect x="50" y="25" width="100" height="50" fill="#ff0000"/><image href="/etc/passwd" width="9" height="9"/></svg>"##;
        let (w, h, pixels) = picture(svg, (1000, 600)).unwrap();
        assert_eq!((w, h), (1000, 500));
        assert_eq!(pixels[..4], [255, 255, 255, 255]);
        let middle = ((250 * w + 500) * 4) as usize;
        assert_eq!(pixels[middle..middle + 4], [255, 0, 0, 255]);
        assert_eq!(paper_size("1152 × 648px"), Some((1152, 648)));
        assert_eq!(paper_size("Untitled"), None);
        assert!(picture("<p>no</p>", (100, 100)).is_err());
    }
}
