//! Programs without readable controls: Paint, Excalidraw, Blender, chess. Hints for the model and checks by picture.

use super::*;

pub(super) fn is_visual_creation_step(tool: &str, in_canvas_app: bool) -> bool {
    tool == "draw_strokes" || (in_canvas_app && tool == "drag")
}

pub(super) fn is_visual_creation_batch(
    steps: &[PlannedStep],
    in_canvas_app: bool,
    goal: &str,
) -> bool {
    if steps.iter().any(|s| matches!(s.tool.as_str(), "whiteboard" | "picture")) {
        // Laid out by OpenDive, there is nothing to correct.
        return false;
    }
    if steps.iter().any(|s| s.tool == "draw_strokes") {
        return true;
    }
    if !in_canvas_app {
        return false;
    }
    let g = goal.to_ascii_lowercase();
    // Side-by-side pasting / comparing screenshots isn't freehand drawing — don't interrupt mid-paste!
    if (g.contains("paste") || g.contains("screenshot") || g.contains("side by side"))
        && !steps.iter().any(|s| s.tool == "draw_strokes")
    {
        return false;
    }
    if steps.iter().any(|s| is_visual_creation_step(&s.tool, in_canvas_app)) {
        return true;
    }
    let creation_goal = [
        "draw", "paint", "sketch", "color", "colour", "fill", "design", "illustrat",
        "diagram", "model", "sculpt", "build", "make a ", "create a ", "add a ",
        "3d ", "house", "scene", "mesh", "donut", "torus", "cube", "shape",
    ]
    .iter()
    .any(|k| g.contains(k));
    if !creation_goal {
        return false;
    }
    let mutating_canvas_steps = steps
        .iter()
        .filter(|s| {
            matches!(
                s.tool.as_str(),
                "click" | "drag" | "draw_strokes" | "hotkey" | "type_text"
            )
        })
        .count();
    mutating_canvas_steps >= 2
}

pub(super) fn capture_visual_verify_frame(
    pass: usize,
    max_passes: usize,
) -> Option<(ChatImage, u32, u32, u64, String, String)> {
    let cap_t0 = Instant::now();
    let shot = opendive_cursor::capture_screenshot(
        opendive_cursor::ScreenResolution::P360,
        opendive_cursor::ScreenshotScope::Window,
        &[],
    )
    .ok()?;
    let enc_ms = cap_t0.elapsed().as_millis() as u64;
    let kb = (shot.size_bytes + 512) / 1024;
    let max_x = shot.orig_left + shot.orig_width as i32;
    let max_y = shot.orig_top + shot.orig_height as i32;
    let note = format!(
        "[VISUAL VERIFY CHECKPOINT (PASS {}/{}) — 360p FRAME ({}x{}, {}KB)]: Screen origin=({},{}), original size={}x{}, VALID WINDOW BOUNDS x={}..{}, y={}..{}. Convert image pixel (ix,iy) to screen coords: x = {} + ix*{}/{}, y = {} + iy*{}/{} (MUST stay strictly within x={}..{}, y={}..{}!).\nClosely inspect the ACTUAL pixels in this fresh 360p screenshot! Check for:\n1) Wrong colors, unfilled white regions/window panes, white slivers/seams, or leaked bucket fills\n2) Missing details, crooked lines, occluded shapes behind opaque fills, or wrong labels\n3) Any unfinished part of the user's request (including 3D camera rotation/angle/framing in Blender)\nIf you spot ANY visible defect, fix ALL defects in ONE clean polish batch now using exact coordinates strictly inside x={}..{}, y={}..{}. ONLY reply with {{\"done\":\"<verified summary>\"}} once every requested detail and color visually matches!",
        pass,
        max_passes,
        shot.img_width,
        shot.img_height,
        kb,
        shot.orig_left,
        shot.orig_top,
        shot.orig_width,
        shot.orig_height,
        shot.orig_left,
        max_x,
        shot.orig_top,
        max_y,
        shot.orig_left,
        shot.orig_width,
        shot.img_width.max(1),
        shot.orig_top,
        shot.orig_height,
        shot.img_height.max(1),
        shot.orig_left,
        max_x,
        shot.orig_top,
        max_y,
        shot.orig_left,
        max_x,
        shot.orig_top,
        max_y,
    );
    let detail = format!(
        "Captured 360p verify frame ({}x{}, {}KB) — pass {}/{}",
        shot.img_width, shot.img_height, kb, pass, max_passes
    );
    Some((
        ChatImage {
            mime_type: shot.mime_type,
            base64_data: shot.base64_data,
        },
        shot.img_width,
        shot.img_height,
        enc_ms,
        note,
        detail,
    ))
}

