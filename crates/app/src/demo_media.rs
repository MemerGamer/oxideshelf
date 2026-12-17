//! Made-up icons and window screenshots used exclusively by `--demo` (behind the `demo`
//! cargo feature; never compiled into release builds).

use crate::engine::Screenshot;
use oxideshelf_catalog::Category;
use std::sync::Arc;

/// Generates a crisp 96x96 made-up PNG icon for a demo catalog entry.
/// Returns `None` for a couple of entries so the letter-tile fallback is also demonstrated.
pub fn demo_icon_png(app_id: &str, category: Category) -> Option<Arc<[u8]>> {
    // Keep two entries iconless to show the letter-tile fallback in demo mode
    if matches!(app_id, "tetheron" | "kritzel") {
        return None;
    }
    const W: usize = 96;
    const H: usize = 96;
    let mut canvas = Canvas::new(W, H);

    let (top, bot, fg, accent) = match category {
        Category::Office => (
            [182, 78, 44],
            [142, 54, 28],
            [255, 250, 242],
            [244, 214, 192],
        ),
        Category::Mail => (
            [52, 102, 148],
            [36, 74, 114],
            [248, 252, 255],
            [198, 224, 246],
        ),
        Category::Notes => (
            [188, 134, 42],
            [148, 100, 26],
            [255, 252, 244],
            [248, 228, 182],
        ),
        Category::Chat => (
            [42, 126, 106],
            [28, 94, 78],
            [246, 255, 252],
            [186, 232, 218],
        ),
        Category::Files => (
            [74, 86, 152],
            [52, 62, 118],
            [248, 249, 255],
            [202, 208, 244],
        ),
        Category::Remote => (
            [126, 68, 128],
            [94, 46, 96],
            [255, 248, 255],
            [234, 198, 236],
        ),
        Category::Gaming => (
            [82, 124, 52],
            [58, 92, 36],
            [250, 255, 246],
            [204, 232, 182],
        ),
        Category::System => ([74, 92, 88], [52, 66, 63], [248, 252, 250], [198, 214, 210]),
        Category::Dev => (
            [158, 94, 42],
            [122, 68, 26],
            [255, 250, 244],
            [242, 212, 182],
        ),
    };

    canvas.fill_rounded_gradient(4.0, 4.0, 88.0, 88.0, 20.0, top, bot);

    match app_id {
        // Document sheet with lines
        "wordcraft" | "pubcraft" => {
            canvas.fill_rounded(24.0, 18.0, 48.0, 60.0, 7.0, fg);
            canvas.fill_rounded(32.0, 30.0, 32.0, 6.0, 3.0, top);
            canvas.fill_rounded(32.0, 43.0, 26.0, 5.0, 2.5, accent);
            canvas.fill_rounded(32.0, 54.0, 30.0, 5.0, 2.5, accent);
            canvas.fill_rounded(32.0, 65.0, 20.0, 5.0, 2.5, accent);
        }
        // Spreadsheet grid
        "gridcraft" => {
            canvas.fill_rounded(18.0, 22.0, 60.0, 52.0, 7.0, fg);
            canvas.fill_rounded(24.0, 28.0, 48.0, 10.0, 3.0, top);
            for row in 0..2 {
                for col in 0..3 {
                    canvas.fill_rounded(
                        24.0 + col as f32 * 17.0,
                        42.0 + row as f32 * 14.0,
                        14.0,
                        10.0,
                        2.5,
                        if (row + col) % 2 == 0 {
                            accent
                        } else {
                            [230, 224, 214]
                        },
                    );
                }
            }
        }
        // Database stacked discs
        "datacraft" => {
            for i in 0..3 {
                let y = 22.0 + i as f32 * 18.0;
                canvas.fill_rounded(22.0, y, 52.0, 14.0, 7.0, if i == 0 { fg } else { accent });
            }
        }
        // Chat bubbles
        "rusty-teams" | "ost" => {
            canvas.fill_rounded(18.0, 22.0, 46.0, 28.0, 10.0, fg);
            canvas.fill_rounded(34.0, 46.0, 44.0, 26.0, 10.0, accent);
            canvas.fill_rounded(26.0, 33.0, 28.0, 5.0, 2.5, top);
            canvas.fill_rounded(42.0, 56.0, 24.0, 5.0, 2.5, top);
        }
        // Notebook with spine rings
        "notecraft" | "onenote-viewer" => {
            canvas.fill_rounded(26.0, 18.0, 48.0, 60.0, 7.0, fg);
            for i in 0..4 {
                canvas.fill_rounded(18.0, 25.0 + i as f32 * 13.0, 14.0, 6.0, 3.0, accent);
            }
            canvas.fill_rounded(36.0, 32.0, 28.0, 5.0, 2.5, top);
            canvas.fill_rounded(36.0, 44.0, 22.0, 5.0, 2.5, accent);
            canvas.fill_rounded(36.0, 56.0, 26.0, 5.0, 2.5, accent);
        }
        // Cloud sync tiles
        "drivecraft" | "drivedeck" => {
            canvas.fill_circle(38.0, 48.0, 16.0, fg);
            canvas.fill_circle(54.0, 44.0, 19.0, fg);
            canvas.fill_rounded(24.0, 48.0, 48.0, 18.0, 9.0, fg);
            canvas.fill_rounded(36.0, 54.0, 24.0, 5.0, 2.5, top);
        }
        // Remote display monitor
        "deskvnc" => {
            canvas.fill_rounded(16.0, 20.0, 64.0, 42.0, 7.0, fg);
            canvas.fill_rounded(22.0, 26.0, 52.0, 30.0, 4.0, bot);
            canvas.fill_rounded(28.0, 32.0, 22.0, 16.0, 3.0, accent);
            canvas.fill_rounded(38.0, 66.0, 20.0, 6.0, 3.0, fg);
            canvas.fill_rounded(28.0, 72.0, 40.0, 5.0, 2.5, accent);
        }
        // Mail envelope
        "mailcraft" | "ucslabs-mailcraft" => {
            canvas.fill_rounded(16.0, 26.0, 64.0, 44.0, 7.0, fg);
            canvas.fill_rounded(24.0, 36.0, 48.0, 6.0, 3.0, accent);
            canvas.fill_rounded(30.0, 48.0, 36.0, 6.0, 3.0, top);
        }
        // Generic clean geometric glyph per category
        _ => {
            canvas.fill_rounded(22.0, 24.0, 52.0, 22.0, 7.0, fg);
            canvas.fill_rounded(22.0, 52.0, 30.0, 20.0, 7.0, accent);
            canvas.fill_rounded(56.0, 52.0, 18.0, 20.0, 7.0, fg);
        }
    }

    encode_png(W as u32, H as u32, &canvas.rgba).map(Arc::from)
}

