use crate::{
    engine::Snapshot,
    fonts,
    media::{IconAtlas, ScreenshotGallery},
    model::AppModel,
    theme::{apply_theme, ThemeMode},
    ui::{draw_app, handle_keyboard},
};
use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};
use std::{sync::Arc, time::Instant};

pub struct FrameBenchResult {
    pub prepare_ms: f64,
    pub filter_avg_ms: f64,
    pub filter_p99_ms: f64,
    pub frame_avg_ms: f64,
    pub frame_p99_ms: f64,
}

/// Runs a 500-frame CPU benchmark simulating typing a search and scrolling the shelf.
pub fn run_frame_benchmark(snapshot: Snapshot, theme: ThemeMode) -> FrameBenchResult {
    let t_prep = Instant::now();
    let mut model = AppModel::new(snapshot, Some(theme));
    let prepare_ms = t_prep.elapsed().as_secs_f64() * 1000.0;

    // Measure pure filtering latency across typical keystrokes
    let queries = [
        "m", "mi", "mic", "micr", "micro", "word", "teams", "one", "note", "remote", "mail", "",
    ];
    let mut filter_samples = Vec::with_capacity(200);
    for _ in 0..16 {
        for q in &queries {
            let t0 = Instant::now();
            model.set_search((*q).to_owned());
            filter_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
    }
    model.set_search(String::new());

    // Prepare headless egui context with real embedded Inter fonts and single icon atlas
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    apply_theme(&ctx, theme, true);

    let mut icons = IconAtlas::default();
    icons.seed_from_pngs(model.entries.iter().filter_map(|e| {
        e.entry
            .icon
            .as_ref()
            .map(|p| (e.entry.app.id.clone(), Arc::clone(p)))
    }));
    icons.ensure_uploaded(&ctx);
    let mut gallery = ScreenshotGallery::Idle;

    let screen_rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 700.0));

    // Warm up 5 frames so glyph atlas is populated (steady-state scrolling & typing)
    for i in 0..5 {
        let input = RawInput {
            screen_rect: Some(screen_rect),
            time: Some(i as f64 * 0.016),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            draw_app(ui, &mut model, &icons, &mut gallery, theme, None);
        });
        let _ = ctx.tessellate(out.shapes, 1.0);
        out.textures_delta.clear();
    }

    const FRAMES: usize = 500;
    let search_script: [&str; 12] = ["m", "i", "c", "r", "o", "s", "o", "f", "t", " ", "w", "o"];
    let mut frame_samples = Vec::with_capacity(FRAMES);

    for frame in 0..FRAMES {
        let mut events = Vec::new();
        let phase = frame % 100;
        if phase < search_script.len() {
            events.push(Event::Text(search_script[phase].to_owned()));
        } else if phase == search_script.len() + 5 {
            events.push(Event::Key {
                key: Key::Escape,
                physical_key: Some(Key::Escape),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        } else {
            // Smooth scrolling down then up inside the shelf viewport
            let dy = if phase < 60 { -48.0 } else { 48.0 };
            events.push(Event::PointerMoved(Pos2::new(560.0, 360.0)));
            events.push(Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, dy),
                modifiers: Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            });
        }

        let input = RawInput {
            screen_rect: Some(screen_rect),
            time: Some(1.0 + frame as f64 * 0.016),
            events,
            ..Default::default()
        };

        let t0 = Instant::now();
        let mut out = ctx.run_ui(input, |ui| {
            handle_keyboard(ui.ctx(), &mut model);
            draw_app(ui, &mut model, &icons, &mut gallery, theme, None);
        });
        let _ = ctx.tessellate(out.shapes, 1.0);
        out.textures_delta.clear();
        frame_samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    FrameBenchResult {
        prepare_ms,
        filter_avg_ms: mean(&filter_samples),
        filter_p99_ms: percentile(&mut filter_samples, 0.99),
        frame_avg_ms: mean(&frame_samples),
        frame_p99_ms: percentile(&mut frame_samples, 0.99),
    }
}

pub fn run_bench_frames_cli(demo: bool, theme: ThemeMode) {
    let paths = crate::xdg_paths();
    let wake = Box::new(|| {});
    #[cfg(feature = "demo")]
    let engine = if demo {
        crate::engine::AppEngine::start_demo(paths, wake)
    } else {
        crate::engine::AppEngine::start(paths, wake)
    };
    #[cfg(not(feature = "demo"))]
    let engine = {
        let _ = demo;
        crate::engine::AppEngine::start(paths, wake)
    };

    let res = run_frame_benchmark(engine.initial(), theme);
    println!("prepare_ms={:.3}", res.prepare_ms);
    println!(
        "filter_avg_ms={:.4} filter_p99_ms={:.4}",
        res.filter_avg_ms, res.filter_p99_ms
    );
    println!(
        "frames=500 frame_avg_ms={:.3} frame_p99_ms={:.3}",
        res.frame_avg_ms, res.frame_p99_ms
    );
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.total_cmp(b));
    let idx = ((values.len() as f64 * p).ceil() as usize)
        .saturating_sub(1)
        .min(values.len() - 1);
    values[idx]
}
