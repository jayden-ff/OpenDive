//! Which part of the screen a picture shows, and marks drawn on it.

use super::*;

/// Computes a clean, chrome-free content/canvas crop region for Paint, Blender 3D Viewport,
/// or browser web canvases (Excalidraw/Figma/whiteboards) without hardcoding screen sizes.
pub(super) fn smart_content_crop_scope(snap: Option<&UiSnapshot>) -> Option<ScreenshotScope> {
    let snap = snap?;
    let r = snap.window.rect;
    let w = r.width();
    let h = r.height();
    if w < 120 || h < 120 {
        return None;
    }
    let proc = snap.window.process_name.to_ascii_lowercase();
    let title = snap.window.title.to_ascii_lowercase();

    // MS Paint: crop tightly to the painted (or blank) canvas (strips dark backdrop, ribbon & status bar!)
    if proc.contains("mspaint") {
        if let Ok(shot) = capture_screenshot(ScreenResolution::P360, ScreenshotScope::Window, &[]) {
            if let Some([l, t, right, b]) = shot.painted_canvas() {
                let cw = (right - l).max(80);
                let ch = (b - t).max(80);
                return Some(ScreenshotScope::Region {
                    left: l,
                    top: t,
                    width: cw,
                    height: ch,
                });
            }
        }
        return Some(ScreenshotScope::Region {
            left: r.left + (w * 19) / 100,
            top: r.top + (h * 25) / 100,
            width: (w * 62) / 100,
            height: (h * 68) / 100,
        });
    }

    // Blender: crop cleanly to the 3D Viewport (excludes Outliner, Properties & Timeline!)
    if proc.contains("blender") {
        return Some(ScreenshotScope::Region {
            left: r.left + (w * 4) / 100,
            top: r.top + (h * 11) / 100,
            width: (w * 74) / 100,
            height: (h * 75) / 100,
        });
    }

    // Browser web canvas (Excalidraw, Figma, etc.): crop to `doc` element, trimming top toolbar
    if let Some(doc) = snap.nodes.iter().find(|n| n.role == "doc" && n.rect.width() > 200) {
        let top_trim = if title.contains("excalidraw") {
            (doc.rect.height() * 11) / 100
        } else {
            0
        };
        let bottom_trim = if title.contains("excalidraw") {
            (doc.rect.height() * 8) / 100
        } else {
            0
        };
        let cw = doc.rect.width().max(80);
        let ch = (doc.rect.height() - top_trim - bottom_trim).max(80);
        return Some(ScreenshotScope::Region {
            left: doc.rect.left,
            top: doc.rect.top + top_trim,
            width: cw,
            height: ch,
        });
    }

    None
}

pub(super) fn parse_region_scope(args: &Value, last_snap: Option<&UiSnapshot>) -> Option<ScreenshotScope> {
    if let Some(arr) = args.get("region").and_then(|v| v.as_array()) {
        if arr.len() >= 4 {
            let x = arr[0].as_i64()? as i32;
            let y = arr[1].as_i64()? as i32;
            let w = arr[2].as_i64()? as i32;
            let h = arr[3].as_i64()? as i32;
            if w > 4 && h > 4 {
                return Some(ScreenshotScope::Region {
                    left: x,
                    top: y,
                    width: w,
                    height: h,
                });
            }
        }
    }
    if let (Some(x), Some(y), Some(w), Some(h)) = (
        args.get("x").and_then(|v| v.as_i64()),
        args.get("y").and_then(|v| v.as_i64()),
        args.get("width").or_else(|| args.get("w")).and_then(|v| v.as_i64()),
        args.get("height").or_else(|| args.get("h")).and_then(|v| v.as_i64()),
    ) {
        if w > 4 && h > 4 {
            return Some(ScreenshotScope::Region {
                left: x as i32,
                top: y as i32,
                width: w as i32,
                height: h as i32,
            });
        }
    }
    let id = args.get("id").and_then(|v| v.as_str());
    let name = args.get("name").and_then(|v| v.as_str());
    if id.is_some() || name.is_some() {
        if let Some(node) = last_snap.and_then(|s| s.find_node(id, name)) {
            let pad = 16;
            let w = (node.rect.width() + pad * 2).max(24);
            let h = (node.rect.height() + pad * 2).max(24);
            return Some(ScreenshotScope::Region {
                left: node.rect.left - pad,
                top: node.rect.top - pad,
                width: w,
                height: h,
            });
        }
    }
    None
}