/// Generates two made-up 480x300 window screenshots for a demo app.
pub fn demo_screenshots(app_id: &str, app_name: &str, category: Category) -> Vec<Screenshot> {
    let (accent, accent_soft, dark_variant) = match category {
        Category::Office => ([168, 68, 36], [244, 226, 216], false),
        Category::Chat => ([42, 128, 108], [218, 238, 232], true),
        Category::Notes => ([182, 128, 38], [246, 234, 206], false),
        Category::Files => ([70, 84, 150], [226, 230, 246], false),
        Category::Remote => ([122, 66, 126], [238, 224, 238], true),
        Category::Mail => ([48, 98, 144], [222, 234, 246], false),
        Category::Gaming => ([78, 122, 48], [228, 238, 218], true),
        Category::System => ([70, 88, 84], [226, 232, 230], false),
        Category::Dev => ([154, 92, 40], [242, 228, 214], true),
    };

    let mut out = Vec::new();
    if let Some(png1) = render_mock_window(app_id, accent, accent_soft, dark_variant, 0) {
        out.push(Screenshot {
            png: Arc::from(png1),
            alt: format!("{app_name} main workspace view"),
        });
    }
    if let Some(png2) = render_mock_window(app_id, accent, accent_soft, !dark_variant, 1) {
        out.push(Screenshot {
            png: Arc::from(png2),
            alt: format!("{app_name} secondary panel view"),
        });
    }
    out
}

