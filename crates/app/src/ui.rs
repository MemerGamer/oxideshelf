use crate::{
    engine::{AppId, AppState, Offer},
    fonts::semibold_family,
    icon,
    media::{IconAtlas, ScreenshotGallery},
    model::{
        format_release_date, format_size, format_stars, linux_works_on, other_systems_works_on,
        AppModel, FilterKind, PreparedEntry, PrimaryAction, ShelfRow, ALL_CATEGORIES,
    },
    theme::{
        category_tile, palette, ThemeMode, ThemePalette, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
        TEXT_BODY, TEXT_CAPTION, TEXT_HEADING, TEXT_SUBTITLE, TEXT_TITLE,
    },
};
use egui::{
    accesskit::Role, Align, Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Frame,
    Id, Key, KeyboardShortcut, Layout, Margin, Modifiers, Pos2, Rect, Response, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2, ViewportCommand,
    WidgetInfo,
};
use oxideshelf_catalog::{Signature, Status};

pub const NARROW_BREAKPOINT: f32 = 760.0;
pub const SIDE_DETAIL_BREAKPOINT: f32 = 920.0;
pub const SIDEBAR_WIDTH: f32 = 220.0;
pub const DETAIL_PANEL_WIDTH: f32 = 348.0;

pub const GROUP_HEADER_HEIGHT: f32 = 30.0;
pub const CARD_HEIGHT: f32 = 88.0;
pub const CARD_GAP: f32 = 8.0;
pub const CARD_ROW_STRIDE: f32 = CARD_HEIGHT + CARD_GAP;

/// Layout bounds captured during a frame for overlap and narrow-width verification tests.
#[derive(Debug, Default, Clone)]
pub struct LayoutReport {
    pub sidebar_rect: Option<Rect>,
    pub top_bar_rect: Option<Rect>,
    pub list_rect: Option<Rect>,
    pub detail_rect: Option<Rect>,
    pub hero_screenshot_rect: Option<Rect>,
    pub lightbox_rect: Option<Rect>,
    pub card_rects: Vec<Rect>,
    pub button_rects: Vec<Rect>,
    pub secondary_button_rects: Vec<(usize, Rect)>,
    pub update_all_rect: Option<Rect>,
}

/// What the system does the first time a downloaded app is opened.
const FIRST_OPEN_NOTE: Option<&str> = if cfg!(target_os = "macos") {
    Some(
        "macOS asks before it opens a downloaded app for the first time. It blocks an app that is \
         not notarised by Apple; Oxideshelf then shows how to allow it.",
    )
} else if cfg!(windows) {
    Some(
        "Windows may show \"Windows protected your PC\" the first time, because many small projects \
         do not sign their apps. If you trust the project, choose More info, then Run anyway.",
    )
} else {
    None
};

pub fn active_theme(ctx: &egui::Context, model: &AppModel) -> ThemeMode {
    if let Some(mode) = model.theme_override {
        return mode;
    }
    match ctx.system_theme() {
        Some(egui::Theme::Dark) => ThemeMode::Dark,
        _ => ThemeMode::Light,
    }
}

pub fn handle_keyboard(ctx: &egui::Context, model: &mut AppModel) {
    let wants_text = ctx.egui_wants_keyboard_input();
    let non_text_widget_focused = !wants_text && ctx.memory(|m| m.focused().is_some());
    let mut should_close = false;

    ctx.input_mut(|input| {
        if input.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Q)) {
            model.quit_requested = true;
            should_close = true;
            return;
        }
        if model.screenshot_lightbox_open {
            if input.consume_key(Modifiers::NONE, Key::Escape) {
                model.close_lightbox();
            }
            if input.consume_key(Modifiers::NONE, Key::ArrowLeft) {
                model.screenshot_lightbox_nav -= 1;
            }
            if input.consume_key(Modifiers::NONE, Key::ArrowRight) {
                model.screenshot_lightbox_nav += 1;
            }
            return;
        }
        if input.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::R)) {
            model.trigger_refresh();
        }
        if input.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::F)) {
            model.focus_search_requested = true;
        }
        if input.key_pressed(Key::Escape) {
            model.handle_escape();
        }
        if input.key_pressed(Key::ArrowDown) {
            model.move_focus(1);
        }
        if input.key_pressed(Key::ArrowUp) {
            model.move_focus(-1);
        }
        if input.key_pressed(Key::Enter) && !input.modifiers.any() && !non_text_widget_focused {
            model.activate_focused();
        }

        if !wants_text && !input.modifiers.command && !input.modifiers.alt && !input.modifiers.ctrl
        {
            for ev in &input.events {
                if let egui::Event::Text(text) = ev {
                    let filtered: String = text
                        .chars()
                        .filter(|c| !c.is_control() && (*c != ' ' || !model.search.is_empty()))
                        .collect();
                    if !filtered.is_empty() {
                        model.append_typed_search(&filtered);
                    }
                }
            }
        }
    });

    if should_close {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
}

pub fn draw_app(
    ui: &mut Ui,
    model: &mut AppModel,
    icons: &IconAtlas,
    gallery: &mut ScreenshotGallery,
    mode: ThemeMode,
    mut report: Option<&mut LayoutReport>,
) {
    let p = palette(mode);
    let full_rect = ui.max_rect();
    let total_width = ui.available_width();
    let is_narrow = total_width < NARROW_BREAKPOINT;
    let has_selection = model.selected_id.is_some();
    let show_side_detail = has_selection && total_width >= SIDE_DETAIL_BREAKPOINT;
    let show_full_detail = has_selection && !show_side_detail;

    // Wide layout: persistent left sidebar
    if !is_narrow {
        let resp = egui::Panel::left("sidebar")
            .resizable(false)
            .exact_size(SIDEBAR_WIDTH)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(Margin::symmetric(12, 16)),
            )
            .show(ui, |ui| {
                if model.screenshot_lightbox_open {
                    ui.disable();
                }
                draw_sidebar(ui, model, p);
            });
        // Crisp 1 px right hairline
        let rect = resp.response.rect;
        ui.painter().line_segment(
            [rect.right_top(), rect.right_bottom()],
            Stroke::new(1.0, p.border),
        );
        if let Some(ref mut rep) = report {
            rep.sidebar_rect = Some(rect);
        }
    }

    // Wide layout with selected app: right detail panel
    if show_side_detail {
        let resp = egui::Panel::right("detail_panel")
            .resizable(false)
            .exact_size(DETAIL_PANEL_WIDTH)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(20, 16)),
            )
            .show(ui, |ui| {
                if model.screenshot_lightbox_open {
                    ui.disable();
                }
                draw_details(
                    ui,
                    model,
                    icons,
                    gallery,
                    mode,
                    p,
                    false,
                    report.as_deref_mut(),
                );
            });
        let rect = resp.response.rect;
        ui.painter().line_segment(
            [rect.left_top(), rect.left_bottom()],
            Stroke::new(1.0, p.border),
        );
        if let Some(ref mut rep) = report {
            rep.detail_rect = Some(rect);
        }
    }

    // Main central panel
    egui::CentralPanel::default()
        .frame(Frame::new().fill(p.bg).inner_margin(Margin::ZERO))
        .show(ui, |ui| {
            if model.screenshot_lightbox_open {
                ui.disable();
            }
            if show_full_detail {
                let rect = ui.available_rect_before_wrap();
                Frame::new()
                    .fill(p.surface)
                    .inner_margin(Margin::symmetric(16, 12))
                    .show(ui, |ui| {
                        draw_details(
                            ui,
                            model,
                            icons,
                            gallery,
                            mode,
                            p,
                            true,
                            report.as_deref_mut(),
                        );
                    });
                if let Some(ref mut rep) = report {
                    rep.detail_rect = Some(rect);
                }
                return;
            }

            let h_pad = if is_narrow { 12 } else { 20 };
            let central_rect = ui.max_rect();

            // Top bar: search, refresh, theme toggle (+ brand on narrow)
            let top_resp = Frame::new()
                .fill(p.bg)
                .inner_margin(Margin {
                    left: h_pad,
                    right: h_pad,
                    top: 12,
                    bottom: if is_narrow { 8 } else { 10 },
                })
                .show(ui, |ui| {
                    draw_top_bar(ui, model, mode, p, is_narrow);
                    if is_narrow {
                        ui.add_space(SPACE_SM);
                        draw_narrow_filter_bar(ui, model, p);
                    }
                });
            if let Some(ref mut rep) = report {
                rep.top_bar_rect = Some(top_resp.response.rect);
            }

            // Full-width hairline separator below top chrome
            let sep_y = top_resp.response.rect.bottom();
            ui.painter().line_segment(
                [
                    Pos2::new(central_rect.left(), sep_y),
                    Pos2::new(central_rect.right(), sep_y),
                ],
                Stroke::new(1.0, p.border),
            );

            // Banners (offline / global error)
            draw_banners(ui, model, p, h_pad);

            // Updates toolbar with "Update all" when viewing Updates
            if model.filter == FilterKind::Updates {
                if let Some(btn_rect) = draw_updates_bar(ui, model, p, h_pad) {
                    if let Some(ref mut rep) = report {
                        rep.update_all_rect = Some(btn_rect);
                    }
                }
            }

            // Virtualized shelf list
            let list_rect = ui.available_rect_before_wrap();
            if let Some(ref mut rep) = report {
                rep.list_rect = Some(list_rect);
            }
            Frame::new()
                .fill(p.bg)
                .inner_margin(Margin {
                    left: h_pad,
                    right: if is_narrow { 2 } else { 8 },
                    top: 6,
                    bottom: 12,
                })
                .show(ui, |ui| {
                    draw_shelf_list(ui, model, icons, mode, p, is_narrow, report.as_deref_mut());
                });
        });

    if model.screenshot_lightbox_open {
        let lightbox_rect = draw_screenshot_lightbox(ui.ctx(), full_rect, model, gallery, p);
        if let Some(ref mut rep) = report {
            rep.lightbox_rect = lightbox_rect;
        }
    }
}

