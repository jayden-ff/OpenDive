//! Drags and strokes: reads their arguments and keeps them on the paper.

use super::*;

pub(super) fn is_3d_viewport_app(snap: &UiSnapshot) -> bool {
    let proc = snap.window.process_name.to_ascii_lowercase();
    let title = snap.window.title.to_ascii_lowercase();
    [
        "blender",
        "maya",
        "houdini",
        "cinema",
        "unity",
        "unreal",
        "godot",
        "fusion",
        "solidworks",
        "freecad",
        "zbrush",
        "nomad",
        "3dsmax",
    ]
    .iter()
    .any(|k| proc.contains(k) || title.contains(k))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedDragRequest {
    pub(super) fx: i32,
    pub(super) fy: i32,
    pub(super) tx: i32,
    pub(super) ty: i32,
    pub(super) button: MouseButton,
    pub(super) modifiers: Option<String>,
    pub(super) hold_ms: Option<u64>,
    pub(super) step_ms: Option<u64>,
    pub(super) steps: Option<i32>,
    pub(super) relative: bool,
    pub(super) is_3d: bool,
}

pub(super) fn parse_drag_request(args: &Value, last_snap: Option<&UiSnapshot>) -> Result<ParsedDragRequest> {
    let is_3d = last_snap.is_some_and(is_3d_viewport_app);
    let explicit_from = args
        .get("from_x")
        .or_else(|| args.get("start_x"))
        .or_else(|| args.get("x"))
        .and_then(|v| v.as_i64())
        .zip(
            args.get("from_y")
                .or_else(|| args.get("start_y"))
                .or_else(|| args.get("y"))
                .and_then(|v| v.as_i64()),
        );
    let (fx, fy) = if let Some((x, y)) = explicit_from {
        (x as i32, y as i32)
    } else if let Some(pt) = last_snap.and_then(viewport_hover_point) {
        pt
    } else if let Some(snap) = last_snap {
        snap.window.rect.center()
    } else if let Some((_, l, t, r, b)) = foreground_window_rect() {
        ((l + r) / 2, (t + b) / 2)
    } else {
        return Err(anyhow!("drag requires from_x/from_y or an active window"));
    };

    let explicit_to = args
        .get("to_x")
        .or_else(|| args.get("end_x"))
        .and_then(|v| v.as_i64())
        .zip(
            args.get("to_y")
                .or_else(|| args.get("end_y"))
                .and_then(|v| v.as_i64()),
        );
    let has_dx_dy = args.get("dx").is_some() || args.get("dy").is_some();
    let (tx, ty) = if let Some((x, y)) = explicit_to {
        (x as i32, y as i32)
    } else if has_dx_dy {
        let dx = args.get("dx").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let dy = args.get("dy").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        (fx + dx, fy + dy)
    } else {
        return Err(anyhow!("drag requires to_x/to_y or dx/dy"));
    };

    let explicit_button = args
        .get("button")
        .or_else(|| args.get("mouse_button"))
        .and_then(|v| v.as_str())
        .map(MouseButton::from_str_loose);
    let button = explicit_button.unwrap_or_else(|| {
        if is_3d && explicit_from.is_none() && has_dx_dy {
            MouseButton::Middle
        } else {
            MouseButton::Left
        }
    });

    let modifiers = args
        .get("modifiers")
        .or_else(|| args.get("modifier"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let relative = args
        .get("relative")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| button == MouseButton::Middle || (is_3d && modifiers.is_some()));

    let hold_ms = args
        .get("hold_ms")
        .and_then(|v| v.as_u64())
        .or(if is_3d { Some(36) } else { None });
    let steps = args
        .get("steps")
        .and_then(|v| v.as_i64())
        .map(|v| v as i32);
    let step_ms = if let Some(dur) = args.get("duration_ms").and_then(|v| v.as_u64()) {
        let s = steps.unwrap_or(28).max(4) as u64;
        Some((dur / s).clamp(2, 50))
    } else if is_3d {
        Some(8)
    } else {
        None
    };

    Ok(ParsedDragRequest {
        fx,
        fy,
        tx,
        ty,
        button,
        modifiers,
        hold_ms,
        step_ms,
        steps,
        relative,
        is_3d,
    })
}

/// For hover-routed creative / 3D apps (Blender GHOST 3D viewport, Krita, Figma, Excalidraw),
/// return the main viewport center so keyboard shortcuts route reliably into the canvas
/// even when the user's physical cursor is on another monitor or near the Dynamic Notch.
pub(super) fn viewport_hover_point(snap: &UiSnapshot) -> Option<(i32, i32)> {
    let r = snap.window.rect;
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    if w < 120 || h < 120 {
        return None;
    }
    let proc = snap.window.process_name.to_ascii_lowercase();
    let title = snap.window.title.to_ascii_lowercase();
    if proc.contains("blender") || title.contains("blender") {
        // Blender's 3D Viewport sits slightly left-of-center because Outliner + Properties sit on the right.
        return Some((r.left + (w * 42) / 100, r.top + (h * 46) / 100));
    }
    let hover_canvas = [
        "excalidraw", "figma", "tldraw", "miro", "canva", "whiteboard", "krita", "photoshop",
        "photopea", "gimp", "illustrator", "maya", "houdini", "cinema", "unity", "unreal",
        "godot", "mspaint", "paint", "draw.io", "diagrams.net",
    ]
    .iter()
    .any(|k| proc.contains(k) || title.contains(k));
    if hover_canvas {
        Some(r.center())
    } else {
        None
    }
}

pub(super) fn parse_points_array(val: &Value) -> Vec<(i32, i32)> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|pt| {
            if let Some(pair) = pt.as_array() {
                if pair.len() >= 2 {
                    return Some((pair[0].as_i64()? as i32, pair[1].as_i64()? as i32));
                }
            }
            Some((pt.get("x")?.as_i64()? as i32, pt.get("y")?.as_i64()? as i32))
        })
        .collect()
}

