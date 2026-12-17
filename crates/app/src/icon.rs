use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use oxideshelf_catalog::Status;

/// Generates a crisp 64x64 RGBA window icon procedurally without any image decoding crate.
pub fn window_icon() -> egui::IconData {
    const SIZE: usize = 64;
    let mut rgba = vec![0u8; SIZE * SIZE * 4];

    for y in 0..SIZE {
        for x in 0..SIZE {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let alpha = rounded_rect_coverage(fx, fy, 3.0, 3.0, 58.0, 58.0, 13.0);
            if alpha <= 0.0 {
                continue;
            }
            // Subtle vertical terracotta gradient matching the SVG icon
            let t = ((fy - 3.0) / 58.0).clamp(0.0, 1.0);
            let mut r = lerp(180.0, 139.0, t);
            let mut g = lerp(76.0, 53.0, t);
            let mut b = lerp(41.0, 25.0, t);

            // Upper shelf tiles
            let tile1 = rounded_rect_coverage(fx, fy, 13.0, 15.0, 9.0, 12.0, 2.0);
            let tile2 = rounded_rect_coverage(fx, fy, 25.0, 18.0, 11.0, 9.0, 2.0);
            let tile3 = rounded_rect_coverage(fx, fy, 39.0, 13.0, 12.0, 14.0, 2.0);
            // Upper plank
            let plank1 = rounded_rect_coverage(fx, fy, 10.0, 29.0, 44.0, 4.5, 2.25);
            // Lower shelf tiles
            let tile4 = rounded_rect_coverage(fx, fy, 14.0, 37.0, 17.0, 8.0, 2.0);
            let tile5 = rounded_rect_coverage(fx, fy, 34.0, 35.0, 16.0, 10.0, 2.0);
            // Lower plank
            let plank2 = rounded_rect_coverage(fx, fy, 10.0, 47.0, 44.0, 4.5, 2.25);

            let warm_sand = tile2.max(tile4);
            if warm_sand > 0.0 {
                r = lerp(r, 243.0, warm_sand);
                g = lerp(g, 223.0, warm_sand);
                b = lerp(b, 200.0, warm_sand);
            }

            let cream = tile1.max(tile3).max(tile5).max(plank1).max(plank2);
            if cream > 0.0 {
                r = lerp(r, 255.0, cream);
                g = lerp(g, 250.0, cream);
                b = lerp(b, 240.0, cream);
            }

            let idx = (y * SIZE + x) * 4;
            rgba[idx] = r.round() as u8;
            rgba[idx + 1] = g.round() as u8;
            rgba[idx + 2] = b.round() as u8;
            rgba[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }

    egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn rounded_rect_coverage(px: f32, py: f32, rx: f32, ry: f32, rw: f32, rh: f32, radius: f32) -> f32 {
    let cx = rx + rw * 0.5;
    let cy = ry + rh * 0.5;
    let hx = rw * 0.5 - radius;
    let hy = rh * 0.5 - radius;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
    (0.5 - dist).clamp(0.0, 1.0)
}

/// Paints the small brand shelf mark inside `rect`.
pub fn paint_shelf_mark(painter: &Painter, rect: Rect) {
    let s = rect.width() / 64.0;
    let o = rect.min;
    let r = |x: f32, y: f32, w: f32, h: f32| -> Rect {
        Rect::from_min_size(o + Vec2::new(x * s, y * s), Vec2::new(w * s, h * s))
    };

    painter.rect_filled(
        rect,
        CornerRadius::same((13.0 * s).round() as u8),
        Color32::from_rgb(168, 69, 36),
    );
    let cream = Color32::from_rgb(255, 250, 240);
    let sand = Color32::from_rgb(243, 223, 200);
    let cr = CornerRadius::same((2.0 * s).max(1.0).round() as u8);

    painter.rect_filled(r(13.0, 15.0, 9.0, 12.0), cr, cream);
    painter.rect_filled(r(25.0, 18.0, 11.0, 9.0), cr, sand);
    painter.rect_filled(r(39.0, 13.0, 12.0, 14.0), cr, cream);
    painter.rect_filled(r(10.0, 29.0, 44.0, 4.5), cr, cream);
    painter.rect_filled(r(14.0, 37.0, 17.0, 8.0), cr, sand);
    painter.rect_filled(r(34.0, 35.0, 16.0, 10.0), cr, cream);
    painter.rect_filled(r(10.0, 47.0, 44.0, 4.5), cr, cream);
}

pub fn paint_search(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center() - Vec2::new(1.5, 1.5);
    let radius = rect.width() * 0.30;
    let stroke = Stroke::new(1.6, color);
    painter.circle_stroke(c, radius, stroke);
    let dir = Vec2::new(0.707, 0.707);
    painter.line_segment([c + dir * radius, c + dir * (radius + 4.5)], stroke);
}

pub fn paint_refresh(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width() * 0.34;
    let stroke = Stroke::new(1.6, color);
    let steps = 14;
    let start = -std::f32::consts::FRAC_PI_4;
    let sweep = std::f32::consts::TAU * 0.78;
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let a = start + sweep * (i as f32 / steps as f32);
        pts.push(c + Vec2::new(a.cos() * r, a.sin() * r));
    }
    painter.add(Shape::line(pts, stroke));
    let tip = c + Vec2::new(start.cos() * r, start.sin() * r);
    painter.line_segment([tip, tip + Vec2::new(-4.0, -0.5)], stroke);
    painter.line_segment([tip, tip + Vec2::new(-0.5, -4.2)], stroke);
}

pub fn paint_close(painter: &Painter, rect: Rect, color: Color32) {
    let inset = rect.width() * 0.28;
    let r = rect.shrink(inset);
    let stroke = Stroke::new(1.6, color);
    painter.line_segment([r.left_top(), r.right_bottom()], stroke);
    painter.line_segment([r.right_top(), r.left_bottom()], stroke);
}

pub fn paint_back(painter: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let w = rect.width() * 0.28;
    let stroke = Stroke::new(1.7, color);
    painter.line_segment([Pos2::new(c.x + w, c.y), Pos2::new(c.x - w, c.y)], stroke);
    painter.line_segment(
        [Pos2::new(c.x - w, c.y), Pos2::new(c.x - 0.5, c.y - w)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(c.x - w, c.y), Pos2::new(c.x - 0.5, c.y + w)],
        stroke,
    );
}

pub fn paint_theme_icon(painter: &Painter, rect: Rect, dark: bool, color: Color32) {
    let c = rect.center();
    let stroke = Stroke::new(1.5, color);
    if dark {
        // Sun icon (switch to light)
        let r = rect.width() * 0.20;
        painter.circle_stroke(c, r, stroke);
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::FRAC_PI_4;
            let dir = Vec2::new(a.cos(), a.sin());
            painter.line_segment([c + dir * (r + 2.2), c + dir * (r + 4.2)], stroke);
        }
    } else {
        // Geometrically exact crescent moon formed by two intersecting circles
        let r1 = rect.width() * 0.34;
        let d = r1 * 0.62;
        let r2 = r1 * 0.84;
        // Center of cutout circle offset up-right by angle -pi/4
        let dir = Vec2::new(
            std::f32::consts::FRAC_1_SQRT_2,
            -std::f32::consts::FRAC_1_SQRT_2,
        );
        let c2 = c + dir * d;
        // Intersection angle on outer circle relative to `dir`
        let cos_alpha = ((r1 * r1 + d * d - r2 * r2) / (2.0 * r1 * d)).clamp(-1.0, 1.0);
        let alpha = cos_alpha.acos();
        let base = -std::f32::consts::FRAC_PI_4;
        // Outer arc goes the long way around from base + alpha to base + TAU - alpha
        let a_start = base + alpha;
        let a_end = base + std::f32::consts::TAU - alpha;
        let steps = 16;
        let mut pts = Vec::with_capacity(steps * 2 + 2);
        for i in 0..=steps {
            let a = a_start + (a_end - a_start) * (i as f32 / steps as f32);
            pts.push(c + Vec2::new(a.cos() * r1, a.sin() * r1));
        }
        // Inner arc goes from the second intersection back to the first around c2
        let p_from = *pts.last().expect("moon intersection 2");
        let p_to = pts[0];
        let b_from = (p_from.y - c2.y).atan2(p_from.x - c2.x);
        let mut b_to = (p_to.y - c2.y).atan2(p_to.x - c2.x);
        while b_to > b_from {
            b_to -= std::f32::consts::TAU;
        }
        for i in 1..steps {
            let a = b_from + (b_to - b_from) * (i as f32 / steps as f32);
            pts.push(c2 + Vec2::new(a.cos() * r2, a.sin() * r2));
        }
        painter.add(Shape::closed_line(pts, stroke));
    }
}

pub fn paint_external(painter: &Painter, rect: Rect, color: Color32) {
    let r = rect.shrink(rect.width() * 0.22);
    let stroke = Stroke::new(1.4, color);
    painter.line_segment([r.left_bottom(), r.right_top()], stroke);
    painter.line_segment([r.right_top(), Pos2::new(r.right() - 4.5, r.top())], stroke);
    painter.line_segment([r.right_top(), Pos2::new(r.right(), r.top() + 4.5)], stroke);
}

/// Paints a distinct geometric status indicator so status never relies on colour alone.
pub fn paint_status_glyph(painter: &Painter, center: Pos2, status: Status, color: Color32) {
    match status {
        Status::Usable => {
            // Solid filled circle
            painter.circle_filled(center, 3.5, color);
        }
        Status::Early => {
            // Hollow ring with inner dot
            painter.circle_stroke(center, 3.5, Stroke::new(1.4, color));
        }
        Status::Experimental => {
            // Small diamond
            let d = 3.8;
            let pts = vec![
                Pos2::new(center.x, center.y - d),
                Pos2::new(center.x + d, center.y),
                Pos2::new(center.x, center.y + d),
                Pos2::new(center.x - d, center.y),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
    }
}