fn draw_sidebar(ui: &mut Ui, model: &mut AppModel, p: &ThemePalette) {
    // Brand header
    ui.horizontal(|ui| {
        let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
        icon::paint_shelf_mark(ui.painter(), icon_rect);
        ui.add_space(SPACE_SM);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(
                RichText::new("Oxideshelf")
                    .font(FontId::new(TEXT_TITLE, semibold_family()))
                    .color(p.ink),
            );
            ui.label(
                RichText::new("Rust app catalog")
                    .font(FontId::new(11.5, FontFamily::Proportional))
                    .color(p.ink_muted),
            );
        });
    });

    ui.add_space(SPACE_MD);

    ScrollArea::vertical()
        .id_salt("sidebar_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

            sidebar_item(
                ui,
                "All apps",
                model.counts.all,
                model.filter == FilterKind::All,
                p,
                || {},
                &mut model.filter,
                FilterKind::All,
            );
            sidebar_item(
                ui,
                "Installed",
                model.counts.installed,
                model.filter == FilterKind::Installed,
                p,
                || {},
                &mut model.filter,
                FilterKind::Installed,
            );
            sidebar_item(
                ui,
                "Updates",
                model.counts.updates,
                model.filter == FilterKind::Updates,
                p,
                || {},
                &mut model.filter,
                FilterKind::Updates,
            );

            ui.add_space(SPACE_MD);
            ui.horizontal(|ui| {
                ui.add_space(SPACE_SM);
                ui.label(
                    RichText::new("CATEGORIES")
                        .font(FontId::new(11.0, semibold_family()))
                        .color(p.ink_muted),
                );
            });
            ui.add_space(SPACE_XS);

            let prev_filter = model.filter;
            for cat in ALL_CATEGORIES {
                let count = model.counts.for_category(cat);
                let target = FilterKind::Category(cat);
                sidebar_item(
                    ui,
                    cat.label(),
                    count,
                    model.filter == target,
                    p,
                    || {},
                    &mut model.filter,
                    target,
                );
            }
            if model.filter != prev_filter {
                model.rebuild_rows();
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn sidebar_item(
    ui: &mut Ui,
    label: &str,
    count: usize,
    active: bool,
    p: &ThemePalette,
    _extra: impl FnOnce(),
    filter: &mut FilterKind,
    target: FilterKind,
) {
    let desired = Vec2::new(ui.available_width(), 34.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| {
        WidgetInfo::selected(Role::Button, true, active, format!("{label}, {count} apps"))
    });

    if resp.clicked() && *filter != target {
        *filter = target;
    }

    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let bg = if active {
        p.surface
    } else if resp.is_pointer_button_down_on() {
        p.surface_pressed
    } else if resp.hovered() {
        p.surface_hover
    } else {
        Color32::TRANSPARENT
    };

    let painter = ui.painter();
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(8), bg);
    }
    if active {
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.0, p.border),
            StrokeKind::Inside,
        );
        let bar = Rect::from_min_size(
            Pos2::new(rect.left() + 2.0, rect.top() + 8.0),
            Vec2::new(3.0, rect.height() - 16.0),
        );
        painter.rect_filled(bar, CornerRadius::same(2), p.accent);
    } else if resp.has_focus() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(2.0, p.focus),
            StrokeKind::Inside,
        );
    }

    let label_font = if active {
        FontId::new(TEXT_BODY, semibold_family())
    } else {
        FontId::new(TEXT_BODY, FontFamily::Proportional)
    };
    painter.text(
        Pos2::new(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        label_font,
        p.ink,
    );

    // Count pill
    let is_updates_alert = target == FilterKind::Updates && count > 0;
    let count_text = count.to_string();
    let count_galley = painter.layout_no_wrap(
        count_text,
        FontId::new(TEXT_CAPTION, semibold_family()),
        if is_updates_alert {
            p.accent_on
        } else {
            p.ink_muted
        },
    );
    let pill_w = (count_galley.size().x + 12.0).max(24.0);
    let pill_h = 20.0;
    let pill_rect = Rect::from_min_size(
        Pos2::new(rect.right() - pill_w - 8.0, rect.center().y - pill_h * 0.5),
        Vec2::new(pill_w, pill_h),
    );
    let pill_bg = if is_updates_alert {
        p.accent
    } else if active {
        p.bg
    } else {
        Color32::TRANSPARENT
    };
    if pill_bg != Color32::TRANSPARENT {
        painter.rect_filled(pill_rect, CornerRadius::same(10), pill_bg);
    }
    painter.galley(
        Pos2::new(
            pill_rect.center().x - count_galley.size().x * 0.5,
            pill_rect.center().y - count_galley.size().y * 0.5,
        ),
        count_galley,
        p.ink_muted,
    );
}

fn draw_narrow_filter_bar(ui: &mut Ui, model: &mut AppModel, p: &ThemePalette) {
    let prev = model.filter;
    ScrollArea::horizontal()
        .id_salt("narrow_filter_scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                filter_pill(
                    ui,
                    "All",
                    model.counts.all,
                    &mut model.filter,
                    FilterKind::All,
                    p,
                );
                filter_pill(
                    ui,
                    "Installed",
                    model.counts.installed,
                    &mut model.filter,
                    FilterKind::Installed,
                    p,
                );
                filter_pill(
                    ui,
                    "Updates",
                    model.counts.updates,
                    &mut model.filter,
                    FilterKind::Updates,
                    p,
                );
                for cat in ALL_CATEGORIES {
                    let count = model.counts.for_category(cat);
                    if count > 0 || model.filter == FilterKind::Category(cat) {
                        filter_pill(
                            ui,
                            cat.label(),
                            count,
                            &mut model.filter,
                            FilterKind::Category(cat),
                            p,
                        );
                    }
                }
            });
        });
    if model.filter != prev {
        model.rebuild_rows();
    }
}

fn filter_pill(
    ui: &mut Ui,
    label: &str,
    count: usize,
    current: &mut FilterKind,
    target: FilterKind,
    p: &ThemePalette,
) {
    let active = *current == target;
    let is_updates_alert = target == FilterKind::Updates && count > 0 && !active;
    let text = format!("{label}  {count}");
    let font = if active || is_updates_alert {
        FontId::new(12.5, semibold_family())
    } else {
        FontId::new(12.5, FontFamily::Proportional)
    };
    let text_color = if active {
        p.accent_on
    } else if is_updates_alert {
        p.accent_soft_ink
    } else {
        p.ink
    };
    let galley = ui.painter().layout_no_wrap(text.clone(), font, text_color);
    let desired = Vec2::new(galley.size().x + 20.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| {
        WidgetInfo::selected(Role::Button, true, active, format!("{label}, {count} apps"))
    });
    if resp.clicked() {
        *current = target;
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let bg = if active {
        p.accent
    } else if resp.hovered() {
        p.surface_hover
    } else if is_updates_alert {
        p.accent_soft
    } else {
        p.surface
    };
    let border = if active {
        p.accent
    } else if resp.has_focus() {
        p.focus
    } else if is_updates_alert {
        p.accent
    } else {
        p.border
    };
    ui.painter().rect_filled(rect, CornerRadius::same(15), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(15),
        Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, border),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        p.ink,
    );
}

fn draw_top_bar(
    ui: &mut Ui,
    model: &mut AppModel,
    mode: ThemeMode,
    p: &ThemePalette,
    is_narrow: bool,
) {
    let search_id = Id::unique("search_input");
    let button_size = Vec2::splat(36.0);
    let controls_width = button_size.x * 2.0 + SPACE_SM * 2.0 + if is_narrow { 34.0 } else { 0.0 };
    let search_width = (ui.available_width() - controls_width).max(100.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE_SM;

        if is_narrow {
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
            icon::paint_shelf_mark(ui.painter(), icon_rect);
        }

        // Styled search box container
        let (box_rect, _) = ui.allocate_exact_size(Vec2::new(search_width, 36.0), Sense::hover());
        let search_focused = ui.memory(|m| m.has_focus(search_id));
        ui.painter()
            .rect_filled(box_rect, CornerRadius::same(8), p.input_bg);
        ui.painter().rect_stroke(
            box_rect,
            CornerRadius::same(8),
            Stroke::new(
                if search_focused { 2.0 } else { 1.0 },
                if search_focused {
                    p.focus
                } else {
                    p.border_strong
                },
            ),
            StrokeKind::Inside,
        );

        let icon_rect = Rect::from_min_size(
            Pos2::new(box_rect.left() + 10.0, box_rect.center().y - 8.0),
            Vec2::splat(16.0),
        );
        icon::paint_search(ui.painter(), icon_rect, p.ink_muted);

        let has_text = !model.search.is_empty();
        let right_reserve = if has_text { 34.0 } else { 54.0 };
        let edit_h = 20.0;
        let edit_rect = Rect::from_min_max(
            Pos2::new(box_rect.left() + 34.0, box_rect.center().y - edit_h * 0.5),
            Pos2::new(
                (box_rect.right() - right_reserve).max(box_rect.left() + 60.0),
                box_rect.center().y + edit_h * 0.5,
            ),
        );

        let mut edit_ui = ui.new_child(
            UiBuilder::new()
                .max_rect(edit_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let edit_resp = edit_ui.add_sized(
            edit_rect.size(),
            TextEdit::singleline(&mut model.search)
                .id(search_id)
                .frame(Frame::NONE)
                .font(FontId::new(TEXT_BODY, FontFamily::Proportional))
                .text_color(p.ink)
                .hint_text(
                    RichText::new("Search apps or Microsoft products…")
                        .color(p.ink_muted)
                        .font(FontId::new(TEXT_BODY, FontFamily::Proportional)),
                ),
        );
        edit_resp.widget_info(|| WidgetInfo::labeled(Role::Search, true, "Search catalog apps"));

        if edit_resp.changed() {
            model.on_search_edited();
        }
        if model.focus_search_requested {
            edit_resp.request_focus();
            model.focus_search_requested = false;
        }

        if has_text {
            let clear_rect = Rect::from_min_size(
                Pos2::new(box_rect.right() - 30.0, box_rect.center().y - 12.0),
                Vec2::splat(24.0),
            );
            let clear_resp = ui.interact(
                clear_rect,
                ui.make_persistent_id("clear_search"),
                Sense::click(),
            );
            clear_resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Clear search"));
            if clear_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter()
                    .rect_filled(clear_rect, CornerRadius::same(6), p.surface_hover);
            }
            icon::paint_close(ui.painter(), clear_rect.shrink(4.0), p.ink_muted);
            if clear_resp.clicked() {
                model.set_search(String::new());
            }
        } else if search_width > 240.0 {
            let badge_rect = Rect::from_min_size(
                Pos2::new(box_rect.right() - 48.0, box_rect.center().y - 10.0),
                Vec2::new(40.0, 20.0),
            );
            ui.painter()
                .rect_filled(badge_rect, CornerRadius::same(4), p.bg);
            ui.painter().rect_stroke(
                badge_rect,
                CornerRadius::same(4),
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );
            ui.painter().text(
                badge_rect.center(),
                Align2::CENTER_CENTER,
                "Ctrl+F",
                FontId::new(10.5, semibold_family()),
                p.ink_muted,
            );
        }

        // Refresh button
        let refresh_resp = icon_button(
            ui,
            ui.make_persistent_id("refresh_btn"),
            button_size,
            "Refresh catalog (Ctrl+R)",
            p,
            icon::paint_refresh,
        );
        if refresh_resp.clicked() {
            model.trigger_refresh();
        }

        // Theme toggle button
        let theme_label = match mode {
            ThemeMode::Light => "Switch to dark theme",
            ThemeMode::Dark => "Switch to light theme",
        };
        let theme_resp = icon_button(
            ui,
            ui.make_persistent_id("theme_btn"),
            button_size,
            theme_label,
            p,
            |painter, r, col| icon::paint_theme_icon(painter, r, mode == ThemeMode::Dark, col),
        );
        if theme_resp.clicked() {
            model.set_user_theme(match mode {
                ThemeMode::Light => ThemeMode::Dark,
                ThemeMode::Dark => ThemeMode::Light,
            });
        }
    });
}

fn icon_button(
    ui: &mut Ui,
    id: Id,
    size: Vec2,
    accessible_label: &str,
    p: &ThemePalette,
    paint_icon: impl FnOnce(&egui::Painter, Rect, Color32),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_text(accessible_label);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, accessible_label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let bg = if resp.is_pointer_button_down_on() {
        p.surface_pressed
    } else if resp.hovered() {
        p.surface_hover
    } else {
        p.surface
    };
    let border = if resp.has_focus() {
        p.focus
    } else if resp.hovered() {
        p.border_strong
    } else {
        p.border
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, border),
        StrokeKind::Inside,
    );
    let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(18.0));
    paint_icon(ui.painter(), icon_rect, p.ink);
    let _ = id;
    resp
}

fn draw_banners(ui: &mut Ui, model: &mut AppModel, p: &ThemePalette, h_pad: i8) {
    if model.offline {
        Frame::new()
            .fill(p.bg)
            .inner_margin(Margin {
                left: h_pad,
                right: h_pad,
                top: 8,
                bottom: 0,
            })
            .show(ui, |ui| {
                Frame::new()
                    .fill(p.badge_early_bg)
                    .stroke(Stroke::new(1.0, p.border_strong))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Offline.")
                                    .font(FontId::new(TEXT_CAPTION, semibold_family()))
                                    .color(p.badge_early_ink),
                            );
                            ui.label(
                                RichText::new("Showing the saved catalog.")
                                    .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                                    .color(p.badge_early_ink),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if small_text_button(
                                    ui,
                                    "Retry",
                                    p.badge_early_ink,
                                    p.surface_hover,
                                )
                                .clicked()
                                {
                                    model.trigger_refresh();
                                }
                            });
                        });
                    });
            });
    }

    if let Some(err) = model.global_error.clone() {
        Frame::new()
            .fill(p.bg)
            .inner_margin(Margin {
                left: h_pad,
                right: h_pad,
                top: 8,
                bottom: 0,
            })
            .show(ui, |ui| {
                Frame::new()
                    .fill(p.danger_soft)
                    .stroke(Stroke::new(1.0, p.danger))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            // The button comes first, so a long message wraps in the space
                            // that is left.
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if small_text_button(ui, "Dismiss", p.danger_ink, p.surface_hover)
                                    .clicked()
                                {
                                    model.global_error = None;
                                }
                                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                                    ui.label(
                                        RichText::new(err)
                                            .font(FontId::new(
                                                TEXT_CAPTION,
                                                FontFamily::Proportional,
                                            ))
                                            .color(p.danger_ink),
                                    );
                                });
                            });
                        });
                    });
            });
    }

    draw_update_notice(ui, model, p, h_pad);
}