pub(super) fn extract_annotation_uia_keyword(label: &str) -> Option<String> {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Strip trailing parenthetical counts like "Releases (6)" -> "Releases"
    let base = trimmed.split('(').next().unwrap_or(trimmed).trim();
    let base = base
        .strip_suffix(" section")
        .or_else(|| base.strip_suffix(" button"))
        .or_else(|| base.strip_suffix(" card"))
        .or_else(|| base.strip_suffix(" area"))
        .or_else(|| base.strip_suffix(" link"))
        .unwrap_or(base)
        .trim();
    let wc = base.split_whitespace().count();
    if base.len() >= 3 && wc >= 1 && wc <= 3 {
        Some(base.to_string())
    } else {
        None
    }
}

pub(super) fn parse_single_annotation(
    obj: &Value,
    last_snap: Option<&UiSnapshot>,
    default_color: Option<&str>,
    default_label: Option<&str>,
    shot_tr: Option<ShotTransform>,
) -> Option<Vec<AnnotationItem>> {
    let color = obj
        .get("color")
        .and_then(|v| v.as_str())
        .or(default_color)
        .map(|s| s.to_string());
    let label = obj
        .get("label")
        .or_else(|| obj.get("text"))
        .and_then(|v| v.as_str())
        .or(default_label)
        .map(|s| s.to_string());
    let kind = obj
        .get("type")
        .or_else(|| obj.get("shape"))
        .and_then(|v| v.as_str())
        .unwrap_or("box")
        .to_ascii_lowercase();

    // Auto-resolve UIA element id / name into exact screen bounding box + optional pointer arrow!
    let id = obj.get("id").and_then(|v| v.as_str());
    let name = obj.get("name").and_then(|v| v.as_str());
    if id.is_some() || name.is_some() {
        if let Some(node) = last_snap.and_then(|s| s.find_node(id, name)) {
            let pad = 6;
            let x = node.rect.left - pad;
            let y = node.rect.top - pad;
            let w = (node.rect.width() + pad * 2).max(24);
            let h = (node.rect.height() + pad * 2).max(20);
            let lbl = label.or_else(|| {
                (!node.name.is_empty()).then(|| node.name.clone())
            });
            let mut out = Vec::new();
            if kind == "circle" || kind == "oval" {
                out.push(AnnotationItem::Circle {
                    cx: x + w / 2,
                    cy: y + h / 2,
                    rx: (w / 2).max(16),
                    ry: Some((h / 2).max(14)),
                    color: color.clone(),
                    label: lbl,
                });
            } else {
                out.push(AnnotationItem::Box {
                    x,
                    y,
                    width: w,
                    height: h,
                    color: color.clone(),
                    label: lbl,
                    fill_alpha: None,
                });
            }
            if obj.get("arrow").and_then(|v| v.as_bool()).unwrap_or(false) {
                out.push(AnnotationItem::Arrow {
                    from_x: x - 68,
                    from_y: y - 34,
                    to_x: x - 4,
                    to_y: y + h / 2,
                    color,
                    label: None,
                });
            }
            return Some(out);
        }
    }

    match kind.as_str() {
        "arrow" => Some(vec![AnnotationItem::Arrow {
            from_x: obj.get("from_x").or_else(|| obj.get("x1"))?.as_i64()? as i32,
            from_y: obj.get("from_y").or_else(|| obj.get("y1"))?.as_i64()? as i32,
            to_x: obj.get("to_x").or_else(|| obj.get("x2"))?.as_i64()? as i32,
            to_y: obj.get("to_y").or_else(|| obj.get("y2"))?.as_i64()? as i32,
            color,
            label,
        }]),
        "circle" | "oval" | "ellipse" => Some(vec![AnnotationItem::Circle {
            cx: obj.get("cx").or_else(|| obj.get("x"))?.as_i64()? as i32,
            cy: obj.get("cy").or_else(|| obj.get("y"))?.as_i64()? as i32,
            rx: obj.get("rx").or_else(|| obj.get("r")).or_else(|| obj.get("radius"))?.as_i64()? as i32,
            ry: obj.get("ry").and_then(|v| v.as_i64()).map(|v| v as i32),
            color,
            label,
        }]),
        "line" | "polyline" | "stroke" | "freehand" => {
            let pts = obj.get("points").map(parse_points_array).unwrap_or_default();
            if pts.len() < 2 {
                return None;
            }
            Some(vec![AnnotationItem::Line {
                points: pts,
                color,
                width: obj.get("width").and_then(|v| v.as_f64()).map(|v| v as f32),
            }])
        }
        "label" | "text" | "callout" => Some(vec![AnnotationItem::Label {
            x: obj.get("x")?.as_i64()? as i32,
            y: obj.get("y")?.as_i64()? as i32,
            text: label?,
            color,
        }]),
        _ => {
            // 1. Exact zero-math image-pixel rectangle `img_rect: [ix1, iy1, ix2, iy2]` or `ix, iy`!
            if let Some(tr) = shot_tr {
                if let Some(ir) = obj
                    .get("img_rect")
                    .or_else(|| obj.get("image_rect"))
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 4)
                {
                    let (x, y, w, h) = tr.to_screen_rect(
                        ir[0].as_f64()?,
                        ir[1].as_f64()?,
                        ir[2].as_f64()?,
                        ir[3].as_f64()?,
                    );
                    return Some(vec![AnnotationItem::Box {
                        x,
                        y,
                        width: w,
                        height: h,
                        color,
                        label,
                        fill_alpha: obj.get("fill_alpha").and_then(|v| v.as_u64()).map(|v| v as u8),
                    }]);
                }
                if let (Some(ix), Some(iy)) = (
                    obj.get("ix").and_then(|v| v.as_f64()),
                    obj.get("iy").and_then(|v| v.as_f64()),
                ) {
                    let (x, y, w, h) = match (
                        obj.get("iw").or_else(|| obj.get("width")).or_else(|| obj.get("w")).and_then(|v| v.as_f64()),
                        obj.get("ih").or_else(|| obj.get("height")).or_else(|| obj.get("h")).and_then(|v| v.as_f64()),
                    ) {
                        (Some(iw), Some(ih)) => tr.to_screen_rect(ix, iy, ix + iw, iy + ih),
                        _ => {
                            let (sx, sy) = tr.to_screen_point(ix, iy);
                            (sx - 60, sy - 24, 120, 48)
                        }
                    };
                    return Some(vec![AnnotationItem::Box {
                        x,
                        y,
                        width: w,
                        height: h,
                        color,
                        label,
                        fill_alpha: obj.get("fill_alpha").and_then(|v| v.as_u64()).map(|v| v as u8),
                    }]);
                }
            }
            // 2. Screen-space `[x1, y1, x2, y2]` under `rect` / `bbox` / `bounds` (common on Gemini models!)
            if let Some(rect_arr) = obj
                .get("rect")
                .or_else(|| obj.get("bbox"))
                .or_else(|| obj.get("bounds"))
                .and_then(|v| v.as_array())
                .filter(|a| a.len() == 4)
            {
                let x1 = rect_arr[0].as_i64()? as i32;
                let y1 = rect_arr[1].as_i64()? as i32;
                let x2 = rect_arr[2].as_i64()? as i32;
                let y2 = rect_arr[3].as_i64()? as i32;
                return Some(vec![AnnotationItem::Box {
                    x: x1.min(x2),
                    y: y1.min(y2),
                    width: (x2 - x1).abs().max(12),
                    height: (y2 - y1).abs().max(12),
                    color,
                    label,
                    fill_alpha: obj.get("fill_alpha").and_then(|v| v.as_u64()).map(|v| v as u8),
                }]);
            }
            let x = obj.get("x")?.as_i64()? as i32;
            let y = obj.get("y")?.as_i64()? as i32;
            let (bx, by, w, h) = match (
                obj.get("width").or_else(|| obj.get("w")).and_then(|v| v.as_i64()),
                obj.get("height").or_else(|| obj.get("h")).and_then(|v| v.as_i64()),
            ) {
                (Some(w), Some(h)) => (x, y, (w as i32).max(12), (h as i32).max(12)),
                _ => {
                    // Graceful point-highlight default when model passes `{x, y, label}` without w/h
                    let dw = 110;
                    let dh = 42;
                    (x - dw / 2, y - dh / 2, dw, dh)
                }
            };
            Some(vec![AnnotationItem::Box {
                x: bx,
                y: by,
                width: w,
                height: h,
                color,
                label,
                fill_alpha: obj.get("fill_alpha").and_then(|v| v.as_u64()).map(|v| v as u8),
            }])
        }
    }
}