/// Recenter out-of-bounds geometry on new blank paper only. Use one transform
/// for every stroke so wheel centers and shared edges stay aligned.
pub(crate) fn fit_paper(args: &mut Value, [l,t,r,b]: [i32;4]) {
    let Ok(mut lines) = parse_draw_strokes_args(args) else { return };
    let mut bounds = [i32::MAX, i32::MAX, i32::MIN, i32::MIN];
    for &(x,y) in lines.iter().flatten() {
        bounds = [bounds[0].min(x),bounds[1].min(y),bounds[2].max(x),bounds[3].max(y)];
    }
    let [x0,y0,x1,y1] = bounds;
    if x0 >= l && y0 >= t && x1 <= r && y1 <= b { return; }
    let w = (x1 as f64 - x0 as f64).max(1.);
    let h = (y1 as f64 - y0 as f64).max(1.);
    let k = (0.88 * ((r-l) as f64/w).min((b-t) as f64/h)).min(1.);
    for (x,y) in lines.iter_mut().flatten() {
        *x = (((l+r) as f64 + k*(2.* *x as f64-x0 as f64-x1 as f64))*0.5).round() as i32;
        *y = (((t+b) as f64 + k*(2.* *y as f64-y0 as f64-y1 as f64))*0.5).round() as i32;
    }
    // The points already include tessellated circles and arcs.
    let smooth = args["smooth"].as_bool().unwrap_or(true);
    *args = serde_json::json!({"strokes":lines,"smooth":smooth});
}