/// A new version of Oxideshelf itself. It says what is out and how to get it, and nothing more:
/// the launcher never replaces its own files.
fn draw_update_notice(ui: &mut Ui, model: &mut AppModel, p: &ThemePalette, h_pad: i8) {
    let Some(release) = model.update_notice.clone() else {
        return;
    };
    let way = crate::self_update::install_way();
    Frame::new()
        .fill(p.bg)
        .inner_margin(Margin {
            left: h_pad,
            right: h_pad,
            top: 8,
            bottom: 0,
        })
        .show(ui, |ui| {
            Frame::new()
                .fill(p.info_bg)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(crate::self_update::headline(&release.version))
                                .font(FontId::new(TEXT_CAPTION, semibold_family()))
                                .color(p.info_ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if small_text_button(ui, "Dismiss", p.info_ink, p.surface_hover)
                                .clicked()
                            {
                                model.dismiss_update_notice();
                            }
                            if small_text_button(ui, "Release page", p.info_ink, p.surface_hover)
                                .clicked()
                            {
                                model.trigger_open_url(release.url.clone());
                            }
                        });
                    });
                    ui.label(
                        RichText::new(crate::self_update::how_to_get(way))
                            .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                            .color(p.info_ink),
                    );
                });
        });
}

fn draw_updates_bar(
    ui: &mut Ui,
    model: &mut AppModel,
    p: &ThemePalette,
    h_pad: i8,
) -> Option<Rect> {
    let update_ready_count = model
        .visible_entries
        .iter()
        .filter(|&&idx| {
            matches!(
                model.entries[idx].entry.state,
                AppState::UpdateAvailable { .. }
            )
        })
        .count();
    if update_ready_count == 0 {
        return None;
    }

    let mut btn_rect = None;
    Frame::new()
        .fill(p.bg)
        .inner_margin(Margin {
            left: h_pad,
            right: h_pad,
            top: 8,
            bottom: 0,
        })
        .show(ui, |ui| {
            Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let summary = if update_ready_count == 1 {
                            "1 update ready".to_owned()
                        } else {
                            format!("{update_ready_count} updates ready")
                        };
                        ui.label(
                            RichText::new(summary)
                                .font(FontId::new(TEXT_BODY, semibold_family()))
                                .color(p.ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let resp = primary_accent_button(
                                ui,
                                "Update all",
                                &format!("Update all {update_ready_count} apps"),
                                p,
                            );
                            btn_rect = Some(resp.rect);
                            if resp.clicked() {
                                model.trigger_update_all();
                            }
                        });
                    });
                });
        });
    btn_rect
}

fn draw_shelf_list(
    ui: &mut Ui,
    model: &mut AppModel,
    icons: &IconAtlas,
    mode: ThemeMode,
    p: &ThemePalette,
    is_narrow: bool,
    mut report: Option<&mut LayoutReport>,
) {
    if model.rows.is_empty() {
        draw_empty_state(ui, model, p);
        return;
    }

    let mut total_height = 0.0_f32;
    let mut focused_range: Option<(f32, f32)> = None;
    for row in &model.rows {
        let h = match row {
            ShelfRow::GroupHeader { .. } => GROUP_HEADER_HEIGHT,
            ShelfRow::AppCard { entry_idx } => {
                if let Some(ref fid) = model.focused_id {
                    if model.entries[*entry_idx].entry.app.id == fid.0 {
                        focused_range = Some((total_height, total_height + CARD_HEIGHT));
                    }
                }
                CARD_ROW_STRIDE
            }
        };
        total_height += h;
    }

    let mut clicked_select: Option<AppId> = None;
    let mut clicked_action: Option<usize> = None;
    let mut clicked_open: Option<AppId> = None;
    let mut clicked_ask_remove: Option<AppId> = None;
    let mut clicked_confirm_remove: Option<AppId> = None;
    let mut clicked_cancel_remove = false;
    let is_installed_filter = model.filter == FilterKind::Installed;
    let scroll_to_focused = std::mem::take(&mut model.scroll_to_focused);

    ScrollArea::vertical()
        .id_salt("shelf_scroll")
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            // Reserve a clean right gutter so the floating scrollbar never overlaps cards or group counts
            let gutter = if is_narrow { 10.0 } else { 12.0 };
            let content_w = (ui.available_width() - gutter).max(200.0);
            let (full_rect, _) =
                ui.allocate_exact_size(Vec2::new(content_w, total_height.max(1.0)), Sense::hover());

            if scroll_to_focused {
                if let Some((top, bottom)) = focused_range {
                    let target = Rect::from_min_max(
                        Pos2::new(full_rect.left(), full_rect.top() + top),
                        Pos2::new(full_rect.right(), full_rect.top() + bottom),
                    );
                    ui.scroll_to_rect(target, Some(Align::Center));
                }
            }

            let vis_top = viewport.top() - CARD_ROW_STRIDE;
            let vis_bottom = viewport.bottom() + CARD_ROW_STRIDE;

            let mut y = 0.0_f32;
            for (row_idx, row) in model.rows.iter().enumerate() {
                match row {
                    ShelfRow::GroupHeader { title, count } => {
                        let h = GROUP_HEADER_HEIGHT;
                        if y + h >= vis_top && y <= vis_bottom {
                            let rect = Rect::from_min_size(
                                Pos2::new(full_rect.left(), full_rect.top() + y),
                                Vec2::new(content_w, h),
                            );
                            draw_group_header(ui, rect, title, *count, p);
                        }
                        y += h;
                    }
                    ShelfRow::AppCard { entry_idx } => {
                        let h = CARD_ROW_STRIDE;
                        if y + h >= vis_top && y <= vis_bottom {
                            let card_rect = Rect::from_min_size(
                                Pos2::new(full_rect.left(), full_rect.top() + y),
                                Vec2::new(content_w, CARD_HEIGHT),
                            );
                            let item = &model.entries[*entry_idx];
                            let is_selected = model
                                .selected_id
                                .as_ref()
                                .is_some_and(|id| id.0 == item.entry.app.id);
                            let is_focused = model.keyboard_focus_visible
                                && model
                                    .focused_id
                                    .as_ref()
                                    .is_some_and(|id| id.0 == item.entry.app.id);
                            let app_error = model
                                .app_errors
                                .get(&AppId(item.entry.app.id.clone()))
                                .map(String::as_str);

                            let is_confirming_remove = model
                                .confirm_remove
                                .as_ref()
                                .is_some_and(|id| id.0 == item.entry.app.id);

                            let interaction = draw_app_card(
                                ui,
                                row_idx,
                                card_rect,
                                item,
                                icons,
                                mode,
                                p,
                                is_selected,
                                is_focused,
                                is_installed_filter,
                                is_confirming_remove,
                                app_error,
                            );

                            if let Some(ref mut rep) = report {
                                let card_idx = rep.card_rects.len();
                                rep.card_rects.push(card_rect);
                                rep.button_rects.push(interaction.primary_rect);
                                for extra_rect in interaction.extra_rects {
                                    rep.secondary_button_rects.push((card_idx, extra_rect));
                                }
                            }

                            if interaction.confirm_remove_clicked {
                                clicked_confirm_remove = Some(AppId(item.entry.app.id.clone()));
                            } else if interaction.cancel_remove_clicked {
                                clicked_cancel_remove = true;
                            } else if interaction.remove_clicked {
                                clicked_ask_remove = Some(AppId(item.entry.app.id.clone()));
                            } else if interaction.open_clicked {
                                clicked_open = Some(AppId(item.entry.app.id.clone()));
                            } else if interaction.primary_clicked {
                                clicked_action = Some(*entry_idx);
                            } else if interaction.select_clicked {
                                clicked_select = Some(AppId(item.entry.app.id.clone()));
                            }
                        }
                        y += h;
                    }
                }
            }
        });

    if let Some(id) = clicked_confirm_remove {
        model.keyboard_focus_visible = false;
        model.trigger_remove(id);
    } else if clicked_cancel_remove {
        model.keyboard_focus_visible = false;
        model.confirm_remove = None;
    } else if let Some(id) = clicked_ask_remove {
        model.keyboard_focus_visible = false;
        model.confirm_remove = Some(id);
    } else if let Some(id) = clicked_open {
        model.keyboard_focus_visible = false;
        model.trigger_open(id);
    } else if let Some(idx) = clicked_action {
        model.keyboard_focus_visible = false;
        model.trigger_primary_action(idx);
    } else if let Some(id) = clicked_select {
        model.select_app_by_pointer(Some(id));
    }
}

fn draw_group_header(ui: &Ui, rect: Rect, title: &str, count: usize, p: &ThemePalette) {
    let painter = ui.painter();
    let baseline_y = rect.bottom() - 10.0;
    let galley = painter.layout_no_wrap(
        title.to_owned(),
        FontId::new(12.5, semibold_family()),
        p.ink_muted,
    );
    let label_pos = Pos2::new(rect.left() + 2.0, baseline_y - galley.size().y);
    let title_right = label_pos.x + galley.size().x;
    painter.galley(label_pos, galley, p.ink_muted);

    let count_str = if count == 1 {
        "1 app".to_owned()
    } else {
        format!("{count} apps")
    };
    let count_galley = painter.layout_no_wrap(
        count_str,
        FontId::new(11.5, FontFamily::Proportional),
        p.ink_muted,
    );
    let count_x = rect.right() - count_galley.size().x - 2.0;
    let line_y = baseline_y - count_galley.size().y * 0.45;
    if count_x > title_right + 20.0 {
        painter.line_segment(
            [
                Pos2::new(title_right + 10.0, line_y),
                Pos2::new(count_x - 10.0, line_y),
            ],
            Stroke::new(1.0, p.border),
        );
    }
    painter.galley(
        Pos2::new(count_x, baseline_y - count_galley.size().y),
        count_galley,
        p.ink_muted,
    );
}

struct CardInteraction {
    select_clicked: bool,
    primary_clicked: bool,
    open_clicked: bool,
    remove_clicked: bool,
    confirm_remove_clicked: bool,
    cancel_remove_clicked: bool,
    primary_rect: Rect,
    extra_rects: Vec<Rect>,
}