pub(super) fn parse_annotation_args(
    args: &Value,
    last_snap: Option<&UiSnapshot>,
    shot_tr: Option<ShotTransform>,
) -> Result<Vec<AnnotationItem>> {
    let mut out = Vec::new();
    let explicit_coords_used = args.get("id").is_none() && args.get("name").is_none();
    let top_color = args.get("color").and_then(|v| v.as_str());
    let top_label = args
        .get("label")
        .or_else(|| args.get("text"))
        .and_then(|v| v.as_str());
    if let Some(items) = args.get("items").and_then(|v| v.as_array()) {
        for item in items {
            if let Some(parsed) = parse_single_annotation(item, last_snap, top_color, top_label, shot_tr) {
                out.extend(parsed);
            }
        }
    } else if let Some(parsed) = parse_single_annotation(args, last_snap, None, None, shot_tr) {
        out.extend(parsed);
    }
    if out.is_empty() {
        return Err(anyhow!(
            "annotate_screen requires 'id'/'name' (UIA target), explicit box/circle/arrow/line/label args, or 'items' array"
        ));
    }
    // Catch unconverted 480p/360p screenshot pixel coords on multi-monitor setups (e.g. y=55 when
    // active window is on an upper monitor at y=-2171..-61) so highlights ALWAYS land on the target!
    if explicit_coords_used {
        if let Some(win) = last_snap.map(|s| s.window.rect).filter(|r| !r.is_empty()) {
            let margin = 140;
            for item in &out {
                let pt = match item {
                    AnnotationItem::Box { x, y, width, height, .. } => (*x + *width / 2, *y + *height / 2),
                    AnnotationItem::Circle { cx, cy, .. } => (*cx, *cy),
                    AnnotationItem::Label { x, y, .. } => (*x, *y),
                    AnnotationItem::Arrow { to_x, to_y, .. } => (*to_x, *to_y),
                    AnnotationItem::Line { points, .. } => points.first().copied().unwrap_or((win.left, win.top)),
                };
                let dropped_y_sign = win.bottom < 0 && pt.1 > 0;
                let dropped_x_sign = win.right < 0 && pt.0 > 0;
                if dropped_y_sign
                    || dropped_x_sign
                    || pt.0 < win.left - margin
                    || pt.0 > win.right + margin
                    || pt.1 < win.top - margin
                    || pt.1 > win.bottom + margin
                {
                    return Err(anyhow!(
                        "annotate_screen coord ({},{}) is outside active window [{},{}..{},{}] — convert screenshot (ix,iy) pixels to real screen coords using the screenshot formula (or pass UIA id/name)!",
                        pt.0, pt.1, win.left, win.top, win.right, win.bottom
                    ));
                }
            }
        }
    }
    Ok(out)
}