pub(crate) fn parse_draw_strokes_args(args: &Value) -> Result<Vec<Vec<(i32, i32)>>> {
    let mut strokes: Vec<Vec<(i32, i32)>> = Vec::new();

    if let Some(raw_strokes) = args.get("strokes").and_then(|v| v.as_array()) {
        for s in raw_strokes {
            let pts = if let Some(inner) = s.get("points") {
                parse_points_array(inner)
            } else {
                parse_points_array(s)
            };
            if pts.len() >= 2 {
                strokes.push(pts);
            }
        }
    }

    if let Some(pts_val) = args.get("points") {
        let pts = parse_points_array(pts_val);
        if pts.len() >= 2 {
            strokes.push(pts);
        }
    }

    if let Some(shapes) = args.get("shapes").and_then(|v| v.as_array()) {
        for sh in shapes {
            let kind = sh
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            match kind.as_str() {
                "circle" | "oval" | "ellipse" => {
                    let cx = sh.get("cx").or_else(|| sh.get("x")).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let cy = sh.get("cy").or_else(|| sh.get("y")).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let rx = sh.get("rx").or_else(|| sh.get("r")).or_else(|| sh.get("radius")).and_then(|v| v.as_i64()).unwrap_or(40) as i32;
                    let ry = sh.get("ry").and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(rx);
                    let segs = sh.get("segments").and_then(|v| v.as_u64()).unwrap_or(32) as usize;
                    strokes.push(generate_ellipse_points(cx, cy, rx.abs().max(4), ry.abs().max(4), segs));
                }
                "arc" => {
                    let cx = sh.get("cx").or_else(|| sh.get("x")).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let cy = sh.get("cy").or_else(|| sh.get("y")).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let rx = sh.get("rx").or_else(|| sh.get("r")).or_else(|| sh.get("radius")).and_then(|v| v.as_i64()).unwrap_or(40) as i32;
                    let ry = sh.get("ry").and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(rx);
                    let start_deg = sh.get("start_deg").and_then(|v| v.as_f64()).unwrap_or(180.0);
                    let end_deg = sh.get("end_deg").and_then(|v| v.as_f64()).unwrap_or(360.0);
                    let segs = sh.get("segments").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
                    strokes.push(generate_arc_points(cx, cy, rx.abs().max(4), ry.abs().max(4), start_deg, end_deg, segs));
                }
                "rect" | "rectangle" | "box" => {
                    let x = sh.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let y = sh.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let w = sh.get("width").or_else(|| sh.get("w")).and_then(|v| v.as_i64()).unwrap_or(100) as i32;
                    let h = sh.get("height").or_else(|| sh.get("h")).and_then(|v| v.as_i64()).unwrap_or(80) as i32;
                    strokes.push(vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]);
                }
                "polygon" | "poly" => {
                    if let Some(p) = sh.get("points") {
                        let mut pts = parse_points_array(p);
                        if pts.len() >= 2 {
                            if pts.first() != pts.last() {
                                if let Some(first) = pts.first().copied() {
                                    pts.push(first);
                                }
                            }
                            strokes.push(pts);
                        }
                    }
                }
                "star" => {
                    let cx = sh.get("cx").or_else(|| sh.get("x")).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let cy = sh.get("cy").or_else(|| sh.get("y")).and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let ro = sh.get("r_outer").or_else(|| sh.get("r")).and_then(|v| v.as_i64()).unwrap_or(50) as i32;
                    let ri = sh.get("r_inner").and_then(|v| v.as_i64()).map(|v| v as i32).unwrap_or(ro / 2);
                    let tips = sh.get("tips").or_else(|| sh.get("points")).and_then(|v| v.as_u64()).unwrap_or(5) as usize;
                    strokes.push(generate_star_points(cx, cy, ro.abs().max(6), ri.abs().max(3), tips));
                }
                "line" | "curve" | "polyline" => {
                    if let Some(p) = sh.get("points") {
                        let pts = parse_points_array(p);
                        if pts.len() >= 2 {
                            strokes.push(pts);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if strokes.is_empty() {
        return Err(anyhow!(
            "draw_strokes requires 'strokes' ([[[x,y],...]]) or 'shapes' ([{{\"type\":\"circle|arc|rect|polygon|star\",...}}])"
        ));
    }
    Ok(strokes)
}
