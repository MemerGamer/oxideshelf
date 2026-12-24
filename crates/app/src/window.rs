//! The size and place of the window from one start to the next, and what the person sees when
//! there is no window.

use std::path::Path;

pub const MIN_SIZE: [f32; 2] = [480.0, 420.0];
/// Written after the numbers in the geometry file. Older versions skip the word.
const MAXIMIZED: &str = "maximized";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    /// The outer position. Wayland does not tell it.
    pub pos: Option<[f32; 2]>,
    /// The size of the inside when the window is not maximized.
    pub size: [f32; 2],
    pub maximized: bool,
}

fn large_enough([width, height]: [f32; 2]) -> bool {
    width >= MIN_SIZE[0] && height >= MIN_SIZE[1]
}

pub fn load(path: &Path) -> Option<Geometry> {
    parse(&std::fs::read_to_string(path).ok()?)
}

fn parse(text: &str) -> Option<Geometry> {
    let numbers: Vec<f32> = text
        .split_whitespace()
        .filter_map(|word| word.parse().ok())
        .filter(|number: &f32| number.is_finite())
        .collect();
    let (pos, size) = match numbers[..] {
        [x, y, width, height] => (Some([x, y]), [width, height]),
        [width, height] => (None, [width, height]),
        _ => return None,
    };
    large_enough(size).then(|| Geometry {
        pos,
        size,
        maximized: text.split_whitespace().any(|word| word == MAXIMIZED),
    })
}

fn to_text(geometry: &Geometry) -> String {
    let [width, height] = geometry.size;
    let mut text = match geometry.pos {
        Some([x, y]) => format!("{x:.0} {y:.0} {width:.0} {height:.0}"),
        None => format!("{width:.0} {height:.0}"),
    };
    if geometry.maximized {
        text.push(' ');
        text.push_str(MAXIMIZED);
    }
    text.push('\n');
    text
}

pub fn save(path: &Path, geometry: &Geometry) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, to_text(geometry));
}

/// What to remember after a frame. While the window is maximized or fills the screen, the size
/// and place from before are kept, so that "restore" still has them after the next start.
/// On Linux the desktop does this, and `keep_normal` is false.
pub fn observe(
    viewport: &egui::ViewportInfo,
    last: Option<Geometry>,
    keep_normal: bool,
) -> Option<Geometry> {
    let maximized = keep_normal && viewport.maximized == Some(true);
    if maximized || (keep_normal && viewport.fullscreen == Some(true)) {
        return last.map(|last| Geometry { maximized, ..last });
    }
    let Some(inner) = viewport.inner_rect else {
        return last;
    };
    let size = [inner.width(), inner.height()];
    if !large_enough(size) {
        return last;
    }
    Some(Geometry {
        pos: viewport.outer_rect.map(|outer| [outer.min.x, outer.min.y]),
        size,
        maximized: false,
    })
}

/// Whether so much of the title bar lies on a screen that the window can be moved with it.
/// All rectangles are `[x, y, width, height]`.
fn can_be_grabbed(window: [i32; 4], screens: &[[i32; 4]]) -> bool {
    const BAR: i32 = 24;
    const WIDTH: i32 = 100;
    // Windows places a maximized or snapped window a few pixels outside the screen.
    const EDGE: i32 = 10;
    let [x, y, width, _] = window;
    screens.iter().any(|&[left, top, across, down]| {
        let seen = (x + width).min(left + across) - x.max(left);
        seen >= WIDTH && y >= top - EDGE && y + BAR <= top + down
    })
}

/// Moves the window, which is still hidden, to the main screen when the screen it was on is gone.
/// On Linux the desktop does this.
pub fn bring_back(cc: &eframe::CreationContext<'_>) {
    if cfg!(target_os = "linux") {
        return;
    }
    let Some(window) = cc.winit_window() else {
        return;
    };
    let Ok(at) = window.outer_position() else {
        return;
    };
    // Pixels mean different lengths on each Mac screen, so compare in points there.
    let unit = |scale: f64| {
        if cfg!(target_os = "macos") {
            scale
        } else {
            1.0
        }
    };
    let rect = |x: i32, y: i32, width: u32, height: u32, scale: f64| {
        [x as f64, y as f64, width as f64, height as f64].map(|v| (v / unit(scale)) as i32)
    };
    let size = window.outer_size();
    let own = rect(at.x, at.y, size.width, size.height, window.scale_factor());
    let screens: Vec<[i32; 4]> = window
        .available_monitors()
        .map(|screen| {
            let (at, size) = (screen.position(), screen.size());
            rect(at.x, at.y, size.width, size.height, screen.scale_factor())
        })
        .collect();
    if screens.is_empty() || can_be_grabbed(own, &screens) {
        return;
    }
    if let Some(screen) = window
        .primary_monitor()
        .or_else(|| window.available_monitors().next())
    {
        let margin = (60.0 * screen.scale_factor()) as i32;
        let mut to = screen.position();
        to.x += margin;
        to.y += margin;
        window.set_outer_position(to);
    }
}