/// Computes a clamped square native-pixel crop region (`crop_side x crop_side`) centered on
/// `center` strictly inside `win_rect` (supports negative multi-monitor coordinates cleanly).
pub(super) fn compute_foveated_crop(
    center: (i32, i32),
    win_rect: (i32, i32, i32, i32),
    crop_side: i32,
) -> (i32, i32, i32, i32) {
    let (wl, wt, wr, wb) = win_rect;
    let ww = (wr - wl).max(1);
    let wh = (wb - wt).max(1);
    let cw = crop_side.clamp(64, ww);
    let ch = crop_side.clamp(64, wh);
    let mut left = center.0 - cw / 2;
    let mut top = center.1 - ch / 2;
    if left < wl {
        left = wl;
    }
    if top < wt {
        top = wt;
    }
    if left + cw > wr {
        left = (wr - cw).max(wl);
    }
    if top + ch > wb {
        top = (wb - ch).max(wt);
    }
    (left, top, left + cw, top + ch)
}

/// Two-stage foveated local visual grounding via `Dive-Vision-0.8B` (Skydive-style local hands):
/// 1. Stage 1 (Coarse): captures a crisp `480p` foreground window frame and locates coarse `(cx, cy)`.
/// 2. Stage 2 (1:1 Native Zoom): captures a crisp `448x448` lossless-scale region centered on `(cx, cy)`
///    (when the window is larger than 560px) and refines `(fx, fy)` for sub-5px click/highlight accuracy!
pub(super) async fn ground_visual_foveated(
    desc: &str,
    hint_rect: Option<(i32, i32, i32, i32)>,
) -> Option<((i32, i32), u64, bool)> {
    let shot = tokio::task::spawn_blocking(|| {
        capture_screenshot(ScreenResolution::P480, ScreenshotScope::Window, &[])
    })
    .await
    .ok()?
    .ok()?;
    let win_rect = (
        shot.orig_left,
        shot.orig_top,
        shot.orig_left + shot.orig_width,
        shot.orig_top + shot.orig_height,
    );
    let effective_rect = if shot.orig_width > 0 && shot.orig_height > 0 {
        win_rect
    } else {
        hint_rect?
    };
    let (coarse_pt, ms1) = tokio::time::timeout(
        Duration::from_millis(1600),
        opendive_providers::shared_onejev().locate_visual_point(
            desc,
            &shot.base64_data,
            effective_rect,
        ),
    )
    .await
    .ok()?
    .ok()??;

    // Stage 2: 1:1 native pixel crop refinement when the window is larger than our crop tile.
    let win_w = effective_rect.2 - effective_rect.0;
    let win_h = effective_rect.3 - effective_rect.1;
    if win_w > 560 || win_h > 560 {
        let crop_rect = compute_foveated_crop(coarse_pt, effective_rect, 448);
        let scope = ScreenshotScope::Region {
            left: crop_rect.0,
            top: crop_rect.1,
            width: crop_rect.2 - crop_rect.0,
            height: crop_rect.3 - crop_rect.1,
        };
        if let Ok(Ok(zoom_shot)) = tokio::task::spawn_blocking(move || {
            capture_screenshot(ScreenResolution::P480, scope, &[])
        })
        .await
        {
            if let Ok(Ok(Some((fine_pt, ms2)))) = tokio::time::timeout(
                Duration::from_millis(1400),
                opendive_providers::shared_onejev().locate_visual_point(
                    desc,
                    &zoom_shot.base64_data,
                    crop_rect,
                ),
            )
            .await
            {
                return Some((fine_pt, ms1 + ms2, true));
            }
        }
    }
    Some((coarse_pt, ms1, false))
}