#[allow(clippy::too_many_arguments)]
fn draw_app_card(
    ui: &mut Ui,
    row_idx: usize,
    rect: Rect,
    item: &PreparedEntry,
    icons: &IconAtlas,
    mode: ThemeMode,
    p: &ThemePalette,
    is_selected: bool,
    is_focused: bool,
    is_installed_filter: bool,
    is_confirming_remove: bool,
    app_error: Option<&str>,
) -> CardInteraction {
    let action = PrimaryAction::for_entry(&item.entry);
    let action_label = action.label();
    let app_name = &item.entry.app.name;
    let app_id = &item.entry.app.id;
    let is_narrow_card = rect.width() < 470.0;
    let can_remove = matches!(
        item.entry.state,
        AppState::Installed { found: false, .. } | AppState::UpdateAvailable { .. }
    );
    let has_open_btn =
        !is_confirming_remove && matches!(item.entry.state, AppState::UpdateAvailable { .. });
    let has_remove_btn = !is_confirming_remove && is_installed_filter && can_remove;

    let btn_h = 34.0;
    let gap = 6.0;
    let right_pad = 14.0;
    let btn_y = rect.center().y - btn_h * 0.5;

    let (btn_rect, open_rect, remove_rect, keep_rect, buttons_left) = if is_confirming_remove {
        let confirm_w = if is_narrow_card { 96.0 } else { 104.0 };
        let keep_w = 62.0;
        let confirm_rect = Rect::from_min_size(
            Pos2::new(rect.right() - confirm_w - right_pad, btn_y),
            Vec2::new(confirm_w, btn_h),
        );
        let k_rect = Rect::from_min_size(
            Pos2::new(confirm_rect.left() - gap - keep_w, btn_y),
            Vec2::new(keep_w, btn_h),
        );
        (confirm_rect, None, None, Some(k_rect), k_rect.left())
    } else {
        let primary_w = if has_open_btn || has_remove_btn {
            if is_narrow_card {
                82.0
            } else {
                96.0
            }
        } else if is_narrow_card {
            112.0
        } else {
            126.0
        };
        let p_rect = Rect::from_min_size(
            Pos2::new(rect.right() - primary_w - right_pad, btn_y),
            Vec2::new(primary_w, btn_h),
        );
        let mut cur_left = p_rect.left();
        let o_rect = if has_open_btn {
            let ow = if is_narrow_card { 58.0 } else { 68.0 };
            let r =
                Rect::from_min_size(Pos2::new(cur_left - gap - ow, btn_y), Vec2::new(ow, btn_h));
            cur_left = r.left();
            Some(r)
        } else {
            None
        };
        let r_rect = if has_remove_btn {
            let rw = if is_narrow_card { 70.0 } else { 80.0 };
            let r =
                Rect::from_min_size(Pos2::new(cur_left - gap - rw, btn_y), Vec2::new(rw, btn_h));
            cur_left = r.left();
            Some(r)
        } else {
            None
        };
        (p_rect, o_rect, r_rect, None, cur_left)
    };

    // Card click target covers the whole card
    let card_resp = ui.interact(
        rect,
        ui.make_persistent_id(("card_body", row_idx, app_id)),
        Sense::click(),
    );
    card_resp.widget_info(|| {
        WidgetInfo::selected(
            Role::Button,
            true,
            is_selected,
            format!(
                "{}. {}. Status: {}. {}",
                app_name,
                item.replaces_line,
                item.entry.app.status.label(),
                item.entry.app.summary
            ),
        )
    });

    // The widget that comes later gets the click, so every button must follow the card.
    let mut keep_resp: Option<Response> = None;
    let mut remove_resp: Option<Response> = None;
    let mut open_resp: Option<Response> = None;

    if let Some(k_rect) = keep_rect {
        let r = ui.interact(
            k_rect,
            ui.make_persistent_id(("card_keep", row_idx, app_id)),
            Sense::click(),
        );
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Keep {app_name}")));
        if r.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        keep_resp = Some(r);
    }
    if let Some(r_rect) = remove_rect {
        let r = ui.interact(
            r_rect,
            ui.make_persistent_id(("card_remove", row_idx, app_id)),
            Sense::click(),
        );
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Remove {app_name}")));
        if r.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        remove_resp = Some(r);
    }
    if let Some(o_rect) = open_rect {
        open_resp = Some(draw_action_button(
            ui,
            ui.make_persistent_id(("card_open", row_idx, app_id)),
            o_rect,
            &PrimaryAction::Open,
            "Open",
            app_name,
            p,
        ));
    }
    let primary_resp = if is_confirming_remove {
        let r = ui.interact(
            btn_rect,
            ui.make_persistent_id(("card_confirm_remove", row_idx, app_id)),
            Sense::click(),
        );
        r.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("Confirm remove {app_name}"))
        });
        if r.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        r
    } else {
        draw_action_button(
            ui,
            ui.make_persistent_id(("card_action", row_idx, app_id)),
            btn_rect,
            &action,
            &action_label,
            app_name,
            p,
        )
    };

    let resp_active =
        |r: Option<&Response>| r.is_some_and(|x| x.hovered() || x.is_pointer_button_down_on());
    let pointer_on_btn = primary_resp.hovered()
        || primary_resp.is_pointer_button_down_on()
        || resp_active(open_resp.as_ref())
        || resp_active(remove_resp.as_ref())
        || resp_active(keep_resp.as_ref());
    let card_hovered = card_resp.hovered() && !pointer_on_btn;
    if card_hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let bg = if is_confirming_remove {
        p.danger_soft
    } else if is_selected {
        p.surface_selected
    } else if card_resp.is_pointer_button_down_on() && !pointer_on_btn {
        p.surface_pressed
    } else if card_hovered {
        p.surface_hover
    } else {
        p.surface
    };

    let border_color = if is_focused || card_resp.has_focus() {
        p.focus
    } else if is_confirming_remove {
        p.danger
    } else if is_selected {
        p.accent
    } else if card_hovered {
        p.border_strong
    } else {
        p.border
    };
    let border_width = if is_focused || card_resp.has_focus() {
        2.0
    } else if is_selected || is_confirming_remove {
        1.5
    } else {
        1.0
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(border_width, border_color),
        StrokeKind::Inside,
    );

    if is_selected {
        let accent_bar = Rect::from_min_size(
            Pos2::new(rect.left() + 3.0, rect.top() + 14.0),
            Vec2::new(3.0, rect.height() - 28.0),
        );
        painter.rect_filled(accent_bar, CornerRadius::same(2), p.accent);
    }

    // App icon on the left (catalog PNG from single atlas, or letter tile stand-in)
    let tile_size = 44.0;
    let tile_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 14.0, rect.center().y - tile_size * 0.5),
        Vec2::splat(tile_size),
    );
    draw_app_icon_or_tile(
        painter,
        tile_rect,
        app_id,
        &item.monogram,
        item.entry.app.category,
        icons,
        mode,
        16.0,
    );

    // Middle text column strictly bounded between tile and action buttons
    let text_left = tile_rect.right() + 14.0;
    let text_right = (buttons_left - 14.0).max(text_left + 80.0);
    let text_w = text_right - text_left;

    // Row 1: App name + status badge (+ state tag if space allows)
    let row1_y = rect.top() + 12.0;
    let status_pill_w = measure_status_pill_width(painter, item.entry.app.status);
    let state_tag = state_chip_spec(&item.entry.state, app_error.is_some(), p);
    let state_tag_w = state_tag
        .as_ref()
        .map(|(txt, _, _)| {
            painter
                .layout_no_wrap(
                    txt.clone(),
                    FontId::new(11.0, semibold_family()),
                    Color32::WHITE,
                )
                .size()
                .x
                + 14.0
        })
        .unwrap_or(0.0);

    let show_state_tag = state_tag.is_some() && text_w > status_pill_w + state_tag_w + 130.0;
    let reserved_chips = status_pill_w
        + 8.0
        + if show_state_tag {
            state_tag_w + 6.0
        } else {
            0.0
        };
    let name_max_w = (text_w - reserved_chips).max(72.0);
    let name_galley = layout_single_line_clipped(
        painter,
        app_name,
        FontId::new(TEXT_SUBTITLE, semibold_family()),
        p.ink,
        name_max_w,
    );
    let name_w = name_galley.size().x;
    painter.galley(Pos2::new(text_left, row1_y), name_galley, p.ink);

    let mut chip_x = text_left + name_w + 8.0;
    if chip_x + status_pill_w <= text_right {
        let pill_rect = Rect::from_min_size(
            Pos2::new(chip_x, row1_y + 0.5),
            Vec2::new(status_pill_w, 19.0),
        );
        draw_status_pill(painter, pill_rect, item.entry.app.status, p);
        chip_x += status_pill_w + 6.0;
    }

    if show_state_tag {
        if let Some((tag_txt, tag_bg, tag_ink)) = state_tag {
            if chip_x + state_tag_w <= text_right {
                let tag_rect = Rect::from_min_size(
                    Pos2::new(chip_x, row1_y + 0.5),
                    Vec2::new(state_tag_w, 19.0),
                );
                painter.rect_filled(tag_rect, CornerRadius::same(9), tag_bg);
                painter.text(
                    tag_rect.center(),
                    Align2::CENTER_CENTER,
                    tag_txt,
                    FontId::new(11.0, semibold_family()),
                    tag_ink,
                );
            }
        }
    }

    // Row 2: Old -> new versions when an update is available, plus what it replaces
    let row2_y = rect.top() + 35.0;
    if let AppState::UpdateAvailable {
        installed,
        available,
    } = &item.entry.state
    {
        let ver_str = format!("{installed} → {available}");
        let ver_galley = layout_single_line_clipped(
            painter,
            &ver_str,
            FontId::new(TEXT_CAPTION, semibold_family()),
            p.accent_link,
            text_w,
        );
        let ver_w = ver_galley.size().x;
        painter.galley(Pos2::new(text_left, row2_y), ver_galley, p.accent_link);
        let rem_w = text_w - ver_w - 8.0;
        if rem_w > 48.0 {
            let suffix = format!("·  {}", item.replaces_line);
            let meta_galley = layout_single_line_clipped(
                painter,
                &suffix,
                FontId::new(TEXT_CAPTION, FontFamily::Proportional),
                p.ink_muted,
                rem_w,
            );
            painter.galley(
                Pos2::new(text_left + ver_w + 8.0, row2_y),
                meta_galley,
                p.ink_muted,
            );
        }
    } else {
        let meta_galley = layout_single_line_clipped(
            painter,
            &item.replaces_line,
            FontId::new(TEXT_CAPTION, FontFamily::Proportional),
            p.ink_muted,
            text_w,
        );
        painter.galley(Pos2::new(text_left, row2_y), meta_galley, p.ink_muted);
    }

    // Row 3: Confirm remove prompt, failure reason, or one-sentence summary
    let (row3_text, row3_color) = if is_confirming_remove {
        (
            "Remove app? Documents and settings stay on this computer.",
            p.danger_ink,
        )
    } else if let Some(err) = app_error {
        (err, p.danger_ink)
    } else {
        (item.entry.app.summary.as_str(), p.ink)
    };
    let summary_galley = layout_single_line_clipped(
        painter,
        row3_text,
        FontId::new(13.0, FontFamily::Proportional),
        row3_color,
        text_w,
    );
    painter.galley(
        Pos2::new(text_left, rect.top() + 56.0),
        summary_galley,
        row3_color,
    );

    // Re-paint the buttons on top of the card background so they stay crisp above the card fill
    let mut extra_rects = Vec::new();
    if let (Some(k_rect), Some(k_resp)) = (keep_rect, keep_resp.as_ref()) {
        paint_secondary_rect_button(ui, k_rect, k_resp, "Keep", p);
        extra_rects.push(k_rect);
    }
    if let (Some(r_rect), Some(r_resp)) = (remove_rect, remove_resp.as_ref()) {
        paint_danger_outline_rect_button(ui, r_rect, r_resp, "Remove", p);
        extra_rects.push(r_rect);
    }
    if let (Some(o_rect), Some(o_resp)) = (open_rect, open_resp.as_ref()) {
        paint_action_button_visuals(ui, o_rect, o_resp, &PrimaryAction::Open, "Open", p);
        extra_rects.push(o_rect);
    }
    if is_confirming_remove {
        paint_danger_rect_button(ui, btn_rect, &primary_resp, "Remove app", p);
    } else {
        paint_action_button_visuals(ui, btn_rect, &primary_resp, &action, &action_label, p);
    }

    let confirm_remove_clicked = is_confirming_remove && primary_resp.clicked();
    let cancel_remove_clicked = keep_resp.as_ref().is_some_and(Response::clicked);
    let remove_clicked = remove_resp.as_ref().is_some_and(Response::clicked);
    let open_clicked = open_resp.as_ref().is_some_and(Response::clicked);
    let primary_clicked = !is_confirming_remove && primary_resp.clicked();
    let select_clicked = card_resp.clicked()
        && !confirm_remove_clicked
        && !cancel_remove_clicked
        && !remove_clicked
        && !open_clicked
        && !primary_clicked
        && !pointer_on_btn;

    CardInteraction {
        select_clicked,
        primary_clicked,
        open_clicked,
        remove_clicked,
        confirm_remove_clicked,
        cancel_remove_clicked,
        primary_rect: btn_rect,
        extra_rects,
    }
}