fn render_mock_window(
    app_id: &str,
    accent: [u8; 3],
    accent_soft: [u8; 3],
    dark: bool,
    variant: usize,
) -> Option<Vec<u8>> {
    const W: usize = 480;
    const H: usize = 300;
    let mut c = Canvas::new(W, H);

    let bg = if dark { [22, 27, 26] } else { [244, 241, 235] };
    let chrome = if dark { [30, 37, 35] } else { [234, 229, 220] };
    let surface = if dark { [34, 42, 40] } else { [254, 253, 250] };
    let line = if dark { [58, 68, 65] } else { [214, 208, 198] };
    let ink = if dark { [226, 222, 214] } else { [54, 62, 58] };
    let muted = if dark {
        [126, 136, 132]
    } else {
        [154, 160, 156]
    };

    c.fill_rect(0, 0, W, H, bg);

    // Top titlebar + toolbar
    c.fill_rect(0, 0, W, 34, chrome);
    c.fill_rect(0, 34, W, 1, line);
    // Window buttons
    c.fill_circle(18.0, 17.0, 4.5, muted);
    c.fill_circle(34.0, 17.0, 4.5, muted);
    c.fill_circle(50.0, 17.0, 4.5, muted);
    // Search/title pill in toolbar
    c.fill_rounded(140.0, 9.0, 200.0, 16.0, 6.0, surface);
    c.fill_rounded(400.0, 9.0, 64.0, 16.0, 6.0, accent);

    if variant == 0 {
        // Left sidebar
        c.fill_rect(0, 35, 118, H - 35, chrome);
        c.fill_rect(118, 35, 1, H - 35, line);
        for i in 0..6 {
            let y = 52.0 + i as f32 * 30.0;
            if i == 1 {
                c.fill_rounded(
                    10.0,
                    y - 5.0,
                    98.0,
                    22.0,
                    6.0,
                    if dark { accent } else { accent_soft },
                );
                c.fill_rounded(
                    18.0,
                    y + 3.0,
                    62.0,
                    6.0,
                    3.0,
                    if dark { [20, 16, 14] } else { accent },
                );
            } else {
                c.fill_rounded(18.0, y + 3.0, 56.0 + (i % 3) as f32 * 12.0, 6.0, 3.0, muted);
            }
        }

        // Main workspace card / document / chat
        c.fill_rounded(136.0, 52.0, 326.0, 230.0, 10.0, surface);
        if matches!(app_id, "rusty-teams" | "ost") {
            // Chat messages
            for i in 0..4 {
                let y = 70.0 + i as f32 * 48.0;
                c.fill_circle(
                    162.0,
                    y + 12.0,
                    12.0,
                    if i % 2 == 0 { accent } else { accent_soft },
                );
                c.fill_rounded(184.0, y + 2.0, 90.0, 7.0, 3.0, ink);
                c.fill_rounded(
                    184.0,
                    y + 15.0,
                    220.0 - (i % 2) as f32 * 40.0,
                    6.0,
                    3.0,
                    muted,
                );
                c.fill_rounded(184.0, y + 26.0, 160.0, 6.0, 3.0, muted);
            }
        } else if matches!(app_id, "gridcraft" | "datacraft") {
            // Table/spreadsheet mockup
            c.fill_rounded(150.0, 66.0, 298.0, 24.0, 5.0, accent);
            for r in 0..5 {
                let y = 98.0 + r as f32 * 32.0;
                for col in 0..4 {
                    let x = 150.0 + col as f32 * 76.0;
                    c.fill_rounded(x, y, 68.0, 22.0, 4.0, if r % 2 == 0 { chrome } else { bg });
                }
            }
        } else {
            // Document / notebook page mockup
            c.fill_rounded(158.0, 72.0, 170.0, 14.0, 4.0, ink);
            c.fill_rounded(158.0, 96.0, 96.0, 8.0, 4.0, accent);
            for i in 0..6 {
                let y = 122.0 + i as f32 * 22.0;
                let w = if i == 5 {
                    180.0
                } else {
                    274.0 - (i % 3) as f32 * 24.0
                };
                c.fill_rounded(158.0, y, w, 8.0, 4.0, muted);
            }
        }
    } else {
        // Secondary view: two-pane inspector / dashboard
        c.fill_rounded(18.0, 52.0, 212.0, 230.0, 10.0, surface);
        c.fill_rounded(248.0, 52.0, 214.0, 230.0, 10.0, surface);

        c.fill_rounded(34.0, 70.0, 120.0, 12.0, 4.0, ink);
        for i in 0..4 {
            let y = 100.0 + i as f32 * 40.0;
            c.fill_rounded(
                34.0,
                y,
                180.0,
                28.0,
                6.0,
                if i == 0 { accent_soft } else { chrome },
            );
            c.fill_rounded(
                46.0,
                y + 10.0,
                110.0,
                7.0,
                3.0,
                if i == 0 { accent } else { ink },
            );
        }

        c.fill_rounded(266.0, 70.0, 110.0, 12.0, 4.0, ink);
        c.fill_rounded(266.0, 96.0, 178.0, 74.0, 8.0, chrome);
        c.fill_rounded(280.0, 112.0, 90.0, 10.0, 4.0, accent);
        c.fill_rounded(280.0, 132.0, 146.0, 7.0, 3.0, muted);
        c.fill_rounded(280.0, 146.0, 124.0, 7.0, 3.0, muted);
        c.fill_rounded(266.0, 186.0, 178.0, 26.0, 6.0, accent);
        c.fill_rounded(266.0, 224.0, 140.0, 7.0, 3.0, muted);
        c.fill_rounded(266.0, 240.0, 166.0, 7.0, 3.0, muted);
    }

    encode_png(W as u32, H as u32, &c.rgba)
}

