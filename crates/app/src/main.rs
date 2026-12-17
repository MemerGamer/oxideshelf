#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bench;
#[cfg(feature = "demo")]
mod demo_media;
mod engine;
mod fonts;
mod icon;
mod media;
mod model;
mod self_update;
mod theme;
mod ui;

use crate::{
    engine::{AppEngine, AppId, Command, Paths},
    media::{DecodedMedia, IconAtlas, MediaDecoder, ScreenshotGallery},
    model::AppModel,
    theme::{apply_theme, palette, ThemeMode},
    ui::{active_theme, draw_app, handle_keyboard},
};
use egui::{ViewportBuilder, ViewportCommand};
use std::{env, path::PathBuf, process, sync::Arc, time::Instant};

pub(crate) fn xdg_paths() -> Paths {
    oxideshelf_core::default_paths()
}

struct CliOptions {
    bench_startup: bool,
    bench_frames: bool,
    #[cfg(feature = "demo")]
    demo: bool,
    theme: Option<ThemeMode>,
    width: f32,
    height: f32,
    select: Option<String>,
    search: Option<String>,
}

impl Default for CliOptions {
    fn default() -> Self {
        Self {
            bench_startup: false,
            bench_frames: false,
            #[cfg(feature = "demo")]
            demo: false,
            theme: None,
            width: 1040.0,
            height: 700.0,
            select: None,
            search: None,
        }
    }
}

fn parse_args() -> Result<CliOptions, String> {
    let mut opts = CliOptions::default();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bench-startup" => opts.bench_startup = true,
            "--bench-frames" => opts.bench_frames = true,
            #[cfg(feature = "demo")]
            "--demo" => opts.demo = true,
            "--theme" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--theme requires 'light' or 'dark'".to_owned())?;
                opts.theme = Some(match val.as_str() {
                    "light" => ThemeMode::Light,
                    "dark" => ThemeMode::Dark,
                    other => {
                        return Err(format!("unknown theme '{other}' (use 'light' or 'dark')"))
                    }
                });
            }
            "--width" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--width requires a number".to_owned())?;
                let w: f32 = val.parse().map_err(|_| format!("invalid width '{val}'"))?;
                opts.width = w.max(480.0);
            }
            "--height" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--height requires a number".to_owned())?;
                let h: f32 = val.parse().map_err(|_| format!("invalid height '{val}'"))?;
                opts.height = h.max(420.0);
            }
            "--select" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--select requires an app id".to_owned())?;
                opts.select = Some(val);
            }
            "--search" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--search requires a query".to_owned())?;
                opts.search = Some(val);
            }
            "-h" | "--help" => {
                print_help();
                process::exit(0);
            }
            "-V" | "--version" => {
                println!("oxideshelf {}", env!("CARGO_PKG_VERSION"));
                process::exit(0);
            }
            other => return Err(format!("unknown option '{other}' (try --help)")),
        }
    }
    Ok(opts)
}

fn print_help() {
    println!("Oxideshelf — desktop launcher for Rust alternatives to Microsoft apps on Linux");
    println!();
    println!("Usage: oxideshelf [OPTIONS]");
    println!();
    println!("Options:");
    println!("  --bench-startup         Measure start-to-first-frame time and exit");
    println!("  --bench-frames          Benchmark 500 search/scroll frames and exit");
    #[cfg(feature = "demo")]
    println!("  --demo                  Load sample entries covering every UI state");
    println!("  --theme <light|dark>    Override the system colour theme");
    println!("  --width <px>            Initial window width (default 1040, minimum 480)");
    println!("  --height <px>           Initial window height (default 700)");
    println!("  --select <id>           Open the details pane for an app on launch");
    println!("  --search <text>         Pre-fill the search box on launch");
    println!("  -V, --version           Print version");
    println!("  -h, --help              Print this help");
}

struct WindowGeometry {
    pos: Option<[f32; 2]>,
    size: [f32; 2],
}

fn load_window_geometry(path: &std::path::Path) -> Option<WindowGeometry> {
    let text = std::fs::read_to_string(path).ok()?;
    let nums: Vec<f32> = text
        .split_whitespace()
        .filter_map(|s| s.parse::<f32>().ok())
        .collect();
    if nums.len() == 4 && nums[2] >= 480.0 && nums[3] >= 420.0 {
        Some(WindowGeometry {
            pos: Some([nums[0], nums[1]]),
            size: [nums[2], nums[3]],
        })
    } else if nums.len() == 2 && nums[0] >= 480.0 && nums[1] >= 420.0 {
        Some(WindowGeometry {
            pos: None,
            size: [nums[0], nums[1]],
        })
    } else {
        None
    }
}