fn state_chip_spec(
    state: &AppState,
    has_error: bool,
    p: &ThemePalette,
) -> Option<(String, Color32, Color32)> {
    if has_error {
        return Some(("Error".into(), p.danger_soft, p.danger_ink));
    }
    match state {
        AppState::Installed { found: true, .. } => Some(("Found".into(), p.info_bg, p.info_ink)),
        AppState::Installed { found: false, .. } => {
            Some(("Installed".into(), p.badge_usable_bg, p.badge_usable_ink))
        }
        AppState::UpdateAvailable { .. } => {
            Some(("Update".into(), p.accent_soft, p.accent_soft_ink))
        }
        _ => None,
    }
}

fn draw_action_button(
    ui: &mut Ui,
    id: Id,
    rect: Rect,
    action: &PrimaryAction,
    label: &str,
    app_name: &str,
    _p: &ThemePalette,
) -> Response {
    let sense = if action.is_enabled() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui.interact(rect, id, sense);
    resp.widget_info(|| {
        WidgetInfo::labeled(
            Role::Button,
            action.is_enabled(),
            format!("{label} {app_name}"),
        )
    });
    if resp.hovered() && action.is_enabled() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if matches!(action, PrimaryAction::CancelDownload { .. }) {
        resp.clone().on_hover_text("Click to cancel download")
    } else if matches!(action, PrimaryAction::Unavailable) {
        resp.clone()
            .on_hover_text("No published Linux build for this processor")
    } else {
        resp
    }
}

fn paint_action_button_visuals(
    ui: &Ui,
    rect: Rect,
    resp: &Response,
    action: &PrimaryAction,
    label: &str,
    p: &ThemePalette,
) {
    let painter = ui.painter();
    let radius = CornerRadius::same(8);

    if let Some(frac) = action.progress_fraction() {
        // Progress fill drawn inside the button
        painter.rect_filled(rect, radius, p.progress_track);
        let fill_w = (rect.width() * frac).clamp(0.0, rect.width());
        if fill_w > 0.5 {
            let fill_rect = Rect::from_min_size(rect.min, Vec2::new(fill_w, rect.height()));
            painter
                .with_clip_rect(fill_rect)
                .rect_filled(rect, radius, p.progress_fill);
        }
        let stroke_color = if resp.has_focus() {
            p.focus
        } else if resp.hovered() && action.is_enabled() {
            p.accent_hover
        } else {
            p.accent
        };
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, stroke_color),
            StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::new(12.5, semibold_family()),
            p.progress_ink,
        );
        return;
    }

    let (bg, fg, border) = if !action.is_enabled() {
        (p.button_disabled_bg, p.button_disabled_ink, p.border)
    } else if action.is_primary() {
        let fill = if resp.is_pointer_button_down_on() {
            p.accent_pressed
        } else if resp.hovered() {
            p.accent_hover
        } else {
            p.accent
        };
        (fill, p.accent_on, fill)
    } else {
        let fill = if resp.is_pointer_button_down_on() {
            p.button_secondary_pressed
        } else if resp.hovered() {
            p.button_secondary_hover
        } else {
            p.button_secondary_bg
        };
        let b = if resp.hovered() {
            p.border_strong
        } else {
            p.border
        };
        (fill, p.button_secondary_ink, b)
    };

    painter.rect_filled(rect, radius, bg);
    let final_border = if resp.has_focus() { p.focus } else { border };
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, final_border),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(13.0, semibold_family()),
        fg,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_app_icon_or_tile(
    painter: &egui::Painter,
    rect: Rect,
    app_id: &str,
    monogram: &str,
    category: oxideshelf_catalog::Category,
    icons: &IconAtlas,
    mode: ThemeMode,
    font_size: f32,
) {
    if let Some((tex_id, uv)) = icons.lookup(app_id) {
        painter.image(tex_id, rect, uv, Color32::WHITE);
        return;
    }
    draw_letter_tile(painter, rect, monogram, category, mode, font_size);
}

fn draw_letter_tile(
    painter: &egui::Painter,
    rect: Rect,
    monogram: &str,
    category: oxideshelf_catalog::Category,
    mode: ThemeMode,
    font_size: f32,
) {
    let colors = category_tile(mode, category);
    let radius = CornerRadius::same(10);
    painter.rect_filled(rect, radius, colors.bg);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, colors.border),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        monogram,
        FontId::new(font_size, semibold_family()),
        colors.fg,
    );
}

fn measure_status_pill_width(painter: &egui::Painter, status: Status) -> f32 {
    let galley = painter.layout_no_wrap(
        status.label().to_owned(),
        FontId::new(11.0, semibold_family()),
        Color32::WHITE,
    );
    galley.size().x + 24.0
}

fn draw_status_pill(painter: &egui::Painter, rect: Rect, status: Status, p: &ThemePalette) {
    let (bg, fg) = match status {
        Status::Usable => (p.badge_usable_bg, p.badge_usable_ink),
        Status::Early => (p.badge_early_bg, p.badge_early_ink),
        Status::Experimental => (p.badge_exp_bg, p.badge_exp_ink),
    };
    painter.rect_filled(rect, CornerRadius::same(9), bg);
    icon::paint_status_glyph(
        painter,
        Pos2::new(rect.left() + 9.0, rect.center().y),
        status,
        fg,
    );
    painter.text(
        Pos2::new(rect.left() + 17.0, rect.center().y),
        Align2::LEFT_CENTER,
        status.label(),
        FontId::new(11.0, semibold_family()),
        fg,
    );
}