/// Computes exact screen coordinates of all 20 standard Windows 11 MS Paint palette swatches
/// directly from `Color 1`, `Color 2`, and `Edit colors` UIA rects (works at any DPI / position).
pub(super) fn paint_palette_hint(snap: &UiSnapshot) -> Option<String> {
    let c1 = snap
        .nodes
        .iter()
        .find(|n| n.name.starts_with("Color 1"))?;
    let c2 = snap
        .nodes
        .iter()
        .find(|n| n.name.starts_with("Color 2"))?;
    let edit = snap
        .nodes
        .iter()
        .find(|n| n.name.eq_ignore_ascii_case("Edit colors"))?;

    let c1x = c1.center().0 as f64;
    let edit_x = edit.center().0 as f64;
    let span = edit_x - c1x;
    if span < 120.0 {
        return None;
    }
    let y2 = edit.center().1;
    let c_dy = (c2.center().1 - c1.center().1).max(20) as f64;
    let y1 = y2 - (c_dy * 0.56).round() as i32;

    const ROW1: [&str; 10] = [
        "Black", "Gray", "DarkRed", "Red", "Orange", "Yellow", "Green", "Turquoise", "Indigo",
        "Purple",
    ];
    const ROW2: [&str; 10] = [
        "White", "LightGray", "Brown", "Rose", "Gold", "Cream", "Lime", "SkyBlue", "BlueGray",
        "Lavender",
    ];

    let mut r1 = Vec::with_capacity(10);
    let mut r2 = Vec::with_capacity(10);
    for i in 0..10 {
        let x = (c1x + span * (0.116 + 0.748 * (i as f64 / 9.0))).round() as i32;
        r1.push(format!("{}({},{})", ROW1[i], x, y1));
        r2.push(format!("{}({},{})", ROW2[i], x, y2));
    }
    Some(format!(
        "EXACT MS PAINT COLOR SWATCH COORDS (click Fill first, then click swatch coord, then click interior of closed region):\n- Row1: {}\n- Row2: {}\n",
        r1.join(" "),
        r2.join(" ")
    ))
}