fn save_window_geometry(path: &std::path::Path, geom: &WindowGeometry) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let content = match geom.pos {
        Some([x, y]) => format!("{x:.0} {y:.0} {:.0} {:.0}\n", geom.size[0], geom.size[1]),
        None => format!("{:.0} {:.0}\n", geom.size[0], geom.size[1]),
    };
    let _ = std::fs::write(path, content);
}

const MAX_THEME_FILE_BYTES: u64 = 64;

/// On Linux the theme is a setting in the XDG config folder.
#[cfg(target_os = "linux")]
pub(crate) fn resolve_theme_path(
    home: Option<&std::ffi::OsStr>,
    xdg_config_home: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let config_dir = xdg_config_home
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            home.filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".config"))
        })?;
    Some(config_dir.join("oxideshelf").join("theme.txt"))
}

#[cfg(target_os = "linux")]
fn theme_preference_path() -> Option<PathBuf> {
    resolve_theme_path(
        env::var_os("HOME").as_deref(),
        env::var_os("XDG_CONFIG_HOME").as_deref(),
    )
}

/// macOS and Windows keep it beside the launcher's other files.
#[cfg(not(target_os = "linux"))]
fn theme_preference_path() -> Option<PathBuf> {
    Some(xdg_paths().data_root().join("theme.txt"))
}

pub(crate) fn load_theme_preference(path: &std::path::Path) -> Option<ThemeMode> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_THEME_FILE_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    match text.trim() {
        "light" => Some(ThemeMode::Light),
        "dark" => Some(ThemeMode::Dark),
        _ => None,
    }
}

pub(crate) fn save_theme_preference(path: &std::path::Path, mode: ThemeMode) {
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let value = match mode {
        ThemeMode::Light => "light\n",
        ThemeMode::Dark => "dark\n",
    };
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        if std::fs::metadata(path).is_ok_and(|m| m.file_type().is_file()) {
            let _ = std::fs::write(path, value);
        }
        return;
    }
    let tmp = path.with_file_name(format!(".theme.txt.tmp-{}", process::id()));
    if std::fs::write(&tmp, value).is_ok() && std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

struct OxideshelfApp {
    engine: AppEngine,
    media: MediaDecoder,
    icons: IconAtlas,
    gallery: ScreenshotGallery,
    model: AppModel,
    applied_theme: Option<ThemeMode>,
    reduce_motion: bool,
    started_at: Instant,
    bench_startup: bool,
    bench_printed: bool,
    initial_refresh_sent: bool,
    auto_refresh: bool,
    painted_frames: u32,
    window_shown: bool,
    log_wakeups: bool,
    geometry_path: Option<PathBuf>,
    last_geometry: Option<WindowGeometry>,
    theme_path: Option<PathBuf>,
}