fn layout_single_line_clipped(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(font, color),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_width.max(16.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    painter.layout_job(job)
}

fn draw_empty_state(ui: &mut Ui, model: &mut AppModel, p: &ThemePalette) {
    ui.add_space(48.0);
    ui.vertical_centered(|ui| {
        let (title, body, show_reset) = if !model.search.is_empty() {
            (
                format!("No apps match \"{}\"", model.search.trim()),
                "Try a shorter search or switch back to All apps.".to_owned(),
                true,
            )
        } else {
            match model.filter {
                FilterKind::Installed => (
                    "No installed apps yet".to_owned(),
                    if cfg!(target_os = "linux") {
                        "Apps installed through Oxideshelf appear here, and most apps installed as a DEB, Arch, AUR or Flatpak package."
                    } else {
                        "Apps installed through Oxideshelf appear here."
                    }
                    .to_owned(),
                    true,
                ),
                FilterKind::Updates => (
                    "Everything is up to date".to_owned(),
                    "Installed apps match the latest release listed in the catalog.".to_owned(),
                    true,
                ),
                FilterKind::Category(cat) => (
                    format!("No {} apps in the catalog yet", cat.label().to_lowercase()),
                    "Pick another category or view all listed apps.".to_owned(),
                    true,
                ),
                FilterKind::All => (
                    "Catalog is empty".to_owned(),
                    "Press Ctrl+R to fetch the latest catalog.".to_owned(),
                    false,
                ),
            }
        };

        ui.label(
            RichText::new(title)
                .font(FontId::new(TEXT_TITLE, semibold_family()))
                .color(p.ink),
        );
        ui.add_space(SPACE_XS);
        ui.label(
            RichText::new(body)
                .font(FontId::new(TEXT_BODY, FontFamily::Proportional))
                .color(p.ink_muted),
        );
        if show_reset {
            ui.add_space(SPACE_MD);
            if secondary_button(ui, "Show all apps", p).clicked() {
                model.set_search(String::new());
                model.set_filter(FilterKind::All);
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_details(
    ui: &mut Ui,
    model: &mut AppModel,
    icons: &IconAtlas,
    gallery: &mut ScreenshotGallery,
    mode: ThemeMode,
    p: &ThemePalette,
    is_full_width: bool,
    report: Option<&mut LayoutReport>,
) {
    let Some(entry_idx) = model
        .selected_id
        .as_ref()
        .and_then(|sid| model.entries.iter().position(|e| e.entry.app.id == sid.0))
    else {
        return;
    };

    let item = model.entries[entry_idx].clone();
    let app = &item.entry.app;
    let app_id = AppId(app.id.clone());
    let action = PrimaryAction::for_entry(&item.entry);
    let action_label = action.label();
    let app_error = model.app_errors.get(&app_id).cloned();
    let github_url = format!("https://github.com/{}", app.repo);

    // Pinned top bar inside details: Back/title on left, always-visible GitHub button + Close on right
    ui.horizontal(|ui| {
        if is_full_width {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(92.0, 30.0), Sense::click());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Back to app list"));
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(8), p.surface_hover);
            }
            icon::paint_back(
                ui.painter(),
                Rect::from_center_size(
                    Pos2::new(rect.left() + 14.0, rect.center().y),
                    Vec2::splat(16.0),
                ),
                p.ink,
            );
            ui.painter().text(
                Pos2::new(rect.left() + 28.0, rect.center().y),
                Align2::LEFT_CENTER,
                "All apps",
                FontId::new(TEXT_BODY, semibold_family()),
                p.ink,
            );
            if resp.clicked() {
                model.select_app(None);
                return;
            }
        } else {
            ui.label(
                RichText::new("DETAILS")
                    .font(FontId::new(11.0, semibold_family()))
                    .color(p.ink_muted),
            );
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let close_resp = icon_button(
                ui,
                ui.make_persistent_id("close_details"),
                Vec2::splat(30.0),
                "Close details (Esc)",
                p,
                icon::paint_close,
            );
            if close_resp.clicked() {
                model.select_app(None);
            }
            ui.add_space(6.0);
            if github_top_button(ui, &app.name, p).clicked() {
                model.trigger_open_url(github_url.clone());
            }
        });
    });

    ui.add_space(SPACE_SM);

    ScrollArea::vertical()
        .id_salt("details_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let max_w = ui.available_width().max(180.0);
            ui.set_max_width(max_w);
            ui.spacing_mut().item_spacing.y = SPACE_SM;

            // Header with app icon (or letter tile stand-in) + name + replaces
            ui.horizontal(|ui| {
                let (tile_rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
                draw_app_icon_or_tile(
                    ui.painter(),
                    tile_rect,
                    &app.id,
                    &item.monogram,
                    app.category,
                    icons,
                    mode,
                    18.0,
                );
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        RichText::new(&app.name)
                            .font(FontId::new(TEXT_HEADING, semibold_family()))
                            .color(p.ink),
                    );
                    ui.label(
                        RichText::new(&item.replaces_line)
                            .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                            .color(p.ink_muted),
                    );
                });
            });

            ui.add_space(SPACE_XS);
            ui.label(
                RichText::new(&app.summary)
                    .font(FontId::new(TEXT_BODY, FontFamily::Proportional))
                    .color(p.ink),
            );

            ui.add_space(SPACE_XS);

            // Prominent main action buttons at the top of details
            let avail_w = ui.available_width();
            let can_remove = matches!(
                item.entry.state,
                AppState::Installed { found: false, .. } | AppState::UpdateAvailable { .. }
            );
            match &item.entry.state {
                AppState::UpdateAvailable {
                    installed,
                    available,
                } => {
                    let update_lbl = format!("Update  ({installed} → {available})");
                    let fits = ui
                        .painter()
                        .layout_no_wrap(
                            update_lbl.clone(),
                            FontId::new(13.0, semibold_family()),
                            p.accent_on,
                        )
                        .size()
                        .x
                        + 24.0
                        <= avail_w;
                    let final_lbl = if fits { update_lbl } else { action_label.clone() };
                    let (btn_rect, _) =
                        ui.allocate_exact_size(Vec2::new(avail_w, 38.0), Sense::hover());
                    let btn_resp = draw_action_button(
                        ui,
                        ui.make_persistent_id(("detail_action", &app.id)),
                        btn_rect,
                        &action,
                        &final_lbl,
                        &app.name,
                        p,
                    );
                    paint_action_button_visuals(ui, btn_rect, &btn_resp, &action, &final_lbl, p);
                    if btn_resp.clicked() {
                        model.trigger_primary_action(entry_idx);
                    }

                    let half_w = ((avail_w - SPACE_SM) * 0.5).max(80.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_SM;
                        let (open_rect, _) =
                            ui.allocate_exact_size(Vec2::new(half_w, 34.0), Sense::hover());
                        let open_action = PrimaryAction::Open;
                        let open_resp = draw_action_button(
                            ui,
                            ui.make_persistent_id(("detail_open", &app.id)),
                            open_rect,
                            &open_action,
                            "Open",
                            &app.name,
                            p,
                        );
                        paint_action_button_visuals(
                            ui,
                            open_rect,
                            &open_resp,
                            &open_action,
                            "Open",
                            p,
                        );
                        if open_resp.clicked() {
                            model.trigger_open(app_id.clone());
                        }

                        if danger_outline_button_sized(
                            ui,
                            "Remove app",
                            &format!("Remove {}", app.name),
                            Vec2::new(half_w, 34.0),
                            p,
                        )
                        .clicked()
                        {
                            model.confirm_remove = Some(app_id.clone());
                        }
                    });
                }
                AppState::Installed { found: false, .. } => {
                    let remove_w = 108.0_f32;
                    let open_w = (avail_w - remove_w - SPACE_SM).max(100.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_SM;
                        let (btn_rect, _) =
                            ui.allocate_exact_size(Vec2::new(open_w, 38.0), Sense::hover());
                        let btn_resp = draw_action_button(
                            ui,
                            ui.make_persistent_id(("detail_action", &app.id)),
                            btn_rect,
                            &action,
                            &action_label,
                            &app.name,
                            p,
                        );
                        paint_action_button_visuals(
                            ui,
                            btn_rect,
                            &btn_resp,
                            &action,
                            &action_label,
                            p,
                        );
                        if btn_resp.clicked() {
                            model.trigger_primary_action(entry_idx);
                        }

                        if danger_outline_button_sized(
                            ui,
                            "Remove app",
                            &format!("Remove {}", app.name),
                            Vec2::new(remove_w, 38.0),
                            p,
                        )
                        .clicked()
                        {
                            model.confirm_remove = Some(app_id.clone());
                        }
                    });
                }
                _ => {
                    let (btn_rect, _) =
                        ui.allocate_exact_size(Vec2::new(avail_w, 38.0), Sense::hover());
                    let btn_resp = draw_action_button(
                        ui,
                        ui.make_persistent_id(("detail_action", &app.id)),
                        btn_rect,
                        &action,
                        &action_label,
                        &app.name,
                        p,
                    );
                    paint_action_button_visuals(
                        ui,
                        btn_rect,
                        &btn_resp,
                        &action,
                        &action_label,
                        p,
                    );
                    if btn_resp.clicked() {
                        model.trigger_primary_action(entry_idx);
                    }
                }
            }

            // Inline remove confirmation right below the top buttons
            if can_remove && model.confirm_remove.as_ref() == Some(&app_id) {
                Frame::new()
                    .fill(p.danger_soft)
                    .stroke(Stroke::new(1.0, p.danger))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(format!("Remove {}?", app.name))
                                .font(FontId::new(TEXT_BODY, semibold_family()))
                                .color(p.danger_ink),
                        );
                        ui.label(
                            RichText::new(REMOVE_NOTE)
                            .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                            .color(p.danger_ink),
                        );
                        ui.add_space(SPACE_SM);
                        ui.horizontal(|ui| {
                            if danger_button(ui, "Remove app", p).clicked() {
                                model.trigger_remove(app_id.clone());
                            }
                            if secondary_button(ui, "Keep", p).clicked() {
                                model.confirm_remove = None;
                            }
                        });
                    });
            }

            // State-specific helper subtitle
            match &item.entry.state {
                AppState::Installed {
                    version: Some(v),
                    found: false,
                } => {
                    ui.label(
                        RichText::new(format!("Installed version {v} (managed by Oxideshelf)."))
                            .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                            .color(p.ink_muted),
                    );
                }
                AppState::Installed { found: true, .. } => {
                    ui.label(
                        RichText::new(
                            "Installed outside Oxideshelf. Update or remove it with your system package manager.",
                        )
                        .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                        .color(p.ink_muted),
                    );
                }
                AppState::UpdateAvailable {
                    installed,
                    available,
                } => {
                    ui.label(
                        RichText::new(format!(
                            "Installed {installed}. Version {available} is ready to install."
                        ))
                        .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                        .color(p.accent_link),
                    );
                }
                AppState::Downloading { done, total } if *total > 0 => {
                    ui.label(
                        RichText::new(format!(
                            "Downloaded {} of {}. Click the button above to cancel.",
                            format_size(*done),
                            format_size(*total)
                        ))
                        .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                        .color(p.ink_muted),
                    );
                }
                _ => {}
            }

            // Per-app error callout
            if let Some(err) = app_error {
                ui.add_space(SPACE_XS);
                Frame::new()
                    .fill(p.danger_soft)
                    .stroke(Stroke::new(1.0, p.danger))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(err)
                                .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                                .color(p.danger_ink),
                        );
                        ui.add_space(SPACE_XS);
                        if small_text_button(ui, "Dismiss", p.danger_ink, p.danger_soft).clicked() {
                            model.app_errors.remove(&app_id);
                        }
                    });
            }

            // Screenshots gallery with reserved space while loading so nothing jumps
            draw_screenshot_gallery(ui, model, &app_id, gallery, p, report);

            ui.add_space(SPACE_SM);
            detail_section_divider(ui, p);

            // Status & reason
            detail_section_heading(ui, "Status", p);
            let pill_w = measure_status_pill_width(ui.painter(), app.status);
            let (pill_rect, _) = ui.allocate_exact_size(Vec2::new(pill_w, 20.0), Sense::hover());
            draw_status_pill(ui.painter(), pill_rect, app.status, p);
            ui.label(
                RichText::new(&app.status_reason)
                    .font(FontId::new(13.0, FontFamily::Proportional))
                    .color(p.ink),
            );

            // Caveats
            if !app.caveats.is_empty() {
                ui.add_space(SPACE_XS);
                Frame::new()
                    .fill(p.badge_early_bg)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new("Known limitations")
                                .font(FontId::new(TEXT_CAPTION, semibold_family()))
                                .color(p.badge_early_ink),
                        );
                        for caveat in &app.caveats {
                            ui.label(
                                RichText::new(format!("•  {caveat}"))
                                    .font(FontId::new(12.5, FontFamily::Proportional))
                                    .color(p.badge_early_ink),
                            );
                        }
                    });
            }

            // Manual install choices or Unavailable notice
            match &item.entry.offer {
                Offer::Manual { choices } => {
                    ui.add_space(SPACE_XS);
                    detail_section_divider(ui, p);
                    detail_section_heading(ui, "How to install", p);
                    ui.label(
                        RichText::new(if cfg!(target_os = "linux") {
                            "No managed AppImage is available for this app. Use one of the options below. Oxideshelf does not find apps installed from an RPM package or a tarball."
                        } else {
                            "The launcher cannot install this app on this system. Use one of the options below."
                        })
                        .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                        .color(p.ink_muted),
                    );
                    for choice in choices {
                        Frame::new()
                            .fill(p.bg)
                            .stroke(Stroke::new(1.0, p.border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(
                                    RichText::new(&choice.label)
                                        .font(FontId::new(13.0, semibold_family()))
                                        .color(p.ink),
                                );
                                if let Some(cmd) = &choice.command {
                                    ui.add_space(SPACE_XS);
                                    ui.horizontal(|ui| {
                                        Frame::new()
                                            .fill(p.input_bg)
                                            .stroke(Stroke::new(1.0, p.border))
                                            .corner_radius(CornerRadius::same(6))
                                            .inner_margin(Margin::symmetric(8, 5))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(cmd)
                                                        .font(FontId::new(
                                                            12.0,
                                                            FontFamily::Monospace,
                                                        ))
                                                        .color(p.ink),
                                                );
                                            });
                                        let is_copied =
                                            model.copied_command.as_deref() == Some(cmd.as_str());
                                        let btn_lbl = if is_copied { "Copied" } else { "Copy" };
                                        if secondary_button(ui, btn_lbl, p).clicked() {
                                            ui.ctx().copy_text(cmd.clone());
                                            model.copied_command = Some(cmd.clone());
                                        }
                                    });
                                }
                                ui.add_space(SPACE_XS);
                                let label = if cfg!(windows) && choice.url.contains("/releases/download/") {
                                    "Open download link"
                                } else {
                                    "Open release page"
                                };
                                if link_button(ui, label, p).clicked() {
                                    model.trigger_open_url(choice.url.clone());
                                }
                            });
                    }
                }
                Offer::Unavailable => {
                    ui.add_space(SPACE_XS);
                    Frame::new()
                        .fill(p.bg)
                        .stroke(Stroke::new(1.0, p.border))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("No build for this processor")
                                    .font(FontId::new(TEXT_CAPTION, semibold_family()))
                                    .color(p.ink),
                            );
                            ui.label(
                                RichText::new(
                                    "The project does not publish a Linux release for this computer's architecture.",
                                )
                                .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                                .color(p.ink_muted),
                            );
                        });
                }
                Offer::Managed { .. } => {}
            }

            // Works on block: Linux formats + processors, then macOS and Windows links
            let (linux_formats, linux_arches) = linux_works_on(&app.install);
            let other_systems = other_systems_works_on(app);
            if !linux_formats.is_empty() || !linux_arches.is_empty() || !other_systems.is_empty() {
                ui.add_space(SPACE_XS);
                detail_section_divider(ui, p);
                detail_section_heading(ui, "Works on", p);

                if !linux_formats.is_empty() || !linux_arches.is_empty() {
                    let linux_summary = match (linux_formats.is_empty(), linux_arches.is_empty()) {
                        (false, false) => {
                            format!(
                                "{} · {}",
                                linux_formats.join(", "),
                                linux_arches.join(", ")
                            )
                        }
                        (false, true) => linux_formats.join(", "),
                        (true, false) => linux_arches.join(", "),
                        (true, true) => String::new(),
                    };
                    fact_row(ui, "Linux", &linux_summary, p);
                }

                for (sys_label, links) in other_systems {
                    let total_w = ui.available_width();
                    let key_w = 104.0_f32;
                    let val_w = (total_w - key_w - SPACE_SM).max(80.0);
                    ui.horizontal_top(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(key_w, 20.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.set_min_width(key_w);
                                ui.set_max_width(key_w);
                                ui.label(
                                    RichText::new(sys_label)
                                        .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                                        .color(p.ink_muted),
                                );
                            },
                        );
                        ui.allocate_ui_with_layout(
                            Vec2::new(val_w, 20.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_max_width(val_w);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    for (idx, (arch_label, url)) in links.into_iter().enumerate() {
                                        if idx > 0 {
                                            ui.label(
                                                RichText::new("·")
                                                    .font(FontId::new(
                                                        TEXT_CAPTION,
                                                        FontFamily::Proportional,
                                                    ))
                                                    .color(p.ink_muted),
                                            );
                                        }
                                        if compact_link_button(ui, arch_label, p).clicked() {
                                            model.trigger_open_url(url);
                                        }
                                    }
                                });
                            },
                        );
                    });
                }
            }

            // Details / facts key-value section
            ui.add_space(SPACE_XS);
            detail_section_divider(ui, p);
            detail_section_heading(ui, "Facts", p);

            let owner = app.repo.split('/').next().unwrap_or(&app.repo);
            fact_row(ui, "Owner", owner, p);
            fact_row(ui, "Account", app.account.label(), p);
            fact_row(ui, "Licence", &app.license, p);
            let version_text = match &item.entry.version {
                Some(v) => format!("{v}  ({})", format_release_date(item.entry.released.as_deref())),
                None => "Not fetched yet".into(),
            };
            fact_row(ui, "Latest release", &version_text, p);
            if let Offer::Managed { size, .. } = &item.entry.offer {
                fact_row(ui, "Download size", &format_size(*size), p);
            }
            fact_row(ui, "Category", app.category.label(), p);
            fact_row(ui, "Catalog checked", &app.checked.to_string(), p);
            if let Some(stars) = item.entry.stars {
                fact_row(ui, "GitHub stars", &format_stars(stars), p);
            }

            // Verification ("What is checked")
            ui.add_space(SPACE_XS);
            detail_section_divider(ui, p);
            detail_section_heading(ui, "What is checked", p);

            let check_line = match &item.entry.offer {
                Offer::Managed { .. } => {
                    "Matches the file published on GitHub. Oxideshelf checks the SHA-256 digest before installing."
                }
                Offer::Manual { .. } => {
                    "Installed outside Oxideshelf. Verify the download using the project's checksum or package manager."
                }
                Offer::Unavailable => {
                    "No Linux download is available for this computer's processor."
                }
            };
            ui.label(
                RichText::new(check_line)
                    .font(FontId::new(12.5, FontFamily::Proportional))
                    .color(p.ink),
            );
            if let (Offer::Managed { .. }, Some(note)) = (&item.entry.offer, FIRST_OPEN_NOTE) {
                ui.label(
                    RichText::new(note)
                        .font(FontId::new(12.5, FontFamily::Proportional))
                        .color(p.ink),
                );
            }
            if let Some(cs) = &app.verify.checksums {
                ui.label(
                    RichText::new(format!("Release checksums: {cs}"))
                        .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                        .color(p.ink_muted),
                );
            }
            let sig_line = if app.verify.signature == Signature::None {
                "Signature: none listed by the project.".to_owned()
            } else {
                format!(
                    "Signature ({}): {}",
                    app.verify.signature.label(),
                    app.verify.signature_note
                )
            };
            ui.label(
                RichText::new(sig_line)
                    .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                    .color(p.ink_muted),
            );

            if !item.entry.problems.is_empty() {
                ui.add_space(SPACE_XS);
                Frame::new()
                    .fill(p.danger_soft)
                    .stroke(Stroke::new(1.0, p.danger))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Needs attention")
                                .font(FontId::new(TEXT_CAPTION, semibold_family()))
                                .color(p.danger_ink),
                        );
                        for prob in &item.entry.problems {
                            ui.label(
                                RichText::new(format!("•  {prob}"))
                                    .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                                    .color(p.danger_ink),
                            );
                        }
                    });
            }

            // Links
            ui.add_space(SPACE_XS);
            detail_section_divider(ui, p);
            detail_section_heading(ui, "Links", p);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = SPACE_MD;
                if link_button(ui, "GitHub repository", p).clicked() {
                    model.trigger_open_url(format!("https://github.com/{}", app.repo));
                }
                if let Some(home) = &app.homepage {
                    if link_button(ui, "Project website", p).clicked() {
                        model.trigger_open_url(home.clone());
                    }
                }
            });

            ui.add_space(SPACE_LG);
        });
}