struct Canvas {
    w: usize,
    h: usize,
    rgba: Vec<u8>,
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            rgba: vec![0u8; w * h * 4],
        }
    }

    fn blend(&mut self, x: usize, y: usize, rgb: [u8; 3], a: f32) {
        if x >= self.w || y >= self.h || a <= 0.0 {
            return;
        }
        let i = (y * self.w + x) * 4;
        if a >= 0.999 || self.rgba[i + 3] == 0 {
            self.rgba[i] = rgb[0];
            self.rgba[i + 1] = rgb[1];
            self.rgba[i + 2] = rgb[2];
            self.rgba[i + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
            return;
        }
        let inv = 1.0 - a;
        self.rgba[i] = (rgb[0] as f32 * a + self.rgba[i] as f32 * inv).round() as u8;
        self.rgba[i + 1] = (rgb[1] as f32 * a + self.rgba[i + 1] as f32 * inv).round() as u8;
        self.rgba[i + 2] = (rgb[2] as f32 * a + self.rgba[i + 2] as f32 * inv).round() as u8;
        self.rgba[i + 3] = 255;
    }

    fn fill_rect(&mut self, x0: usize, y0: usize, rw: usize, rh: usize, rgb: [u8; 3]) {
        let x1 = (x0 + rw).min(self.w);
        let y1 = (y0 + rh).min(self.h);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * self.w + x) * 4;
                self.rgba[i] = rgb[0];
                self.rgba[i + 1] = rgb[1];
                self.rgba[i + 2] = rgb[2];
                self.rgba[i + 3] = 255;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_rounded_gradient(
        &mut self,
        rx: f32,
        ry: f32,
        rw: f32,
        rh: f32,
        radius: f32,
        top: [u8; 3],
        bot: [u8; 3],
    ) {
        let x0 = (rx.floor().max(0.0)) as usize;
        let y0 = (ry.floor().max(0.0)) as usize;
        let x1 = ((rx + rw).ceil() as usize).min(self.w);
        let y1 = ((ry + rh).ceil() as usize).min(self.h);
        for y in y0..y1 {
            let fy = y as f32 + 0.5;
            let t = ((fy - ry) / rh).clamp(0.0, 1.0);
            let rgb = [
                (top[0] as f32 + (bot[0] as f32 - top[0] as f32) * t).round() as u8,
                (top[1] as f32 + (bot[1] as f32 - top[1] as f32) * t).round() as u8,
                (top[2] as f32 + (bot[2] as f32 - top[2] as f32) * t).round() as u8,
            ];
            for x in x0..x1 {
                let a = rounded_cov(x as f32 + 0.5, fy, rx, ry, rw, rh, radius);
                if a > 0.0 {
                    self.blend(x, y, rgb, a);
                }
            }
        }
    }

    fn fill_rounded(&mut self, rx: f32, ry: f32, rw: f32, rh: f32, radius: f32, rgb: [u8; 3]) {
        let x0 = (rx.floor().max(0.0)) as usize;
        let y0 = (ry.floor().max(0.0)) as usize;
        let x1 = ((rx + rw).ceil() as usize).min(self.w);
        let y1 = ((ry + rh).ceil() as usize).min(self.h);
        for y in y0..y1 {
            let fy = y as f32 + 0.5;
            for x in x0..x1 {
                let a = rounded_cov(x as f32 + 0.5, fy, rx, ry, rw, rh, radius);
                if a > 0.0 {
                    self.blend(x, y, rgb, a);
                }
            }
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, rgb: [u8; 3]) {
        let x0 = ((cx - r - 1.0).floor().max(0.0)) as usize;
        let y0 = ((cy - r - 1.0).floor().max(0.0)) as usize;
        let x1 = ((cx + r + 1.0).ceil() as usize).min(self.w);
        let y1 = ((cy + r + 1.0).ceil() as usize).min(self.h);
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - cy;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - cx;
                let a = (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
                if a > 0.0 {
                    self.blend(x, y, rgb, a);
                }
            }
        }
    }
}

fn rounded_cov(px: f32, py: f32, rx: f32, ry: f32, rw: f32, rh: f32, radius: f32) -> f32 {
    let cx = rx + rw * 0.5;
    let cy = ry + rh * 0.5;
    let hx = rw * 0.5 - radius;
    let hy = rh * 0.5 - radius;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
    (0.5 - dist).clamp(0.0, 1.0)
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(out)
}