/// The text for a window that did not open.
#[cfg(any(windows, test))]
fn failure_text(error: &str) -> String {
    format!(
        "Oxideshelf could not open its window.\n\n{error}\n\n\
         It needs OpenGL 2.0 or newer, which comes with the graphics driver. Install the newest \
         driver from the maker of the computer or the graphics card. If there is none, the \
         \"OpenCL, OpenGL and Vulkan Compatibility Pack\" from the Microsoft Store can help."
    )
}

/// Tells the person why there is no window. A Windows program without a console cannot print it.
#[cfg(windows)]
pub fn show_failure(error: &str) {
    const MB_ICONERROR: u32 = 0x10;
    const MB_SETFOREGROUND: u32 = 0x1_0000;
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(owner: isize, text: *const u16, title: *const u16, kind: u32) -> i32;
    }
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let (text, title) = (wide(&failure_text(error)), wide("Oxideshelf"));
    // SAFETY: both strings end with a zero and live through the call; there is no owner window.
    unsafe {
        MessageBoxW(
            0,
            text.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}
#[cfg(not(windows))]
pub fn show_failure(_error: &str) {}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Rect, ViewportInfo};

    const NORMAL: Geometry = Geometry {
        pos: Some([10.0, 20.0]),
        size: [900.0, 600.0],
        maximized: false,
    };

    fn viewport(maximized: bool, size: [f32; 2]) -> ViewportInfo {
        ViewportInfo {
            inner_rect: Some(Rect::from_min_size(pos2(10.0, 50.0), size.into())),
            outer_rect: Some(Rect::from_min_size(
                pos2(10.0, 20.0),
                vec2(size[0], size[1] + 30.0),
            )),
            maximized: Some(maximized),
            ..Default::default()
        }
    }

    #[test]
    fn the_file_is_read_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/window.txt");
        for geometry in [
            NORMAL,
            Geometry {
                pos: None,
                ..NORMAL
            },
            Geometry {
                pos: Some([-1900.0, 5.0]),
                maximized: true,
                ..NORMAL
            },
        ] {
            save(&path, &geometry);
            assert_eq!(load(&path), Some(geometry));
        }
        // The format of version 0.2.0.
        assert_eq!(parse("10 20 900 600\n"), Some(NORMAL));
        for bad in [
            "",
            "x",
            "10 20 30",
            "10 20 100 100",
            "0 0 nan nan",
            "inf inf",
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_maximized_window_keeps_its_normal_size() {
        let last = observe(&viewport(false, [900.0, 600.0]), None, true);
        assert_eq!(last, Some(NORMAL));
        let full = viewport(true, [2560.0, 1400.0]);
        let kept = observe(&full, last, true).unwrap();
        assert!(kept.maximized);
        assert_eq!((kept.pos, kept.size), (NORMAL.pos, NORMAL.size));
        let back = observe(&viewport(false, [900.0, 600.0]), Some(kept), true);
        assert_eq!(back, Some(NORMAL));
        // The desktop keeps this on Linux; the file has what the window reports.
        let linux = observe(&full, last, false).unwrap();
        assert_eq!((linux.size, linux.maximized), ([2560.0, 1400.0], false));
        // A minimized window has no size to remember.
        assert_eq!(observe(&ViewportInfo::default(), last, true), last);
    }

    #[test]
    fn a_window_without_a_title_bar_on_a_screen_is_found() {
        let one = [[0, 0, 1920, 1080]];
        let two = [[0, 0, 1920, 1080], [-1920, 0, 1920, 1080]];
        for (window, screens, fine) in [
            ([100, 100, 1040, 700], &one[..], true),
            ([-8, -8, 1936, 1056], &one[..], true),
            ([-1800, 100, 1040, 700], &one[..], false),
            ([-1800, 100, 1040, 700], &two[..], true),
            ([1900, 100, 1040, 700], &one[..], false),
            ([100, -300, 1040, 700], &one[..], false),
            ([100, 1075, 1040, 700], &one[..], false),
        ] {
            assert_eq!(can_be_grabbed(window, screens), fine, "{window:?}");
        }
    }

    #[test]
    fn a_window_that_did_not_open_is_explained() {
        let text = failure_text("egui_glow requires opengl 2.0+.");
        assert!(text.contains("egui_glow requires opengl 2.0+."));
        assert!(text.contains("graphics driver"));
    }
}