/// What a removal deletes, on this system.
const REMOVE_NOTE: &str = if cfg!(windows) {
    "This deletes the app and its Start menu entry. Your documents and settings stay on this computer. Files that the app made in its own folder are kept, and come back if you install it again."
} else if cfg!(target_os = "macos") {
    "This deletes only the app. Your documents and settings stay on this computer."
} else {
    "This deletes only the app file and menu entry. Your documents and settings stay on this computer."
};

fn detail_section_divider(ui: &mut Ui, p: &ThemePalette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0, p.border),
    );
    ui.add_space(SPACE_XS);
}

fn detail_section_heading(ui: &mut Ui, title: &str, p: &ThemePalette) {
    ui.label(
        RichText::new(title)
            .font(FontId::new(12.0, semibold_family()))
            .color(p.ink_muted),
    );
}

fn fact_row(ui: &mut Ui, key: &str, value: &str, p: &ThemePalette) {
    let total_w = ui.available_width();
    let key_w = 104.0_f32;
    let val_w = (total_w - key_w - SPACE_SM).max(80.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(key_w, 18.0),
            Layout::left_to_right(Align::Min),
            |ui| {
                ui.set_min_width(key_w);
                ui.set_max_width(key_w);
                ui.label(
                    RichText::new(key)
                        .font(FontId::new(TEXT_CAPTION, FontFamily::Proportional))
                        .color(p.ink_muted),
                );
            },
        );
        ui.allocate_ui_with_layout(Vec2::new(val_w, 18.0), Layout::top_down(Align::Min), |ui| {
            ui.set_max_width(val_w);
            ui.add(
                egui::Label::new(
                    RichText::new(value)
                        .font(FontId::new(TEXT_CAPTION, semibold_family()))
                        .color(p.ink),
                )
                .wrap(),
            );
        });
    });
}

fn secondary_button(ui: &mut Ui, label: &str, p: &ThemePalette) -> Response {
    secondary_button_state(ui, label, label, true, p)
}

fn secondary_button_state(
    ui: &mut Ui,
    label: &str,
    accessible_label: &str,
    enabled: bool,
    p: &ThemePalette,
) -> Response {
    let font = FontId::new(12.5, semibold_family());
    let ink = if enabled {
        p.button_secondary_ink
    } else {
        p.button_disabled_ink
    };
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, ink);
    let desired = Vec2::new(galley.size().x + 22.0, 32.0);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(desired, sense);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, accessible_label));
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let bg = if !enabled {
        p.button_disabled_bg
    } else if resp.is_pointer_button_down_on() {
        p.button_secondary_pressed
    } else if resp.hovered() {
        p.button_secondary_hover
    } else {
        p.button_secondary_bg
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(
            if enabled && resp.has_focus() {
                2.0
            } else {
                1.0
            },
            if enabled && resp.has_focus() {
                p.focus
            } else {
                p.border
            },
        ),
        StrokeKind::Inside,
    );
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        ink,
    );
    resp
}

fn primary_accent_button(
    ui: &mut Ui,
    label: &str,
    accessible_label: &str,
    p: &ThemePalette,
) -> Response {
    let font = FontId::new(12.5, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, p.accent_on);
    let desired = Vec2::new(galley.size().x + 24.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, accessible_label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let fill = if resp.is_pointer_button_down_on() {
        p.accent_pressed
    } else if resp.hovered() {
        p.accent_hover
    } else {
        p.accent
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(2.0, p.focus),
            StrokeKind::Inside,
        );
    }
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        p.accent_on,
    );
    resp
}

fn paint_secondary_rect_button(
    ui: &Ui,
    rect: Rect,
    resp: &Response,
    label: &str,
    p: &ThemePalette,
) {
    let bg = if resp.is_pointer_button_down_on() {
        p.button_secondary_pressed
    } else if resp.hovered() {
        p.button_secondary_hover
    } else {
        p.button_secondary_bg
    };
    let border = if resp.has_focus() {
        p.focus
    } else if resp.hovered() {
        p.border_strong
    } else {
        p.border
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, border),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.5, semibold_family()),
        p.button_secondary_ink,
    );
}

fn paint_danger_rect_button(ui: &Ui, rect: Rect, resp: &Response, label: &str, p: &ThemePalette) {
    ui.painter()
        .rect_filled(rect, CornerRadius::same(8), p.danger);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(2.0, p.focus),
            StrokeKind::Inside,
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.5, semibold_family()),
        p.danger_on,
    );
}

fn paint_danger_outline_rect_button(
    ui: &Ui,
    rect: Rect,
    resp: &Response,
    label: &str,
    p: &ThemePalette,
) {
    let bg = if resp.hovered() {
        p.danger_soft
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(
            if resp.has_focus() { 2.0 } else { 1.0 },
            if resp.has_focus() { p.focus } else { p.danger },
        ),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::new(12.5, semibold_family()),
        p.danger_ink,
    );
}

fn danger_button(ui: &mut Ui, label: &str, p: &ThemePalette) -> Response {
    let font = FontId::new(12.5, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, p.danger_on);
    let desired = Vec2::new(galley.size().x + 22.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    paint_danger_rect_button(ui, rect, &resp, label, p);
    resp
}

fn danger_outline_button_sized(
    ui: &mut Ui,
    label: &str,
    accessible_label: &str,
    desired: Vec2,
    p: &ThemePalette,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, accessible_label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    paint_danger_outline_rect_button(ui, rect, &resp, label, p);
    resp
}

fn link_button(ui: &mut Ui, label: &str, p: &ThemePalette) -> Response {
    let font = FontId::new(13.0, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, p.accent_link);
    let desired = Vec2::new(galley.size().x + 22.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let text_pos = Pos2::new(rect.left(), rect.center().y - galley.size().y * 0.5);
    let text_w = galley.size().x;
    ui.painter().galley(text_pos, galley, p.accent_link);
    if resp.hovered() {
        ui.painter().line_segment(
            [
                Pos2::new(rect.left(), rect.bottom() - 3.0),
                Pos2::new(rect.left() + text_w, rect.bottom() - 3.0),
            ],
            Stroke::new(1.0, p.accent_link),
        );
    }
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + text_w + 11.0, rect.center().y),
        Vec2::splat(14.0),
    );
    icon::paint_external(ui.painter(), icon_rect, p.accent_link);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(4),
            Stroke::new(2.0, p.focus),
            StrokeKind::Outside,
        );
    }
    resp
}

fn small_text_button(ui: &mut Ui, label: &str, fg: Color32, hover_bg: Color32) -> Response {
    let font = FontId::new(TEXT_CAPTION, semibold_family());
    let galley = ui.painter().layout_no_wrap(label.to_owned(), font, fg);
    let desired = Vec2::new(galley.size().x + 12.0, 24.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), hover_bg);
    }
    ui.painter().galley(
        Pos2::new(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        fg,
    );
    resp
}

fn github_top_button(ui: &mut Ui, app_name: &str, p: &ThemePalette) -> Response {
    let font = FontId::new(12.5, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap("GitHub".to_owned(), font, p.ink);
    let desired = Vec2::new(galley.size().x + 34.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| {
        WidgetInfo::labeled(Role::Link, true, format!("Open {app_name} on GitHub"))
    });
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let bg = if resp.is_pointer_button_down_on() {
        p.button_secondary_pressed
    } else if resp.hovered() {
        p.button_secondary_hover
    } else {
        p.button_secondary_bg
    };
    let border = if resp.has_focus() {
        p.focus
    } else if resp.hovered() {
        p.border_strong
    } else {
        p.border
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(if resp.has_focus() { 2.0 } else { 1.0 }, border),
        StrokeKind::Inside,
    );
    let text_pos = Pos2::new(rect.left() + 10.0, rect.center().y - galley.size().y * 0.5);
    let text_w = galley.size().x;
    ui.painter().galley(text_pos, galley, p.ink);
    let icon_rect = Rect::from_center_size(
        Pos2::new(rect.left() + 10.0 + text_w + 11.0, rect.center().y),
        Vec2::splat(13.0),
    );
    icon::paint_external(ui.painter(), icon_rect, p.ink);
    resp
}

fn draw_screenshot_gallery(
    ui: &mut Ui,
    model: &mut AppModel,
    app_id: &AppId,
    gallery: &mut ScreenshotGallery,
    p: &ThemePalette,
    report: Option<&mut LayoutReport>,
) {
    let avail_w = ui.available_width().max(160.0);
    let hero_h = (avail_w * 0.625).clamp(136.0, 230.0);

    match gallery {
        ScreenshotGallery::Loading { app } if app == app_id => {
            ui.add_space(SPACE_XS);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(avail_w, hero_h), Sense::hover());
            resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, "Loading app preview"));
            ui.painter().rect_filled(rect, CornerRadius::same(8), p.bg);
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Loading screenshots…",
                FontId::new(TEXT_CAPTION, FontFamily::Proportional),
                p.ink_muted,
            );
        }
        ScreenshotGallery::Loaded {
            app,
            images,
            active,
            full_view,
            loading_full_index,
        } if app == app_id && !images.is_empty() => {
            ui.add_space(SPACE_XS);
            if *active >= images.len() {
                *active = 0;
            }
            let current = &images[*active];
            let (_, hero_rect) = ui.allocate_space(Vec2::new(avail_w, hero_h));
            if let Some(rep) = report {
                rep.hero_screenshot_rect = Some(hero_rect);
            }
            let hero_id = Id::unique(("screenshot_hero", &app_id.0));
            let resp = ui.interact(hero_rect, hero_id, Sense::click());
            resp.widget_info(|| {
                WidgetInfo::labeled(
                    Role::Button,
                    true,
                    format!("Open full-size screenshot: {}", current.alt),
                )
            });

            if model.lightbox_restore_focus {
                model.lightbox_restore_focus = false;
                resp.request_focus();
            }

            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }

            ui.painter()
                .rect_filled(hero_rect, CornerRadius::same(8), p.bg);

            // Aspect-preserving fit inside hero_rect
            let fit_rect = fit_inside(hero_rect.shrink(1.0), current.preview_size);
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            ui.painter()
                .image(current.texture.id(), fit_rect, uv, Color32::WHITE);
            let (stroke_w, stroke_c) = if resp.has_focus() {
                (2.0, p.focus)
            } else if resp.hovered() {
                (1.5, p.border_strong)
            } else {
                (1.0, p.border)
            };
            ui.painter().rect_stroke(
                hero_rect,
                CornerRadius::same(8),
                Stroke::new(stroke_w, stroke_c),
                StrokeKind::Inside,
            );
            let alt_hint = format!("{} (click to enlarge)", current.alt);
            if resp.on_hover_text(alt_hint).clicked() {
                model.open_lightbox();
            }

            if images.len() > 1 {
                ui.add_space(SPACE_XS);
                let mut next_active = *active;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (idx, shot) in images.iter().enumerate() {
                        let thumb_size = Vec2::new(72.0, 45.0);
                        let (t_rect, t_resp) = ui.allocate_exact_size(thumb_size, Sense::click());
                        let is_cur = idx == *active;
                        t_resp.widget_info(|| {
                            WidgetInfo::selected(
                                Role::Button,
                                true,
                                is_cur,
                                format!("Screenshot {}: {}", idx + 1, shot.alt),
                            )
                        });
                        if t_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if t_resp.clicked() {
                            next_active = idx;
                        }
                        ui.painter()
                            .rect_filled(t_rect, CornerRadius::same(6), p.bg);
                        let inner = fit_inside(t_rect.shrink(1.5), shot.preview_size);
                        ui.painter()
                            .image(shot.texture.id(), inner, uv, Color32::WHITE);
                        let (stroke_w, stroke_c) = if t_resp.has_focus() {
                            (2.0, p.focus)
                        } else if is_cur {
                            (2.0, p.accent)
                        } else if t_resp.hovered() {
                            (1.5, p.border_strong)
                        } else {
                            (1.0, p.border)
                        };
                        ui.painter().rect_stroke(
                            t_rect,
                            CornerRadius::same(6),
                            Stroke::new(stroke_w, stroke_c),
                            StrokeKind::Inside,
                        );
                    }
                });
                if next_active != *active {
                    *active = next_active;
                    *full_view = None;
                    *loading_full_index = None;
                }
            }
        }
        _ => {}
    }
}