pub(super) fn is_chess_snap(snap: &UiSnapshot) -> bool {
    let title = snap.window.title.to_ascii_lowercase();
    let doc_url = snap
        .nodes
        .iter()
        .find(|n| n.role == "doc")
        .and_then(|n| n.value.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    title.contains("chess.com")
        || title.contains("lichess")
        || doc_url.contains("chess.com")
        || doc_url.contains("lichess.org")
}

pub(crate) fn chess_board_rect(snap: &UiSnapshot) -> Option<opendive_uia::Rect> {
    if !is_chess_snap(snap) {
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
        .map(|n| n.rect)
        .or_else(|| {
            let avatar = snap
                .nodes
                .iter()
                .find(|n| n.role == "img" && n.name.starts_with("Avatar") && n.rect.left > 100)?;
            let settings = snap.nodes.iter().find(|n| {
                n.role == "btn" && n.name == "Settings" && n.rect.left > avatar.rect.left + 260
            })?;
            let size = settings.rect.left - avatar.rect.left;
            let top = avatar.rect.bottom + 20;
            Some(opendive_uia::Rect {
                left: avatar.rect.left,
                top,
                right: avatar.rect.left + size,
                bottom: top + size,
            })
        })
}

pub(super) fn should_convert_mid_turn_wait(
    dom_changed_mid_turn: bool,
    step_idx: usize,
    planned: &PlannedStep,
) -> bool {
    dom_changed_mid_turn
        && step_idx == 0
        && planned.tool == "wait"
        && !crate::executor::has_semantic_dom_watch(&planned.args)
}

pub(crate) fn is_chess_move_number(s: &str) -> bool {
    let t = s.trim();
    let Some(num) = t.strip_suffix('.') else {
        return false;
    };
    !num.is_empty() && num.len() <= 3 && num.chars().all(|c| c.is_ascii_digit())
}

pub(crate) fn is_chess_san_move(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 2 || t.len() > 8 || t.contains(' ') {
        return false;
    }
    if matches!(t, "O-O" | "O-O-O" | "O-O+" | "O-O#" | "O-O-O+" | "O-O-O#" | "0-0" | "0-0-0") {
        return true;
    }
    let first = t.as_bytes()[0];
    let starts_ok = matches!(first, b'K' | b'Q' | b'R' | b'B' | b'N' | b'a'..=b'h');
    let has_rank = t.bytes().any(|b| matches!(b, b'1'..=b'8'));
    let chars_ok = t.bytes().all(|b| {
        matches!(
            b,
            b'K' | b'Q' | b'R' | b'B' | b'N' | b'a'..=b'h' | b'1'..=b'8' | b'x' | b'=' | b'+' | b'#' | b'!' | b'?'
        )
    });
    starts_ok && has_rank && chars_ok
}

pub(crate) fn is_chess_game_over(snap: &UiSnapshot) -> bool {
    snap.nodes.iter().any(|n| {
        let low = n.name.trim().to_ascii_lowercase();
        low == "rematch"
            || low == "new bot"
            || low.contains("you beat ")
            || low.contains("you won")
            || low.contains("by checkmate")
            || low.contains("stalemate")
            || low.contains("draw by")
            || (is_chess_san_move(n.name.trim()) && low.ends_with('#'))
    })
}

pub(super) fn should_reject_premature_chess_done(snap: &UiSnapshot, goal: &str) -> bool {
    if !is_chess_snap(snap) || is_chess_game_over(snap) {
        return false;
    }
    let g = goal.to_ascii_lowercase();
    g.split(|c: char| !c.is_alphanumeric())
        .any(|w| matches!(w, "checkmate" | "mate" | "beat" | "win"))
}

/// Extracts the visible algebraic move list and turn/game-over state from a live Chess.com /
/// Lichess UIA snapshot so the model NEVER wastes a standalone 5s `wait` turn when it's already
/// White's turn!
pub(super) fn chess_live_game_state(snap: &UiSnapshot) -> String {
    if is_chess_game_over(snap) {
        return "LIVE GAME STATE: GAME OVER. Verify the result and winner. A rematch button alone does not establish a win.\n".into();
    }

    let mut pairs: Vec<(String, Vec<String>)> = Vec::new();
    let mut cur_num: Option<String> = None;
    let mut cur_moves: Vec<String> = Vec::new();
    for node in &snap.nodes {
        if !matches!(node.role.as_str(), "text" | "btn" | "link" | "item") {
            continue;
        }
        let name = node.name.trim();
        if is_chess_move_number(name) {
            if let Some(num) = cur_num.take() {
                pairs.push((num, std::mem::take(&mut cur_moves)));
            }
            cur_num = Some(name.to_string());
        } else if cur_num.is_some() && cur_moves.len() < 2 && is_chess_san_move(name) {
            cur_moves.push(name.to_string());
        }
    }
    if let Some(num) = cur_num {
        pairs.push((num, cur_moves));
    }

    if pairs.is_empty() {
        if !snap.nodes.iter().any(|n| n.name.trim() == "Starting Position") {
            return "LIVE GAME STATE: No readable move list. Verify turn from the board.\n".into();
        }
        return "LIVE GAME STATE: New game (no moves yet) | WHITE TO MOVE NOW — play your opening move IMMEDIATELY!\n".into();
    }

    let tail_str: String = pairs
        .iter()
        .rev()
        .take(5)
        .rev()
        .map(|(num, mvs)| {
            if mvs.is_empty() {
                num.clone()
            } else {
                format!("{num} {}", mvs.join(" "))
            }
        })
        .collect::<Vec<_>>()
        .join(" ");

    let last_count = pairs.last().map(|(_, m)| m.len()).unwrap_or(0);
    let last_move = pairs
        .last()
        .and_then(|(_, m)| m.last())
        .map(String::as_str)
        .unwrap_or("");
    if last_count == 0 {
        return format!("LIVE GAME STATE: Incomplete row [{tail_str}]. Verify turn from the board.\n");
    }
    if last_count == 2 {
        format!(
            "LIVE GAME STATE: Recent moves [{tail_str}] | WHITE TO MOVE NOW (opponent already replied '{last_move}') — play your next move IMMEDIATELY; NEVER emit a standalone wait turn!\n"
        )
    } else {
        format!(
            "LIVE GAME STATE: Recent moves [{tail_str}] | Last recorded move: White '{last_move}'. If the board image already shows Black's reply, play immediately; otherwise wait(until_change:true, ms:3000).\n"
        )
    }
}

/// Dynamically computes exact screen pixel centers for all 64 squares (`a1..h8`) on Chess.com /
/// Lichess directly from the live square board UIA bounding box (zero hardcoded screen coords!).
pub(super) fn chess_board_hint(snap: &UiSnapshot) -> Option<String> {
    Some(board_hint(snap, chess_board_rect(snap)?))
}

pub(super) fn board_hint(snap: &UiSnapshot, board_rect: opendive_uia::Rect) -> String {
    let w = board_rect.width() as f64;
    let h = board_rect.height() as f64;
    let files = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'];
    let mut fx = Vec::with_capacity(8);
    let mut ry = Vec::with_capacity(8);
    for i in 0..8 {
        let cx = (board_rect.left as f64 + (i as f64 + 0.5) * w / 8.0).round() as i32;
        let cy = (board_rect.top as f64 + (i as f64 + 0.5) * h / 8.0).round() as i32;
        fx.push(format!("{}={}", files[i], cx));
        ry.push(format!("{}={}", 8 - i, cy));
    }
    let state_line = chess_live_game_state(snap);
    format!(
        "EXACT CHESS BOARD COORDS (8x8 [{},{}..{},{}], play a move with [click(from_x,from_y), click(to_x,to_y), wait(until_change:true, delay_ms:450, ms:3500)]):\n- Files (x, White at bottom): {}\n- Ranks (y, White at bottom): {}\n(If Black is at bottom, reverse files h..a and ranks 1..8.)\n{}",
        board_rect.left,
        board_rect.top,
        board_rect.right,
        board_rect.bottom,
        fx.join(" "),
        ry.join(" "),
        state_line
    )
}

/// Dynamically computes Blender's 3D Viewport and Scripting Text Editor centers from the live
/// Blender window rect so ANY 3D model can be generated in one fast native `bpy` sweep!
pub(super) fn blender_workspace_hint(snap: &UiSnapshot) -> Option<String> {
    if !snap.window.process_name.to_ascii_lowercase().contains("blender") {
        return None;
    }
    let r = snap.window.rect;
    let w = r.width();
    let h = r.height();
    if w < 300 || h < 300 {
        return None;
    }
    let vp_x = r.left + (w * 42) / 100;
    let vp_y = r.top + (h * 46) / 100;
    let te_x = r.left + (w * 52) / 100;
    let te_y = r.top + (h * 45) / 100;
    Some(format!(
        "BLENDER WORKSPACE COORDS (window [{},{}..{},{}]): 3D Viewport=({vp_x},{vp_y}), Scripting Text Editor=({te_x},{te_y}).\nFASTEST WAY TO BUILD ANY COLORED 3D SCENE IN 1 TURN: [hotkey('escape'), hotkey('ctrl+pageup'), hotkey('alt+n', x:{te_x}, y:{te_y}), clipboard_write(text:'import bpy, math\\n...', paste:true, x:{te_x}, y:{te_y}), hotkey('alt+p', x:{te_x}, y:{te_y}), hotkey('ctrl+pagedown'), hotkey('z', x:{vp_x}, y:{vp_y}), hotkey('2', x:{vp_x}, y:{vp_y}), hotkey('numpad1', x:{vp_x}, y:{vp_y}), hotkey('home', x:{vp_x}, y:{vp_y}), drag(button:'middle', dx:-150, dy:85)]. Keep ground compact (~7x7) so the hero model fills the frame, put front details (door/windows/face) on -Y, and end bpy script with bpy.ops.object.select_all(action='DESELECT')!\n",
        r.left, r.top, r.right, r.bottom
    ))
}

/// Dynamically computes clean side-by-side layout anchor coordinates inside Excalidraw's live `doc`.
pub(super) fn excalidraw_canvas_hint(snap: &UiSnapshot) -> Option<String> {
    let title = snap.window.title.to_ascii_lowercase();
    let doc = snap.nodes.iter().find(|n| n.role == "doc")?;
    let url = doc.value.as_deref().unwrap_or("").to_ascii_lowercase();
    if !title.contains("excalidraw") && !url.contains("excalidraw.com") {
        return None;
    }
    let r = doc.rect;
    let w = r.width();
    let h = r.height();
    if w < 400 || h < 300 {
        return None;
    }
    let cx = r.left + w / 2;
    let cy = r.top + (h * 48) / 100;
    let left_x = r.left + (w * 32) / 100;
    let right_x = r.left + (w * 74) / 100;
    let label_y = r.top + (h * 72) / 100;
    Some(format!(
        "EXCALIDRAW: ALWAYS select tools by stable name (`click {{\"name\":\"Ellipse\"}}`, `\"Rectangle\"`, `\"Line\"`, `\"Text\"`, `\"Selection\"`, `\"transparent\"`, `\"Send to back — Ctrl+Shift+[\"` — NEVER numeric IDs that shift when panels open!). Batch clear (`ctrl+a`, `delete`) + ALL shapes & labels in ONE single sweep! Draw enclosing circles/boxes FIRST with `\"transparent\"` fill (or switch to `\"Selection\"`, click its border, and invoke `Send to back`). Connect boxes using `[RECENT CANVAS SHAPES]` exact edge midpoints. Press `escape` or click empty canvas to deselect cleanly. CANVAS LAYOUT (doc [{},{}..{},{}]): Paste lands at Center=({cx},{cy}). For side-by-side comparison: Left slot=({left_x},{cy}), Center VS=({cx},{cy}), Right slot=({right_x},{cy}), Below-Left label=({left_x},{label_y}), Below-Right label=({right_x},{label_y}).\n",
        r.left, r.top, r.right, r.bottom
    ))
}

pub(crate) fn is_canvas_app_snap(snap: &UiSnapshot) -> bool {
    let title = snap.window.title.to_ascii_lowercase();
    let proc = snap.window.process_name.to_ascii_lowercase();
    let doc_url = snap
        .nodes
        .iter()
        .find(|n| n.role == "doc")
        .and_then(|n| n.value.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    [
        "excalidraw", "figma", "figjam", "tldraw", "miro", "canva", "whiteboard", "photopea",
        "photoshop", "krita", "gimp", "mspaint", "paint", "blender", "draw.io", "diagrams.net",
        "lucidchart", "illustrator", "chess.com", "lichess",
    ]
    .iter()
    .any(|k| title.contains(k) || proc.contains(k) || doc_url.contains(k))
}

pub(super) fn keyboard_game(snap: &UiSnapshot) -> bool {
    opendive_uia::is_browser_process(&snap.window.process_name)
        && snap.window.title.to_ascii_lowercase().split(|c: char| !c.is_alphanumeric())
            .any(|s| matches!(s, "tetris" | "tetrio"))
}

pub(super) fn needs_canvas_vision(snap: &UiSnapshot, goal: &str, round: usize) -> bool {
    #[cfg(target_os = "linux")]
    if keyboard_game(snap) || (crate::executor::cookie_window(snap) && crate::executor::repeat_game_requested(goal)) {
        return true;
    }
    let interactive_count = snap.nodes.iter().filter(|n| n.is_interactive()).count();
    if interactive_count <= 8 || is_canvas_app_snap(snap) {
        return true;
    }
    if round == 1 {
        let g = goal.to_ascii_lowercase();
        let spatial_goal = [
            "draw ", "circle", "ellipse", "rectangle", "square", "arrow", "sketch", "diagram",
            "donut", "torus", "cube", "mesh", "highlight", "annotate", "point to",
        ]
        .iter()
        .any(|k| g.contains(k));
        if spatial_goal {
            return true;
        }
    }
    false
}

pub(super) fn drawing_request(goal: &str) -> bool {
    goal.split(|c: char| !c.is_alphanumeric()).any(|word|
        matches!(word.to_ascii_lowercase().as_str(), "draw" | "sketch" | "illustrate" | "drawing")
            || has_prefix(word, &["deseneaz", "desenez", "desena", "schiteaz", "schitez", "picteaz", "pictez", "zeichn", "skizzier"]))
}

/// "Mai încearcă" (try again) or "vreau o casă 3D", which mean the picture while Paint is in front.
pub(super) fn drawing_follow_up(goal: &str) -> bool {
    goal.split(|c: char| !c.is_alphanumeric()).any(|word|
        has_prefix(word, &["incearc", "vreau", "adaug", "colore", "refa", "corect"]))
}

pub(super) fn has_prefix(word: &str, prefixes: &[&str]) -> bool {
    let word = opendive_core::romanian::fold(&word.to_lowercase());
    prefixes.iter().any(|p| word.starts_with(p))
}

pub(super) fn missing_draw_tool(summary: &str) -> bool {
    let s = summary.to_ascii_lowercase().replace('’', "'");
    ["can't draw", "cannot draw", "unable to draw", "no drawing tool", "can't access the canvas"]
        .iter().any(|phrase| s.contains(phrase))
}

#[cfg(target_os = "linux")]
pub(super) fn keyboard_window(snap: &UiSnapshot) -> bool {
    keyboard_game(snap) || crate::executor::cookie_window(snap)
}

#[cfg(not(target_os = "linux"))]
pub(super) fn keyboard_window(_: &UiSnapshot) -> bool {
    false
}