impl OxideshelfApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        opts: &CliOptions,
        started_at: Instant,
        paths: Paths,
        geometry_path: Option<PathBuf>,
        theme_path: Option<PathBuf>,
        saved_theme: Option<ThemeMode>,
    ) -> Self {
        fonts::install_fonts(&cc.egui_ctx);

        let wake_ctx = cc.egui_ctx.clone();
        let wake_shared: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            wake_ctx.request_repaint();
        });
        let wake_for_engine = Arc::clone(&wake_shared);
        let wake = Box::new(move || {
            wake_for_engine();
        });

        #[cfg(feature = "demo")]
        let (engine, is_demo) = if opts.demo {
            (AppEngine::start_demo(paths, wake), true)
        } else {
            (AppEngine::start(paths, wake), false)
        };
        #[cfg(not(feature = "demo"))]
        let (engine, is_demo) = (AppEngine::start(paths, wake), false);

        let media = MediaDecoder::start(wake_shared);

        let initial = engine.initial();
        let mut icons = IconAtlas::default();
        icons.seed_from_pngs(initial.entries.iter().filter_map(|e| {
            e.icon
                .as_ref()
                .map(|png| (e.app.id.clone(), Arc::clone(png)))
        }));
        icons.ensure_uploaded(&cc.egui_ctx);

        let mut model = AppModel::new(initial, opts.theme.or(saved_theme));
        model.set_dismissed_update(
            theme_path
                .as_deref()
                .and_then(|theme| self_update::load_dismissed(&self_update::dismissed_path(theme))),
        );
        model.apply_events(engine.poll());

        if let Some(ref q) = opts.search {
            model.set_search(q.clone());
        }
        let mut gallery = ScreenshotGallery::Idle;
        if let Some(ref id) = opts.select {
            let app_id = AppId(id.clone());
            model.select_app(Some(app_id.clone()));
            gallery.start_loading(app_id);
        }

        let reduce_motion = detect_reduced_motion();
        let initial_theme = active_theme(&cc.egui_ctx, &model);
        apply_theme(&cc.egui_ctx, initial_theme, reduce_motion);
        let log_wakeups = env::var("OXIDESHELF_LOG_WAKEUPS").as_deref() == Ok("1");

        let mut app = Self {
            engine,
            media,
            icons,
            gallery,
            model,
            applied_theme: Some(initial_theme),
            reduce_motion,
            started_at,
            bench_startup: opts.bench_startup,
            bench_printed: false,
            initial_refresh_sent: false,
            auto_refresh: !opts.bench_startup && !is_demo,
            painted_frames: 0,
            window_shown: false,
            log_wakeups,
            geometry_path,
            last_geometry: None,
            theme_path,
        };
        app.flush_commands();
        app
    }

    fn flush_commands(&mut self) {
        for cmd in self.model.drain_commands() {
            if let engine::Command::LoadScreenshots { ref app } = cmd {
                self.gallery.start_loading(app.clone());
            }
            self.engine.send(cmd);
        }
    }

    fn pump_events_and_media(&mut self, ctx: &egui::Context) {
        let events = self.engine.poll();
        self.model.apply_events(events);

        if !self.model.incoming_icons.is_empty() {
            let icons = std::mem::take(&mut self.model.incoming_icons);
            self.media.decode_icons(icons);
        }
        if !self.model.incoming_screenshots.is_empty() {
            let batches = std::mem::take(&mut self.model.incoming_screenshots);
            for (app, images) in batches {
                self.media.decode_screenshots(app, images);
            }
        }
        if self.model.screenshots_cleared {
            self.model.screenshots_cleared = false;
            self.gallery.clear();
        }

        for decoded in self.media.poll() {
            match decoded {
                DecodedMedia::Icons(items) => {
                    self.icons.insert_decoded(items);
                    self.icons.ensure_uploaded(ctx);
                }
                DecodedMedia::Screenshots { app, images } => {
                    if self.model.selected_id.as_ref() == Some(&app) {
                        self.gallery.set_decoded(ctx, app, images);
                    }
                }
                DecodedMedia::FullScreenshot { app, index, image } => {
                    if self.model.screenshot_lightbox_open
                        && self.model.selected_id.as_ref() == Some(&app)
                    {
                        self.gallery.set_full_decoded(ctx, &app, index, image);
                    }
                }
            }
        }
    }
}