fn draw_screenshot_lightbox(
    ctx: &egui::Context,
    full_rect: Rect,
    model: &mut AppModel,
    gallery: &mut ScreenshotGallery,
    p: &ThemePalette,
) -> Option<Rect> {
    let nav = std::mem::take(&mut model.screenshot_lightbox_nav);
    if nav != 0 {
        gallery.step_active(nav);
    }

    let Some(sel_id) = model.selected_id.clone() else {
        model.close_lightbox();
        return None;
    };

    let (app_name, count, active, tex_id, full_size, alt) = {
        let ScreenshotGallery::Loaded {
            app,
            images,
            active,
            full_view,
            ..
        } = gallery
        else {
            model.close_lightbox();
            return None;
        };
        if app != &sel_id || images.is_empty() {
            model.close_lightbox();
            return None;
        }
        if *active >= images.len() {
            *active = 0;
        }
        let shot = &images[*active];
        let (tex_id, full_size) = match full_view {
            Some(fv) if fv.index == *active => (fv.texture.id(), fv.size),
            _ => (shot.texture.id(), shot.full_size),
        };
        let app_name = model
            .entries
            .iter()
            .find(|e| e.entry.app.id == sel_id.0)
            .map(|e| e.entry.app.name.clone())
            .unwrap_or_else(|| sel_id.0.clone());
        (
            app_name,
            images.len(),
            *active,
            tex_id,
            full_size,
            shot.alt.clone(),
        )
    };

    let mut close_requested = false;
    let mut nav_delta: isize = 0;
    let mut returned_box_rect: Option<Rect> = None;

    egui::Area::new(Id::unique("screenshot_lightbox"))
        .order(egui::Order::Foreground)
        .fixed_pos(full_rect.min)
        .constrain_to(full_rect)
        .show(ctx, |ui| {
            let ppp = ui.ctx().pixels_per_point();
            ui.painter().rect_filled(
                full_rect,
                CornerRadius::ZERO,
                Color32::from_black_alpha(196),
            );
            let backdrop_resp = ui.interact(
                full_rect,
                ui.make_persistent_id("lightbox_backdrop"),
                Sense::click(),
            );

            let outer_margin = if full_rect.width() < 600.0 {
                16.0
            } else {
                28.0
            };
            let max_box = full_rect.shrink(outer_margin);
            let pad = 14.0_f32;
            let content_max_w = (max_box.width() - pad * 2.0).max(160.0);

            let caption_galley = ui.painter().layout(
                alt.clone(),
                FontId::new(TEXT_BODY, FontFamily::Proportional),
                p.ink,
                content_max_w,
            );
            let caption_h = caption_galley.size().y.max(20.0);
            let header_h = 32.0 + SPACE_SM;
            let controls_h = if count > 1 { SPACE_SM + 34.0 } else { 0.0 };
            let footer_h = SPACE_SM + caption_h + controls_h;

            let max_img_w = content_max_w;
            let max_img_h = (max_box.height() - pad * 2.0 - header_h - footer_h).max(120.0);
            let disp_size = fit_size_sharp(Vec2::new(max_img_w, max_img_h), full_size, ppp);

            let min_box_w = 340.0_f32.min(max_box.width());
            let box_w = (disp_size.x + pad * 2.0)
                .max(min_box_w)
                .min(max_box.width());
            let box_h = (disp_size.y + pad * 2.0 + header_h + footer_h).min(max_box.height());
            let box_rect = snap_rect(
                Rect::from_center_size(full_rect.center(), Vec2::new(box_w, box_h)),
                ppp,
            );
            returned_box_rect = Some(box_rect);

            // Absorb clicks inside the modal box so only clicks outside hit `backdrop_resp`
            let _box_resp = ui.interact(
                box_rect,
                ui.make_persistent_id("lightbox_surface"),
                Sense::click(),
            );
            ui.painter()
                .rect_filled(box_rect, CornerRadius::same(12), p.surface);
            ui.painter().rect_stroke(
                box_rect,
                CornerRadius::same(12),
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );

            let inner_rect = box_rect.shrink(pad);
            let mut box_ui = ui.new_child(
                UiBuilder::new()
                    .max_rect(inner_rect)
                    .layout(Layout::top_down(Align::Min)),
            );
            box_ui.set_min_width(inner_rect.width());
            box_ui.set_max_width(inner_rect.width());
            box_ui.spacing_mut().item_spacing.y = SPACE_SM;

            // Header bar: app name + index + close button
            box_ui.horizontal(|ui| {
                let header_text = if count > 1 {
                    format!("{app_name}  ·  Screenshot {} of {count}", active + 1)
                } else {
                    format!("{app_name}  ·  Screenshot")
                };
                ui.label(
                    RichText::new(header_text)
                        .font(FontId::new(TEXT_SUBTITLE, semibold_family()))
                        .color(p.ink),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close_resp = icon_button(
                        ui,
                        ui.make_persistent_id("lightbox_close"),
                        Vec2::splat(30.0),
                        "Close full-size screenshot (Esc)",
                        p,
                        icon::paint_close,
                    );
                    if model.lightbox_just_opened {
                        model.lightbox_just_opened = false;
                        close_resp.request_focus();
                    }
                    if close_resp.clicked() {
                        close_requested = true;
                    }
                });
            });

            // Image viewport
            let (slot_rect, _) = box_ui
                .allocate_exact_size(Vec2::new(inner_rect.width(), disp_size.y), Sense::hover());
            let img_rect = snap_rect(Rect::from_center_size(slot_rect.center(), disp_size), ppp);
            let img_resp = box_ui.interact(
                img_rect,
                box_ui.make_persistent_id("lightbox_image"),
                Sense::hover(),
            );
            img_resp.widget_info(|| WidgetInfo::labeled(Role::Image, true, alt.clone()));
            box_ui
                .painter()
                .rect_filled(img_rect, CornerRadius::same(6), p.bg);
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            box_ui.painter().image(tex_id, img_rect, uv, Color32::WHITE);
            box_ui.painter().rect_stroke(
                img_rect,
                CornerRadius::same(6),
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );

            // Description text (visible & read by screen readers)
            box_ui.add(
                egui::Label::new(
                    RichText::new(&alt)
                        .font(FontId::new(TEXT_BODY, FontFamily::Proportional))
                        .color(p.ink),
                )
                .wrap(),
            );

            // Prev / Next navigation controls when there are multiple screenshots
            if count > 1 {
                box_ui.horizontal(|ui| {
                    let prev_enabled = active > 0;
                    let next_enabled = active + 1 < count;
                    if secondary_button_state(
                        ui,
                        "Previous",
                        "Previous screenshot (Left arrow)",
                        prev_enabled,
                        p,
                    )
                    .clicked()
                    {
                        nav_delta -= 1;
                    }
                    ui.label(
                        RichText::new(format!("{} / {count}", active + 1))
                            .font(FontId::new(TEXT_CAPTION, semibold_family()))
                            .color(p.ink_muted),
                    );
                    if secondary_button_state(
                        ui,
                        "Next",
                        "Next screenshot (Right arrow)",
                        next_enabled,
                        p,
                    )
                    .clicked()
                    {
                        nav_delta += 1;
                    }
                });
            }

            if backdrop_resp.clicked() {
                close_requested = true;
            }
        });

    if nav_delta != 0 {
        gallery.step_active(nav_delta);
    }
    if close_requested {
        model.close_lightbox();
    }
    returned_box_rect
}

fn fit_size_sharp(bounds: Vec2, pixel_size: Vec2, pixels_per_point: f32) -> Vec2 {
    if pixel_size.x <= 0.0 || pixel_size.y <= 0.0 || pixels_per_point <= 0.0 {
        return bounds;
    }
    let native_logical = pixel_size / pixels_per_point;
    let scale = (bounds.x / native_logical.x)
        .min(bounds.y / native_logical.y)
        .min(1.0);
    let raw = native_logical * scale;
    let snap = |v: f32| ((v * pixels_per_point).round() / pixels_per_point).max(1.0);
    Vec2::new(snap(raw.x), snap(raw.y))
}

fn snap_rect(rect: Rect, pixels_per_point: f32) -> Rect {
    if pixels_per_point <= 0.0 {
        return rect;
    }
    let snap = |v: f32| (v * pixels_per_point).round() / pixels_per_point;
    Rect::from_min_max(
        Pos2::new(snap(rect.min.x), snap(rect.min.y)),
        Pos2::new(snap(rect.max.x), snap(rect.max.y)),
    )
}

fn compact_link_button(ui: &mut Ui, label: &str, p: &ThemePalette) -> Response {
    let font = FontId::new(TEXT_CAPTION, semibold_family());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, p.accent_link);
    let desired = Vec2::new(galley.size().x + 2.0, 20.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Link, true, label));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let text_pos = Pos2::new(rect.left(), rect.center().y - galley.size().y * 0.5);
    let text_w = galley.size().x;
    ui.painter().galley(text_pos, galley, p.accent_link);
    if resp.hovered() {
        ui.painter().line_segment(
            [
                Pos2::new(rect.left(), rect.bottom() - 2.0),
                Pos2::new(rect.left() + text_w, rect.bottom() - 2.0),
            ],
            Stroke::new(1.0, p.accent_link),
        );
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(4),
            Stroke::new(2.0, p.focus),
            StrokeKind::Outside,
        );
    }
    resp
}

fn fit_inside(bounds: Rect, image_size: Vec2) -> Rect {
    if image_size.x <= 0.0 || image_size.y <= 0.0 {
        return bounds;
    }
    let scale = (bounds.width() / image_size.x).min(bounds.height() / image_size.y);
    let size = image_size * scale;
    Rect::from_center_size(bounds.center(), size)
}