impl eframe::App for OxideshelfApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Poll engine and media decoder events even while hidden so the first painted frame is current.
        self.pump_events_and_media(ctx);

        if !self.window_shown {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        }

        if self.bench_startup && self.painted_frames >= 1 && !self.bench_printed {
            self.bench_printed = true;
            let ms = self.started_at.elapsed().as_secs_f64() * 1000.0;
            println!("startup_ms={ms:.2}");
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pump_events_and_media(&ctx);

        let mode = active_theme(&ctx, &self.model);
        if self.applied_theme != Some(mode) {
            apply_theme(&ctx, mode, self.reduce_motion);
            self.applied_theme = Some(mode);
        }

        handle_keyboard(&ctx, &mut self.model);
        draw_app(
            ui,
            &mut self.model,
            &self.icons,
            &mut self.gallery,
            mode,
            None,
        );

        // Free screenshot textures immediately when details close
        if self.model.screenshots_cleared || self.model.selected_id.is_none() {
            self.model.screenshots_cleared = false;
            self.model.screenshot_lightbox_open = false;
            self.gallery.clear();
        } else if let Some(ref sel) = self.model.selected_id {
            if !self.gallery.is_for(sel) {
                self.gallery.start_loading(sel.clone());
            } else if !self.model.screenshot_lightbox_open {
                self.gallery.close_lightbox();
            } else if let Some((app, index, png)) = self.gallery.pending_full_request() {
                self.media.decode_full_screenshot(app, index, png);
            }
        }

        self.flush_commands();

        if self.model.theme_save_requested {
            self.model.theme_save_requested = false;
            if let (Some(path), Some(mode)) = (&self.theme_path, self.model.theme_override) {
                save_theme_preference(path, mode);
            }
        }

        if let Some(version) = self.model.take_update_dismissal() {
            if let Some(theme) = &self.theme_path {
                self_update::save_dismissed(&self_update::dismissed_path(theme), &version);
            }
        }

        self.painted_frames = self.painted_frames.saturating_add(1);

        if self.geometry_path.is_some() {
            let (inner, outer) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect));
            if let Some(ir) = inner {
                let sz = ir.size();
                if sz.x >= 480.0 && sz.y >= 420.0 {
                    let pos = outer.map(|o| [o.min.x, o.min.y]);
                    self.last_geometry = Some(WindowGeometry {
                        pos,
                        size: [sz.x, sz.y],
                    });
                }
            }
        }

        if !self.window_shown {
            self.window_shown = true;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        }

        // Trigger a single background catalog refresh once the first frame has finished painting.
        if self.auto_refresh && !self.initial_refresh_sent && self.painted_frames == 1 {
            self.initial_refresh_sent = true;
            self.model.mark_refresh_started();
            self.engine.send(Command::Refresh);
        }

        if self.bench_startup && self.painted_frames == 1 {
            // Request one follow-up wakeup right after the first frame is presented
            // so startup_ms includes GL paint and swap_buffers.
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let (Some(path), Some(geom)) = (&self.geometry_path, &self.last_geometry) {
            save_window_geometry(path, geom);
        }
        if self.log_wakeups {
            eprintln!("painted_frames={}", self.painted_frames);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let mode = self.applied_theme.unwrap_or(ThemeMode::Light);
        palette(mode).bg.to_normalized_gamma_f32()
    }
}

fn detect_reduced_motion() -> bool {
    for var in ["OXIDESHELF_REDUCE_MOTION", "PREFERS_REDUCED_MOTION"] {
        if let Ok(v) = env::var(var) {
            if v == "1" || v.eq_ignore_ascii_case("true") {
                return true;
            }
        }
    }
    if let Ok(v) = env::var("GTK_ENABLE_ANIMATIONS") {
        if v == "0" {
            return true;
        }
    }
    false
}

fn main() {
    let started_at = Instant::now();

    let opts = match parse_args() {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("oxideshelf: {msg}");
            process::exit(2);
        }
    };

    if opts.bench_frames {
        #[cfg(feature = "demo")]
        let demo = opts.demo;
        #[cfg(not(feature = "demo"))]
        let demo = false;
        bench::run_bench_frames_cli(demo, opts.theme.unwrap_or(ThemeMode::Light));
        return;
    }

    let paths = xdg_paths();
    let custom_size = opts.width != 1040.0 || opts.height != 700.0;
    let persist_geometry = !opts.bench_startup && !custom_size;
    let geometry_path = persist_geometry.then(|| paths.data_root().join("window.txt"));
    let theme_path = theme_preference_path();
    let saved_theme = if opts.theme.is_some() {
        None
    } else {
        theme_path.as_deref().and_then(load_theme_preference)
    };

    let mut viewport = ViewportBuilder::default()
        .with_title("Oxideshelf")
        .with_app_id("io.github.memergamer.oxideshelf")
        .with_inner_size([opts.width, opts.height])
        .with_min_inner_size([480.0, 420.0])
        .with_icon(icon::window_icon())
        .with_visible(false);

    if let Some(ref gpath) = geometry_path {
        if let Some(saved) = load_window_geometry(gpath) {
            viewport = viewport.with_inner_size(saved.size);
            if let Some(pos) = saved.pos {
                viewport = viewport.with_position(pos);
            }
        }
    }

    let native_options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        persist_window: false,
        ..Default::default()
    };

    if let Err(err) = eframe::run_native(
        "Oxideshelf",
        native_options,
        Box::new(move |cc| {
            Ok(Box::new(OxideshelfApp::new(
                cc,
                &opts,
                started_at,
                paths,
                geometry_path,
                theme_path,
                saved_theme,
            )))
        }),
    ) {
        eprintln!("oxideshelf: failed to start window: {err}");
        process::exit(1);
    }
}

#[cfg(test)]
mod tests;
