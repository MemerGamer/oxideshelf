use crate::{
    engine::{AppId, AppState, Command, Entry, ManualChoice, Offer, Snapshot},
    fonts,
    media::{decode_png, IconAtlas, ScreenshotGallery, MAX_ICON_BYTES},
    model::{
        linux_works_on, other_systems_works_on, AppModel, FilterKind, PrimaryAction, ShelfRow,
        ALL_CATEGORIES,
    },
    theme::{apply_theme, category_tile, contrast_ratio, ThemeMode, DARK_PALETTE, LIGHT_PALETTE},
    ui::{draw_app, handle_keyboard, LayoutReport},
};
use chrono::NaiveDate;
use egui::{Event, Key, Modifiers, Pos2, RawInput, Rect, Vec2};
use oxideshelf_catalog::{
    Account, App, Arch, Category, Install, InstallKind, OtherArch, OtherSystem, Signature, Status,
    System, Verify,
};

fn sample_app(
    id: &str,
    name: &str,
    replaces: &[&str],
    category: Category,
    summary: &str,
    status: Status,
) -> App {
    App {
        id: id.into(),
        name: name.into(),
        replaces: replaces.iter().map(|s| (*s).into()).collect(),
        category,
        summary: summary.into(),
        repo: format!("example/{id}"),
        release_tag: None,
        homepage: Some(format!("https://example.org/{id}")),
        license: "MIT".into(),
        status,
        status_reason: "Sample status reason for testing.".into(),
        account: Account::None,
        caveats: vec!["Sample caveat for testing.".into()],
        checked: NaiveDate::from_ymd_opt(2026, 12, 17).expect("valid date"),
        verify: Verify {
            checksums: Some("SHA256SUMS.txt".into()),
            signature: Signature::None,
            signature_note: String::new(),
        },
        install: vec![
            Install {
                kind: InstallKind::Appimage,
                arch: Arch::X86_64,
                asset: Some(format!("^{id}-[0-9.]+\\.AppImage$")),
                package: None,
                installed_as: None,
            },
            Install {
                kind: InstallKind::FlatpakBundle,
                arch: Arch::X86_64,
                asset: Some(format!("^{id}-[0-9.]+\\.flatpak$")),
                package: None,
                installed_as: None,
            },
            Install {
                kind: InstallKind::Aur,
                arch: Arch::Any,
                asset: None,
                package: Some(format!("{id}-bin")),
                installed_as: None,
            },
            Install {
                kind: InstallKind::Deb,
                arch: Arch::Aarch64,
                asset: Some(format!("^{id}-[0-9.]+\\.deb$")),
                package: None,
                installed_as: None,
            },
            Install {
                kind: InstallKind::Rpm,
                arch: Arch::X86_64,
                asset: Some(format!("^{id}-[0-9.]+\\.rpm$")),
                package: None,
                installed_as: None,
            },
            Install {
                kind: InstallKind::Tarball,
                arch: Arch::X86_64,
                asset: Some(format!("^{id}-[0-9.]+\\.tar\\.gz$")),
                package: None,
                installed_as: None,
            },
        ],
        other_systems: vec![
            OtherSystem {
                system: System::Macos,
                arch: OtherArch::Universal,
                asset: format!("^{id}\\.dmg$"),
            },
            OtherSystem {
                system: System::Windows,
                arch: OtherArch::X86_64,
                asset: format!("^{id}\\.exe$"),
            },
        ],
        media: None,
    }
}

fn sample_snapshot() -> Snapshot {
    Snapshot {
        generated_at: "2026-12-17T12:00:00Z".into(),
        launcher: None,
        entries: vec![
            Entry {
                app: sample_app(
                    "wordcraft",
                    "WordCraft",
                    &["Microsoft Word"],
                    Category::Office,
                    "Word processor in Rust with docx support.",
                    Status::Early,
                ),
                version: Some("v0.21.0".into()),
                released: Some("2026-12-10T10:00:00Z".into()),
                stars: Some(1200),
                problems: Vec::new(),
                icon: None,
                offer: Offer::Managed {
                    version: "v0.21.0".into(),
                    size: 48_000_000,
                },
                state: AppState::Installed {
                    version: Some("v0.21.0".into()),
                    found: false,
                },
            },
            Entry {
                app: sample_app(
                    "docwrite",
                    "DocWrite",
                    &["Microsoft Word"],
                    Category::Office,
                    "Minimal writer for Word documents.",
                    Status::Usable,
                ),
                version: Some("v1.2.0".into()),
                released: Some("2026-12-01T10:00:00Z".into()),
                stars: Some(300),
                problems: Vec::new(),
                icon: None,
                offer: Offer::Managed {
                    version: "v1.2.0".into(),
                    size: 18_000_000,
                },
                state: AppState::NotInstalled,
            },
            Entry {
                app: sample_app(
                    "rusty-teams",
                    "Rusty Teams",
                    &["Microsoft Teams"],
                    Category::Chat,
                    "Native desktop client for Teams chat.",
                    Status::Early,
                ),
                version: Some("v0.10.1".into()),
                released: Some("2026-12-14T10:00:00Z".into()),
                stars: Some(900),
                problems: Vec::new(),
                icon: None,
                offer: Offer::Managed {
                    version: "v0.10.1".into(),
                    size: 62_000_000,
                },
                state: AppState::UpdateAvailable {
                    installed: "v0.9.4".into(),
                    available: "v0.10.1".into(),
                },
            },
            Entry {
                app: sample_app(
                    "gridcraft",
                    "GridCraft",
                    &["Microsoft Excel"],
                    Category::Office,
                    "Spreadsheet editor with xlsx support.",
                    Status::Usable,
                ),
                version: Some("v0.18.0".into()),
                released: Some("2026-12-08T10:00:00Z".into()),
                stars: Some(740),
                problems: Vec::new(),
                icon: None,
                offer: Offer::Managed {
                    version: "v0.18.0".into(),
                    size: 41_000_000,
                },
                state: AppState::Installed {
                    version: Some("v0.18.0".into()),
                    found: true,
                },
            },
            Entry {
                app: sample_app(
                    "mailcraft",
                    "MailCraft",
                    &["Microsoft Outlook"],
                    Category::Mail,
                    "Email client built in Rust.",
                    Status::Experimental,
                ),
                version: Some("v0.5.0".into()),
                released: None,
                stars: None,
                problems: Vec::new(),
                icon: None,
                offer: Offer::Manual {
                    choices: vec![ManualChoice {
                        label: "AUR".into(),
                        command: Some("mailcraft-bin".into()),
                        url: "https://aur.archlinux.org/packages/mailcraft-bin".into(),
                    }],
                },
                state: AppState::NotInstalled,
            },
            Entry {
                app: sample_app(
                    "tetheron",
                    "Tetheron",
                    &["Microsoft Phone Link"],
                    Category::System,
                    "Phone sync utility.",
                    Status::Experimental,
                ),
                version: Some("v0.2.0".into()),
                released: None,
                stars: None,
                problems: Vec::new(),
                icon: None,
                offer: Offer::Unavailable,
                state: AppState::NotInstalled,
            },
        ],
    }
}

#[test]
fn filtering_by_search_and_sidebar_filters() {
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
    assert_eq!(model.counts.all, 6);
    assert_eq!(model.counts.installed, 3); // wordcraft + gridcraft (found) + rusty-teams (update)
    assert_eq!(model.counts.updates, 1);
    assert_eq!(model.counts.for_category(Category::Office), 3);

    model.set_filter(FilterKind::Installed);
    assert_eq!(model.visible_entries.len(), 3);

    model.set_filter(FilterKind::Updates);
    assert_eq!(model.visible_entries.len(), 1);
    assert_eq!(
        model.entries[model.visible_entries[0]].entry.app.id,
        "rusty-teams"
    );

    model.set_filter(FilterKind::Category(Category::Office));
    assert_eq!(model.visible_entries.len(), 3);

    model.set_filter(FilterKind::All);
    model.set_search("WORD docx".into());
    assert_eq!(model.visible_entries.len(), 1);
    assert_eq!(
        model.entries[model.visible_entries[0]].entry.app.id,
        "wordcraft"
    );

    model.set_search("teams".into());
    assert_eq!(model.visible_entries.len(), 1);
    assert_eq!(
        model.entries[model.visible_entries[0]].entry.app.id,
        "rusty-teams"
    );

    model.set_search("nonexistent-xyz".into());
    assert!(model.visible_entries.is_empty());
    assert!(model.rows.is_empty());
}

#[test]
fn grouping_by_replaced_microsoft_product() {
    let model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));

    let headers: Vec<(&str, usize)> = model
        .rows
        .iter()
        .filter_map(|r| match r {
            ShelfRow::GroupHeader { title, count } => Some((title.as_str(), *count)),
            ShelfRow::AppCard { .. } => None,
        })
        .collect();

    assert_eq!(
        headers,
        vec![
            ("Microsoft Excel", 1),
            ("Microsoft Outlook", 1),
            ("Microsoft Phone Link", 1),
            ("Microsoft Teams", 1),
            ("Microsoft Word", 2),
        ]
    );

    // Within Microsoft Word, DocWrite comes alphabetically before WordCraft
    let word_pos = model
        .rows
        .iter()
        .position(|r| matches!(r, ShelfRow::GroupHeader { title, .. } if title == "Microsoft Word"))
        .expect("Microsoft Word group");
    let first_card = match model.rows[word_pos + 1] {
        ShelfRow::AppCard { entry_idx } => &model.entries[entry_idx].entry.app.id,
        _ => panic!("expected AppCard"),
    };
    let second_card = match model.rows[word_pos + 2] {
        ShelfRow::AppCard { entry_idx } => &model.entries[entry_idx].entry.app.id,
        _ => panic!("expected AppCard"),
    };
    assert_eq!(first_card, "docwrite");
    assert_eq!(second_card, "wordcraft");
}

#[test]
fn primary_button_matches_every_app_state() {
    let base_app = sample_app(
        "demo",
        "Demo",
        &["Microsoft Word"],
        Category::Office,
        "Demo app.",
        Status::Usable,
    );
    let make = |offer: Offer, state: AppState| Entry {
        app: base_app.clone(),
        version: Some("v1.0.0".into()),
        released: None,
        stars: None,
        problems: Vec::new(),
        icon: None,
        offer,
        state,
    };

    let managed = || Offer::Managed {
        version: "v1.0.0".into(),
        size: 10_000_000,
    };
    let manual = || Offer::Manual {
        choices: vec![ManualChoice {
            label: "AUR".into(),
            command: Some("demo".into()),
            url: "https://example.org".into(),
        }],
    };

    let a_install = PrimaryAction::for_entry(&make(managed(), AppState::NotInstalled));
    assert_eq!(a_install, PrimaryAction::Install);
    assert_eq!(a_install.label(), "Install");
    assert!(a_install.is_primary());
    assert!(a_install.is_enabled());

    let a_manual = PrimaryAction::for_entry(&make(manual(), AppState::NotInstalled));
    assert_eq!(a_manual, PrimaryAction::HowToInstall);
    assert_eq!(a_manual.label(), "How to install");
    assert!(a_manual.is_enabled());

    let a_unavail = PrimaryAction::for_entry(&make(Offer::Unavailable, AppState::NotInstalled));
    assert_eq!(a_unavail, PrimaryAction::Unavailable);
    assert_eq!(a_unavail.label(), "No build");
    assert!(!a_unavail.is_enabled());

    let a_open = PrimaryAction::for_entry(&make(
        managed(),
        AppState::Installed {
            version: Some("v1.0.0".into()),
            found: false,
        },
    ));
    assert_eq!(a_open, PrimaryAction::Open);
    assert_eq!(a_open.label(), "Open");

    let a_found = PrimaryAction::for_entry(&make(
        managed(),
        AppState::Installed {
            version: None,
            found: true,
        },
    ));
    assert_eq!(a_found, PrimaryAction::Open);

    let a_update = PrimaryAction::for_entry(&make(
        managed(),
        AppState::UpdateAvailable {
            installed: "v0.9.0".into(),
            available: "v1.0.0".into(),
        },
    ));
    assert_eq!(a_update, PrimaryAction::Update);
    assert_eq!(a_update.label(), "Update");
    assert!(a_update.is_primary());

    let a_dl = PrimaryAction::for_entry(&make(
        managed(),
        AppState::Downloading {
            done: 500,
            total: 1000,
        },
    ));
    assert_eq!(a_dl.label(), "50% · Cancel");
    assert_eq!(a_dl.progress_fraction(), Some(0.5));
    assert!(a_dl.is_enabled());

    let a_check = PrimaryAction::for_entry(&make(managed(), AppState::Checking));
    assert_eq!(a_check.label(), "Checking…");
    assert_eq!(a_check.progress_fraction(), Some(1.0));
    assert!(!a_check.is_enabled());

    let a_remove = PrimaryAction::for_entry(&make(managed(), AppState::Removing));
    assert_eq!(a_remove.label(), "Removing…");
    assert!(!a_remove.is_enabled());
}

#[test]
fn keyboard_shortcuts_and_navigation() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    let icons = IconAtlas::default();
    let mut gallery = ScreenshotGallery::Idle;
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));

    let run_events = |model: &mut AppModel, gallery: &mut ScreenshotGallery, events: Vec<Event>| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 700.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            handle_keyboard(ui.ctx(), model);
            draw_app(ui, model, &icons, gallery, ThemeMode::Light, None);
        });
        out.textures_delta.clear();
    };

    // Typing anywhere starts a search
    run_events(&mut model, &mut gallery, vec![Event::Text("w".into())]);
    assert_eq!(model.search, "w");

    // Escape clears search first
    run_events(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(model.search.is_empty());

    // ArrowDown focuses first item, ArrowDown again moves to second, Enter opens details
    run_events(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::ArrowDown,
            physical_key: Some(Key::ArrowDown),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let first_id = model.focused_id.clone().expect("focused first");
    run_events(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::ArrowDown,
            physical_key: Some(Key::ArrowDown),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    let second_id = model.focused_id.clone().expect("focused second");
    assert_ne!(first_id, second_id);

    run_events(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert_eq!(model.selected_id, Some(second_id.clone()));
    // Opening details requests screenshots for the selected app
    let open_cmds = model.drain_commands();
    assert!(open_cmds
        .iter()
        .any(|c| matches!(c, Command::LoadScreenshots { app } if app == &second_id)));

    // Escape closes details when search is empty and marks screenshots for release
    run_events(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(model.selected_id.is_none());
    assert!(model.screenshots_cleared);

    // Ctrl+R sends Command::Refresh
    run_events(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::R,
            physical_key: Some(Key::R),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    let cmds = model.drain_commands();
    assert!(cmds.iter().any(|c| matches!(c, Command::Refresh)));

    // Ctrl+F requests search focus
    run_events(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::F,
            physical_key: Some(Key::F),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    // Focus request is consumed by draw_app on the same frame and focuses search_input
    assert!(ctx.egui_wants_keyboard_input());

    // Ctrl+Q requests quit
    run_events(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::Q,
            physical_key: Some(Key::Q),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
    );
    assert!(model.quit_requested);
}

#[test]
fn layout_from_480px_wide_has_no_overlap() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    apply_theme(&ctx, ThemeMode::Light, true);
    let icons = IconAtlas::default();

    for &(width, with_selection) in &[
        (480.0_f32, false),
        (480.0, true),
        (640.0, false),
        (640.0, true),
        (860.0, true),
        (1040.0, false),
        (1040.0, true),
    ] {
        let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
        let mut gallery = ScreenshotGallery::Idle;
        if with_selection {
            let id = AppId("wordcraft".into());
            model.select_app(Some(id.clone()));
            gallery.start_loading(id);
        }

        let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 700.0));
        let mut report = LayoutReport::default();

        // Run two passes so egui settles panel sizes
        for _ in 0..2 {
            report = LayoutReport::default();
            let input = RawInput {
                screen_rect: Some(viewport),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                draw_app(
                    ui,
                    &mut model,
                    &icons,
                    &mut gallery,
                    ThemeMode::Light,
                    Some(&mut report),
                );
            });
            out.textures_delta.clear();
        }

        // Check sidebar vs list vs detail panel never overlap
        if let (Some(sb), Some(list)) = (report.sidebar_rect, report.list_rect) {
            assert!(
                sb.right() <= list.left() + 0.5,
                "sidebar overlaps list at width {width}: {sb:?} vs {list:?}"
            );
        }
        if let (Some(list), Some(det)) = (report.list_rect, report.detail_rect) {
            assert!(
                list.right() <= det.left() + 0.5,
                "list overlaps detail panel at width {width}: {list:?} vs {det:?}"
            );
        }
        if let Some(det) = report.detail_rect {
            assert!(
                det.left() >= -0.5 && det.right() <= width + 0.5,
                "detail panel overflows viewport at width {width}: {det:?}"
            );
        }

        // Check visible cards fit inside viewport and never overlap each other
        for (i, card) in report.card_rects.iter().enumerate() {
            assert!(
                card.left() >= -0.5 && card.right() <= width + 0.5,
                "card {i} overflows width {width}: {card:?}"
            );
            let btn = report.button_rects[i];
            assert!(
                btn.left() >= card.left() && btn.right() <= card.right(),
                "action button {i} overflows card at width {width}: btn={btn:?} card={card:?}"
            );
            for &(card_idx, sec_btn) in &report.secondary_button_rects {
                if card_idx == i {
                    assert!(
                        sec_btn.left() >= card.left() && sec_btn.right() <= card.right(),
                        "secondary button on card {i} overflows at width {width}: sec={sec_btn:?} card={card:?}"
                    );
                    assert!(
                        !sec_btn.intersects(btn),
                        "secondary button overlaps primary button on card {i} at width {width}"
                    );
                }
            }
            for (j, other) in report.card_rects.iter().enumerate().skip(i + 1) {
                assert!(
                    !card.intersects(*other),
                    "cards {i} and {j} overlap at width {width}: {card:?} vs {other:?}"
                );
            }
        }
    }

    // Also verify Installed and Updates filter views at 480px and 1040px
    for filter in [FilterKind::Installed, FilterKind::Updates] {
        for width in [480.0_f32, 1040.0] {
            let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
            model.set_filter(filter);
            let mut gallery = ScreenshotGallery::Idle;
            let viewport = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 700.0));
            let mut report = LayoutReport::default();
            for _ in 0..2 {
                report = LayoutReport::default();
                let input = RawInput {
                    screen_rect: Some(viewport),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    draw_app(
                        ui,
                        &mut model,
                        &icons,
                        &mut gallery,
                        ThemeMode::Light,
                        Some(&mut report),
                    );
                });
                out.textures_delta.clear();
            }
            assert!(!report.card_rects.is_empty());
            for (i, card) in report.card_rects.iter().enumerate() {
                let btn = report.button_rects[i];
                assert!(btn.left() >= card.left() && btn.right() <= card.right());
                for &(card_idx, sec_btn) in &report.secondary_button_rects {
                    if card_idx == i {
                        assert!(sec_btn.left() >= card.left() && sec_btn.right() <= card.right());
                        assert!(!sec_btn.intersects(btn));
                    }
                }
            }
        }
    }
}

#[test]
fn both_themes_meet_wcag_aa_text_contrast() {
    for (mode, p) in [
        (ThemeMode::Light, &LIGHT_PALETTE),
        (ThemeMode::Dark, &DARK_PALETTE),
    ] {
        let pairs = [
            ("ink on bg", p.ink, p.bg),
            ("ink on sidebar", p.ink, p.sidebar),
            ("ink on surface", p.ink, p.surface),
            ("ink on surface_hover", p.ink, p.surface_hover),
            ("ink on surface_selected", p.ink, p.surface_selected),
            ("ink on input_bg", p.ink, p.input_bg),
            ("ink_muted on bg", p.ink_muted, p.bg),
            ("ink_muted on sidebar", p.ink_muted, p.sidebar),
            ("ink_muted on surface", p.ink_muted, p.surface),
            ("ink_muted on surface_hover", p.ink_muted, p.surface_hover),
            (
                "ink_muted on surface_selected",
                p.ink_muted,
                p.surface_selected,
            ),
            ("accent_on on accent", p.accent_on, p.accent),
            ("accent_on on accent_hover", p.accent_on, p.accent_hover),
            ("accent_on on accent_pressed", p.accent_on, p.accent_pressed),
            ("accent_link on surface", p.accent_link, p.surface),
            ("accent_link on bg", p.accent_link, p.bg),
            (
                "accent_soft_ink on accent_soft",
                p.accent_soft_ink,
                p.accent_soft,
            ),
            (
                "button_secondary_ink on button_secondary_bg",
                p.button_secondary_ink,
                p.button_secondary_bg,
            ),
            (
                "button_secondary_ink on button_secondary_hover",
                p.button_secondary_ink,
                p.button_secondary_hover,
            ),
            (
                "button_disabled_ink on button_disabled_bg",
                p.button_disabled_ink,
                p.button_disabled_bg,
            ),
            (
                "progress_ink on progress_track",
                p.progress_ink,
                p.progress_track,
            ),
            (
                "progress_ink on progress_fill",
                p.progress_ink,
                p.progress_fill,
            ),
            (
                "badge_usable_ink on badge_usable_bg",
                p.badge_usable_ink,
                p.badge_usable_bg,
            ),
            (
                "badge_early_ink on badge_early_bg",
                p.badge_early_ink,
                p.badge_early_bg,
            ),
            (
                "badge_exp_ink on badge_exp_bg",
                p.badge_exp_ink,
                p.badge_exp_bg,
            ),
            ("info_ink on info_bg", p.info_ink, p.info_bg),
            ("danger_on on danger", p.danger_on, p.danger),
            ("danger_ink on danger_soft", p.danger_ink, p.danger_soft),
        ];

        for (label, fg, bg) in pairs {
            let ratio = contrast_ratio(fg, bg);
            assert!(
                ratio >= 4.5,
                "{mode:?} theme contrast failed for {label}: {ratio:.2}:1 (minimum 4.5:1)"
            );
        }

        for cat in ALL_CATEGORIES {
            let tile = category_tile(mode, cat);
            let ratio = contrast_ratio(tile.fg, tile.bg);
            assert!(
                ratio >= 4.5,
                "{mode:?} theme letter tile contrast failed for {cat:?}: {ratio:.2}:1 (minimum 4.5:1)"
            );
        }
    }
}

#[test]
fn icon_atlas_decodes_png_and_enforces_limits() {
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, 4, 4);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("png header");
        writer
            .write_image_data(&[200u8; 4 * 4 * 4])
            .expect("png data");
    }

    // Valid PNG decodes cleanly
    let img = decode_png(&png_bytes, MAX_ICON_BYTES).expect("decode valid png");
    assert_eq!(img.resolution(), [4, 4]);

    // Malformed or oversized buffers are rejected
    assert!(decode_png(b"not a png", MAX_ICON_BYTES).is_none());
    assert!(decode_png(&vec![0u8; MAX_ICON_BYTES + 1], MAX_ICON_BYTES).is_none());

    // IconAtlas packs into one texture and exposes UV lookup
    let ctx = egui::Context::default();
    let mut atlas = IconAtlas::default();
    atlas.seed_from_pngs(std::iter::once((
        "wordcraft".to_owned(),
        std::sync::Arc::from(png_bytes),
    )));
    assert_eq!(atlas.len(), 1);
    atlas.ensure_uploaded(&ctx);
    assert!(atlas.lookup("wordcraft").is_some());
    assert!(atlas.lookup("missing").is_none());
}

#[test]
fn works_on_orders_linux_formats_and_other_systems() {
    let mut app = sample_app(
        "wordcraft",
        "WordCraft",
        &["Microsoft Word"],
        Category::Office,
        "Word processor.",
        Status::Early,
    );
    app.install = vec![
        Install {
            kind: InstallKind::Tarball,
            arch: Arch::X86_64,
            asset: Some("^wordcraft\\.tar\\.gz$".into()),
            package: None,
            installed_as: None,
        },
        Install {
            kind: InstallKind::Rpm,
            arch: Arch::Aarch64,
            asset: Some("^wordcraft\\.rpm$".into()),
            package: None,
            installed_as: None,
        },
        Install {
            kind: InstallKind::Deb,
            arch: Arch::X86_64,
            asset: Some("^wordcraft\\.deb$".into()),
            package: None,
            installed_as: None,
        },
        Install {
            kind: InstallKind::Aur,
            arch: Arch::Any,
            asset: None,
            package: Some("wordcraft-bin".into()),
            installed_as: None,
        },
        Install {
            kind: InstallKind::Flathub,
            arch: Arch::Any,
            asset: None,
            package: Some("org.example.WordCraft".into()),
            installed_as: None,
        },
        Install {
            kind: InstallKind::Appimage,
            arch: Arch::X86_64,
            asset: Some("^wordcraft\\.AppImage$".into()),
            package: None,
            installed_as: None,
        },
    ];
    app.other_systems = vec![
        OtherSystem {
            system: System::Windows,
            arch: OtherArch::Aarch64,
            asset: "^wordcraft-arm64\\.exe$".into(),
        },
        OtherSystem {
            system: System::Windows,
            arch: OtherArch::X86_64,
            asset: "^wordcraft-x64\\.exe$".into(),
        },
        OtherSystem {
            system: System::Macos,
            arch: OtherArch::X86_64,
            asset: "^wordcraft-intel\\.dmg$".into(),
        },
        OtherSystem {
            system: System::Macos,
            arch: OtherArch::Aarch64,
            asset: "^wordcraft-arm64\\.dmg$".into(),
        },
        OtherSystem {
            system: System::Macos,
            arch: OtherArch::Universal,
            asset: "^wordcraft-universal\\.dmg$".into(),
        },
    ];

    let (formats, arches) = linux_works_on(&app.install);
    assert_eq!(
        formats,
        vec!["AppImage", "Flatpak", "Arch", "deb", "rpm", "tarball"]
    );
    assert_eq!(arches, vec!["x86_64", "ARM64"]);

    let others = other_systems_works_on(&app);
    assert_eq!(others.len(), 2);
    assert_eq!(others[0].0, "macOS");
    let mac_labels: Vec<&str> = others[0].1.iter().map(|(l, _)| *l).collect();
    assert_eq!(
        mac_labels,
        vec![
            "Universal (Intel and Apple silicon)",
            "Apple silicon (M chips)",
            "Intel",
        ]
    );
    assert_eq!(others[1].0, "Windows");
    let win_labels: Vec<&str> = others[1].1.iter().map(|(l, _)| *l).collect();
    assert_eq!(win_labels, vec!["x64", "ARM64"]);
}

#[test]
fn real_core_initial_snapshot_includes_all_app_icons() {
    let dir = std::env::temp_dir().join(format!("oxideshelf-test-{}", std::process::id()));
    let paths = crate::engine::Paths {
        data_dir: dir.join("data"),
        cache_dir: dir.join("cache"),
    };
    let engine = crate::engine::AppEngine::start(paths, Box::new(|| {}));
    let initial = engine.initial();
    assert!(!initial.entries.is_empty());
    let missing: Vec<&str> = initial
        .entries
        .iter()
        .filter(|e| e.icon.is_none())
        .map(|e| e.app.id.as_str())
        .collect();
    assert!(
        missing.is_empty(),
        "built-in snapshot is missing icons for: {missing:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn canceled_download_shows_no_error_and_failed_action_persists() {
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
    let app = AppId("docwrite".into());

    // Simulate a download started and canceled by the user
    model.apply_events(vec![crate::engine::Event::State {
        app: app.clone(),
        state: AppState::Downloading {
            done: 500,
            total: 1000,
        },
    }]);
    let idx = model
        .entries
        .iter()
        .position(|e| e.entry.app.id == "docwrite")
        .expect("docwrite index");
    model.trigger_primary_action(idx);
    let cmds = model.drain_commands();
    assert!(cmds
        .iter()
        .any(|c| matches!(c, Command::Cancel { app: a } if a == &app)));

    // Engine sends State first, then Failed("The download was canceled...")
    model.apply_events(vec![
        crate::engine::Event::State {
            app: app.clone(),
            state: AppState::NotInstalled,
        },
        crate::engine::Event::Failed {
            app: Some(app.clone()),
            message: "The download was canceled; the previous version is still available.".into(),
        },
    ]);
    assert!(
        !model.app_errors.contains_key(&app),
        "canceled download must not show an error"
    );

    // Real failure (State first, then Failed) must stay visible until next action
    model.apply_events(vec![
        crate::engine::Event::State {
            app: app.clone(),
            state: AppState::NotInstalled,
        },
        crate::engine::Event::Failed {
            app: Some(app.clone()),
            message: "The network request failed.".into(),
        },
    ]);
    assert_eq!(
        model.app_errors.get(&app).map(String::as_str),
        Some("The network request failed.")
    );
}

#[test]
fn an_error_after_a_canceled_download_is_shown_the_first_time() {
    use crate::engine::Event;
    // A download that waited in the queue ends without a message, and one that was just finished
    // ends as installed.
    for ended in [
        AppState::NotInstalled,
        AppState::Installed {
            version: None,
            found: false,
        },
    ] {
        let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
        let app = AppId("docwrite".into());
        let state = |state| Event::State {
            app: app.clone(),
            state,
        };
        model.apply_events(vec![state(AppState::Downloading { done: 0, total: 9 })]);
        let idx = model
            .entries
            .iter()
            .position(|e| e.entry.app.id == "docwrite")
            .expect("docwrite index");
        model.trigger_primary_action(idx);
        model.apply_events(vec![state(ended)]);
        model.trigger_open(app.clone());
        model.apply_events(vec![Event::Failed {
            app: Some(app.clone()),
            message: "The app's file is missing.".into(),
        }]);
        assert_eq!(
            model.app_errors.get(&app).map(String::as_str),
            Some("The app's file is missing.")
        );
    }
}

#[test]
fn offline_banner_persists_across_local_catalog_snapshots_until_refresh_succeeds() {
    let snap = sample_snapshot();
    let mut model = AppModel::new(snap.clone(), Some(ThemeMode::Light));

    model.mark_refresh_started();
    model.apply_events(vec![crate::engine::Event::Offline]);
    assert!(model.offline);

    // A local catalog snapshot (e.g. after install/remove, same generated_at, no refresh) keeps offline=true
    model.apply_events(vec![crate::engine::Event::Catalog(snap.clone())]);
    assert!(model.offline);

    // An actual refresh clears offline=false
    model.trigger_refresh();
    model.apply_events(vec![crate::engine::Event::Catalog(snap)]);
    assert!(!model.offline);
}

#[test]
fn a_startup_error_stays_visible_when_the_first_list_arrives() {
    let snap = sample_snapshot();
    let mut model = AppModel::new(snap.clone(), Some(ThemeMode::Light));
    model.apply_events(vec![
        crate::engine::Event::Failed {
            app: None,
            message: "The installed-app record is damaged.".into(),
        },
        crate::engine::Event::Catalog(snap),
    ]);
    assert_eq!(
        model.global_error.as_deref(),
        Some("The installed-app record is damaged.")
    );
}

#[test]
fn clicking_a_view_in_the_sidebar_changes_the_list() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    let icons = IconAtlas::default();
    let mut gallery = ScreenshotGallery::Idle;
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
    let mut seen = std::collections::HashSet::new();
    for y in (60..560).step_by(8) {
        let pos = Pos2::new(60.0, y as f32);
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![Event::PointerMoved(pos)],
            vec![button(true)],
            vec![button(false)],
        ] {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 700.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                draw_app(ui, &mut model, &icons, &mut gallery, ThemeMode::Light, None);
            });
            out.textures_delta.clear();
        }
        seen.insert(format!("{:?}", model.filter));
        let shown = model.visible_entries.clone();
        model.rebuild_rows();
        assert_eq!(shown, model.visible_entries, "{:?}", model.filter);
    }
    for view in ["All", "Installed", "Updates"] {
        assert!(seen.contains(view), "{view} was not clicked: {seen:?}");
    }
}

#[test]
fn clicking_a_card_button_installs_and_clicking_the_card_opens_details() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    let icons = IconAtlas::default();
    let mut gallery = ScreenshotGallery::Idle;
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
    let mut pass = |model: &mut AppModel, events: Vec<Event>| {
        let mut report = LayoutReport::default();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 700.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            draw_app(
                ui,
                model,
                &icons,
                &mut gallery,
                ThemeMode::Light,
                Some(&mut report),
            );
        });
        out.textures_delta.clear();
        report
    };
    let mut click = |model: &mut AppModel, pos: Pos2| {
        pass(model, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            pass(
                model,
                vec![Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        pass(model, Vec::new())
    };
    let report = click(&mut model, Pos2::new(1.0, 1.0));
    let action = |model: &AppModel, i: usize| {
        PrimaryAction::for_entry(&model.entries[model.visible_entries[i]].entry)
    };
    let i = (0..report.button_rects.len())
        .find(|&i| action(&model, i) == PrimaryAction::Install)
        .expect("a visible app that can be installed");
    let expected = model.entries[model.visible_entries[i]].entry.app.id.clone();

    click(&mut model, report.button_rects[i].center());
    assert!(
        model.selected_id.is_none(),
        "the button must not open details"
    );
    let commands = model.drain_commands();
    assert!(
        matches!(commands.as_slice(), [Command::Install { app }] if app.0 == expected),
        "{commands:?}"
    );

    click(
        &mut model,
        report.card_rects[i].left_center() + Vec2::new(150.0, 0.0),
    );
    assert_eq!(model.selected_id, Some(AppId(expected)));
}

#[test]
fn theme_preference_resolves_absolute_xdg_paths_and_handles_invalid_files() {
    // The XDG rules apply only on Linux.
    #[cfg(target_os = "linux")]
    {
        use std::ffi::OsStr;

        // Ignores relative XDG_CONFIG_HOME and falls back to absolute HOME/.config
        let resolved = crate::resolve_theme_path(
            Some(OsStr::new("/tmp/test-home")),
            Some(OsStr::new("relative/config")),
        );
        assert_eq!(
            resolved,
            Some(std::path::PathBuf::from(
                "/tmp/test-home/.config/oxideshelf/theme.txt"
            ))
        );

        // Ignores relative HOME when XDG_CONFIG_HOME is missing
        assert_eq!(
            crate::resolve_theme_path(Some(OsStr::new("relative/home")), None),
            None
        );

        // Uses absolute XDG_CONFIG_HOME when valid
        assert_eq!(
            crate::resolve_theme_path(
                Some(OsStr::new("/tmp/test-home")),
                Some(OsStr::new("/tmp/xdg-cfg")),
            ),
            Some(std::path::PathBuf::from(
                "/tmp/xdg-cfg/oxideshelf/theme.txt"
            ))
        );
    }

    let dir = std::env::temp_dir().join(format!("oxideshelf-theme-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("oxideshelf/theme.txt");

    // Missing file returns None
    assert_eq!(crate::load_theme_preference(&path), None);

    // Round-trip Light and Dark
    crate::save_theme_preference(&path, ThemeMode::Dark);
    assert_eq!(crate::load_theme_preference(&path), Some(ThemeMode::Dark));
    crate::save_theme_preference(&path, ThemeMode::Light);
    assert_eq!(crate::load_theme_preference(&path), Some(ThemeMode::Light));

    // Damaged content is ignored
    std::fs::write(&path, "purple\n").expect("write damaged");
    assert_eq!(crate::load_theme_preference(&path), None);

    // Oversized file is ignored
    std::fs::write(&path, "dark ".repeat(30)).expect("write oversized");
    assert_eq!(crate::load_theme_preference(&path), None);

    // Directory at target path is ignored
    let _ = std::fs::remove_file(&path);
    std::fs::create_dir_all(&path).expect("create dir at path");
    assert_eq!(crate::load_theme_preference(&path), None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_theme_override_does_not_request_save_and_missing_choice_follows_system() {
    let ctx = egui::Context::default();

    // Without override, follows system (default light in headless ctx)
    let model_auto = AppModel::new(sample_snapshot(), None);
    assert_eq!(model_auto.theme_override, None);
    assert!(!model_auto.theme_save_requested);
    assert_eq!(crate::ui::active_theme(&ctx, &model_auto), ThemeMode::Light);

    // --theme dark sets override without requesting save
    let mut model_cli = AppModel::new(sample_snapshot(), Some(ThemeMode::Dark));
    assert_eq!(model_cli.theme_override, Some(ThemeMode::Dark));
    assert!(!model_cli.theme_save_requested);
    assert_eq!(crate::ui::active_theme(&ctx, &model_cli), ThemeMode::Dark);

    // Clicking the header toggle sets user choice and marks for saving
    model_cli.set_user_theme(ThemeMode::Light);
    assert_eq!(model_cli.theme_override, Some(ThemeMode::Light));
    assert!(model_cli.theme_save_requested);
}

fn make_test_png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("png header");
        let data = rgb.repeat((width * height) as usize);
        writer.write_image_data(&data).expect("png data");
    }
    out
}

#[test]
fn screenshot_lightbox_opens_navigates_frees_memory_and_restores_focus() {
    use crate::media::{DecodedMedia, MediaDecoder, SCREENSHOT_PREVIEW_MAX_DIM};
    use std::sync::Arc;

    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    apply_theme(&ctx, ThemeMode::Light, true);
    let icons = IconAtlas::default();

    let app_id = AppId("wordcraft".into());
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
    model.select_app(Some(app_id.clone()));

    // Decode two screenshots off-thread via MediaDecoder: one large (1200x800) and one small (480x300)
    let large_png: Arc<[u8]> = Arc::from(make_test_png(1200, 800, [40, 80, 120]));
    let small_png: Arc<[u8]> = Arc::from(make_test_png(480, 300, [120, 60, 40]));
    let decoder = MediaDecoder::start(Arc::new(|| {}));
    decoder.decode_screenshots(
        app_id.clone(),
        vec![
            crate::engine::Screenshot {
                png: Arc::clone(&large_png),
                alt: "Main document workspace".into(),
            },
            crate::engine::Screenshot {
                png: Arc::clone(&small_png),
                alt: "Inspector sidebar".into(),
            },
        ],
    );

    let mut decoded_batch = None;
    for _ in 0..100 {
        let items = decoder.poll();
        if let Some(DecodedMedia::Screenshots { app, images }) = items.into_iter().next() {
            assert_eq!(app, app_id);
            decoded_batch = Some(images);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let decoded = decoded_batch.expect("decoded screenshots from background thread");
    assert_eq!(decoded.len(), 2);
    // Large screenshot preview is downscaled off-thread while keeping full_size
    assert!(decoded[0].preview.width() <= SCREENSHOT_PREVIEW_MAX_DIM);
    assert_eq!(decoded[0].full_size, [1200, 800]);
    // Smaller screenshot stays at full resolution
    assert_eq!(decoded[1].preview.resolution(), [480, 300]);
    assert_eq!(decoded[1].full_size, [480, 300]);

    let mut gallery = ScreenshotGallery::Idle;
    gallery.set_decoded(&ctx, app_id.clone(), decoded);
    assert!(!gallery.has_full_texture());

    let pass = |model: &mut AppModel, gallery: &mut ScreenshotGallery, events: Vec<Event>| {
        let mut report = LayoutReport::default();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 700.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            handle_keyboard(ui.ctx(), model);
            draw_app(
                ui,
                model,
                &icons,
                gallery,
                ThemeMode::Light,
                Some(&mut report),
            );
        });
        out.textures_delta.clear();
        report
    };
    let click = |model: &mut AppModel, gallery: &mut ScreenshotGallery, pos: Pos2| {
        pass(model, gallery, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            pass(
                model,
                gallery,
                vec![Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        pass(model, gallery, Vec::new())
    };

    let rep = pass(&mut model, &mut gallery, Vec::new());
    let hero_rect = rep.hero_screenshot_rect.expect("hero screenshot rect");

    // Clicking the hero screenshot opens the lightbox
    let rep = click(&mut model, &mut gallery, hero_rect.center());
    assert!(model.screenshot_lightbox_open);
    let lb_rect = rep.lightbox_rect.expect("lightbox rect");

    // Opening requests full-res decode via MediaDecoder
    let (req_app, req_idx, req_png) = gallery
        .pending_full_request()
        .expect("full decode requested for 1200x800 screenshot");
    assert_eq!(req_app, app_id);
    assert_eq!(req_idx, 0);
    decoder.decode_full_screenshot(req_app, req_idx, req_png);

    let mut full_img = None;
    for _ in 0..100 {
        if let Some(DecodedMedia::FullScreenshot { image, .. }) = decoder.poll().into_iter().next()
        {
            full_img = image;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    gallery.set_full_decoded(&ctx, &app_id, 0, Some(full_img.expect("full image")));
    assert!(gallery.has_full_texture());

    // Clicking inside the lightbox image does NOT close it
    click(&mut model, &mut gallery, lb_rect.center());
    assert!(model.screenshot_lightbox_open);

    // ArrowRight moves to screenshot 2 (and frees full_view of screenshot 1)
    pass(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::ArrowRight,
            physical_key: Some(Key::ArrowRight),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(matches!(
        gallery,
        ScreenshotGallery::Loaded { active: 1, .. }
    ));
    assert!(!gallery.has_full_texture());

    // ArrowLeft moves back to screenshot 1
    pass(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::ArrowLeft,
            physical_key: Some(Key::ArrowLeft),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(matches!(
        gallery,
        ScreenshotGallery::Loaded { active: 0, .. }
    ));

    // Clicking outside the lightbox closes it, frees memory, and restores focus to hero
    click(&mut model, &mut gallery, Pos2::new(4.0, 4.0));
    assert!(!model.screenshot_lightbox_open);
    gallery.close_lightbox();
    assert!(!gallery.has_full_texture());
    pass(&mut model, &mut gallery, Vec::new());
    let hero_id = egui::Id::unique(("screenshot_hero", &app_id.0));
    assert_eq!(ctx.memory(|m| m.focused()), Some(hero_id));

    // Pressing Enter while hero screenshot has focus opens the lightbox again
    pass(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(model.screenshot_lightbox_open);

    // Escape closes the lightbox without closing details
    pass(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(!model.screenshot_lightbox_open);
    assert_eq!(model.selected_id, Some(app_id));
}

#[test]
fn updates_list_update_all_and_open_on_update_card() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    apply_theme(&ctx, ThemeMode::Light, true);
    let icons = IconAtlas::default();
    let mut gallery = ScreenshotGallery::Idle;

    let mut snap = sample_snapshot();
    // Make a second app have an update available
    snap.entries[0].state = AppState::UpdateAvailable {
        installed: "v0.20.0".into(),
        available: "v0.21.0".into(),
    };
    let mut model = AppModel::new(snap, Some(ThemeMode::Light));
    assert_eq!(model.counts.updates, 2);
    model.set_filter(FilterKind::Updates);

    let pass = |model: &mut AppModel, gallery: &mut ScreenshotGallery, events: Vec<Event>| {
        let mut report = LayoutReport::default();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 700.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            draw_app(
                ui,
                model,
                &icons,
                gallery,
                ThemeMode::Light,
                Some(&mut report),
            );
        });
        out.textures_delta.clear();
        report
    };
    let click = |model: &mut AppModel, gallery: &mut ScreenshotGallery, pos: Pos2| {
        pass(model, gallery, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            pass(
                model,
                gallery,
                vec![Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        pass(model, gallery, Vec::new())
    };

    let rep = pass(&mut model, &mut gallery, Vec::new());
    // Clicking Open on the first UpdateAvailable card opens without triggering Update or details
    let open_rect = rep
        .secondary_button_rects
        .iter()
        .find(|&&(card_idx, _)| card_idx == 0)
        .expect("Open button on UpdateAvailable card")
        .1;
    let first_id = model.entries[model.visible_entries[0]].entry.app.id.clone();
    click(&mut model, &mut gallery, open_rect.center());
    assert!(model.selected_id.is_none());
    let cmds = model.drain_commands();
    assert!(matches!(cmds.as_slice(), [Command::Open { app }] if app.0 == first_id));

    // Clicking "Update all" queues updates for both apps
    let update_all_rect = rep.update_all_rect.expect("Update all button");
    click(&mut model, &mut gallery, update_all_rect.center());
    let cmds = model.drain_commands();
    assert_eq!(cmds.len(), 2);
    assert!(cmds.iter().all(|c| matches!(c, Command::Update { .. })));

    // Actively downloading update stays visible in Updates list
    model.apply_events(vec![crate::engine::Event::State {
        app: AppId("rusty-teams".into()),
        state: AppState::Downloading {
            done: 50,
            total: 100,
        },
    }]);
    assert!(model
        .visible_entries
        .iter()
        .any(|&idx| model.entries[idx].entry.app.id == "rusty-teams"));
}

#[test]
fn installed_list_offers_remove_with_confirmation() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    apply_theme(&ctx, ThemeMode::Light, true);
    let icons = IconAtlas::default();
    let mut gallery = ScreenshotGallery::Idle;
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
    model.set_filter(FilterKind::Installed);

    let pass = |model: &mut AppModel, gallery: &mut ScreenshotGallery, events: Vec<Event>| {
        let mut report = LayoutReport::default();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 700.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            draw_app(
                ui,
                model,
                &icons,
                gallery,
                ThemeMode::Light,
                Some(&mut report),
            );
        });
        out.textures_delta.clear();
        report
    };
    let click = |model: &mut AppModel, gallery: &mut ScreenshotGallery, pos: Pos2| {
        pass(model, gallery, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            pass(
                model,
                gallery,
                vec![Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        pass(model, gallery, Vec::new())
    };

    let rep = pass(&mut model, &mut gallery, Vec::new());
    // Find wordcraft (Installed, found: false) card index in visible_entries
    let wc_card_idx = model
        .visible_entries
        .iter()
        .position(|&idx| model.entries[idx].entry.app.id == "wordcraft")
        .expect("wordcraft visible in Installed");
    let remove_btn = rep
        .secondary_button_rects
        .iter()
        .find(|&&(ci, _)| ci == wc_card_idx)
        .expect("Remove button on Installed card")
        .1;

    // Clicking Remove asks for confirmation without opening details or deleting immediately
    let rep = click(&mut model, &mut gallery, remove_btn.center());
    assert!(model.selected_id.is_none());
    assert_eq!(model.confirm_remove, Some(AppId("wordcraft".into())));
    assert!(model.drain_commands().is_empty());

    // Clicking Keep cancels confirmation
    let keep_btn = rep
        .secondary_button_rects
        .iter()
        .find(|&&(ci, _)| ci == wc_card_idx)
        .expect("Keep button on confirming card")
        .1;
    let rep = click(&mut model, &mut gallery, keep_btn.center());
    assert_eq!(model.confirm_remove, None);

    // Clicking Remove again, then confirming with "Remove app" sends Command::Remove
    let remove_btn = rep
        .secondary_button_rects
        .iter()
        .find(|&&(ci, _)| ci == wc_card_idx)
        .expect("Remove button restored")
        .1;
    let rep = click(&mut model, &mut gallery, remove_btn.center());
    click(
        &mut model,
        &mut gallery,
        rep.button_rects[wc_card_idx].center(),
    );
    let cmds = model.drain_commands();
    assert!(matches!(cmds.as_slice(), [Command::Remove { app }] if app.0 == "wordcraft"));
}

#[test]
fn duplicate_update_and_update_all_skip_active_updates() {
    let mut snap = sample_snapshot();
    snap.entries[0].state = AppState::UpdateAvailable {
        installed: "v0.20.0".into(),
        available: "v0.21.0".into(),
    };
    let mut model = AppModel::new(snap, Some(ThemeMode::Light));
    model.set_filter(FilterKind::Updates);

    let rt_idx = model
        .entries
        .iter()
        .position(|e| e.entry.app.id == "rusty-teams")
        .expect("rusty-teams index");

    // Triggering Update twice on the same app before State arrives sends only one Command::Update
    model.trigger_primary_action(rt_idx);
    model.trigger_primary_action(rt_idx);
    let cmds = model.drain_commands();
    assert_eq!(cmds.len(), 1);
    assert!(matches!(&cmds[0], Command::Update { app } if app.0 == "rusty-teams"));

    // trigger_update_all skips rusty-teams (already in active_updates) and only updates wordcraft
    model.trigger_update_all();
    let cmds = model.drain_commands();
    assert_eq!(cmds.len(), 1);
    assert!(matches!(&cmds[0], Command::Update { app } if app.0 == "wordcraft"));

    // A second trigger_update_all sends nothing because both are active
    model.trigger_update_all();
    assert!(model.drain_commands().is_empty());
}

#[test]
fn lightbox_disables_background_focus_and_activation() {
    use crate::media::DecodedScreenshot;
    use std::sync::Arc;

    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    apply_theme(&ctx, ThemeMode::Light, true);
    let icons = IconAtlas::default();

    let app_id = AppId("wordcraft".into());
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
    model.select_app(Some(app_id.clone()));
    let _ = model.drain_commands();

    let png: Arc<[u8]> = Arc::from(make_test_png(480, 300, [40, 80, 120]));
    let img = decode_png(&png, crate::media::MAX_SCREENSHOT_BYTES).expect("decode png");
    let mut gallery = ScreenshotGallery::Idle;
    gallery.set_decoded(
        &ctx,
        app_id,
        vec![DecodedScreenshot {
            preview: img,
            full_size: [480, 300],
            png,
            alt: "Only screenshot".into(),
        }],
    );

    let pass = |model: &mut AppModel, gallery: &mut ScreenshotGallery, events: Vec<Event>| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1040.0, 700.0))),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            handle_keyboard(ui.ctx(), model);
            draw_app(ui, model, &icons, gallery, ThemeMode::Light, None);
        });
        out.textures_delta.clear();
    };

    model.open_lightbox();
    pass(&mut model, &mut gallery, Vec::new());

    // Pressing Tab many times and pressing Space/Enter must not reach or activate any background widget
    let initial_focus = ctx.memory(|m| m.focused());
    assert!(
        initial_focus.is_some(),
        "lightbox close button receives focus on open"
    );
    for _ in 0..12 {
        pass(
            &mut model,
            &mut gallery,
            vec![Event::Key {
                key: Key::Tab,
                physical_key: Some(Key::Tab),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let cur = ctx.memory(|m| m.focused());
        assert!(
            cur == initial_focus || cur.is_none(),
            "Tab must not move focus onto disabled background widgets while lightbox is open: {cur:?}"
        );
        pass(
            &mut model,
            &mut gallery,
            vec![Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(model.filter, FilterKind::All);
        assert!(model.confirm_remove.is_none());
        assert!(model.drain_commands().is_empty());
        // Re-open if Enter activated the focused lightbox close button
        if !model.screenshot_lightbox_open {
            model.open_lightbox();
            pass(&mut model, &mut gallery, Vec::new());
        }
    }

    // Space on the focused lightbox close button closes the lightbox cleanly
    pass(
        &mut model,
        &mut gallery,
        vec![Event::Key {
            key: Key::Space,
            physical_key: Some(Key::Space),
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
    );
    assert!(!model.screenshot_lightbox_open);
    assert_eq!(model.filter, FilterKind::All);
    assert!(model.confirm_remove.is_none());
    assert!(model.drain_commands().is_empty());
}

#[cfg(unix)]
#[test]
fn theme_preference_follows_and_preserves_symlinks() {
    let dir = std::env::temp_dir().join(format!("oxideshelf-theme-symlink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let target = dir.join("dotfiles/theme.txt");
    let link = dir.join("config/oxideshelf/theme.txt");
    std::fs::create_dir_all(target.parent().expect("target parent")).expect("mkdir target");
    std::fs::create_dir_all(link.parent().expect("link parent")).expect("mkdir link");
    std::fs::write(&target, "dark\n").expect("write target");
    std::os::unix::fs::symlink(&target, &link).expect("create symlink");

    // Loading follows symlink
    assert_eq!(crate::load_theme_preference(&link), Some(ThemeMode::Dark));

    // Saving through symlink updates target and keeps symlink intact
    crate::save_theme_preference(&link, ThemeMode::Light);
    assert!(std::fs::symlink_metadata(&link)
        .expect("link meta")
        .file_type()
        .is_symlink());
    assert_eq!(crate::load_theme_preference(&link), Some(ThemeMode::Light));
    assert_eq!(
        std::fs::read_to_string(&target).expect("read target"),
        "light\n"
    );

    // Dangling symlink is ignored
    std::fs::remove_file(&target).expect("remove target");
    assert_eq!(crate::load_theme_preference(&link), None);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failed_full_screenshot_decode_clears_loading_state() {
    use crate::media::{DecodedMedia, DecodedScreenshot, MediaDecoder};
    use std::sync::Arc;

    let ctx = egui::Context::default();
    let app_id = AppId("wordcraft".into());
    let small_png: Arc<[u8]> = Arc::from(make_test_png(480, 300, [40, 80, 120]));
    let preview_img = decode_png(&small_png, crate::media::MAX_SCREENSHOT_BYTES).expect("preview");

    let mut gallery = ScreenshotGallery::Idle;
    gallery.set_decoded(
        &ctx,
        app_id.clone(),
        vec![DecodedScreenshot {
            preview: preview_img,
            full_size: [1200, 800],
            png: Arc::from(b"corrupt png bytes".as_slice()),
            alt: "Broken full image".into(),
        }],
    );

    let (req_app, req_idx, req_png) = gallery
        .pending_full_request()
        .expect("requests full decode");
    assert!(gallery.is_loading_full());

    let decoder = MediaDecoder::start(Arc::new(|| {}));
    decoder.decode_full_screenshot(req_app, req_idx, req_png);

    let mut received = None;
    for _ in 0..100 {
        if let Some(DecodedMedia::FullScreenshot { app, index, image }) =
            decoder.poll().into_iter().next()
        {
            received = Some((app, index, image));
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let (app, idx, image) = received.expect("MediaDecoder sends result even on failure");
    assert!(image.is_none());
    gallery.set_full_decoded(&ctx, &app, idx, image);
    assert!(!gallery.is_loading_full());
    assert!(!gallery.has_full_texture());
}

fn snapshot_naming(version: Option<&str>) -> Snapshot {
    let mut snapshot = sample_snapshot();
    snapshot.launcher = version.and_then(oxideshelf_core::LauncherRelease::new);
    snapshot
}

fn model_running(version: &'static str, news: Option<&str>) -> AppModel {
    let mut model = AppModel::new(snapshot_naming(None), Some(ThemeMode::Light));
    model.running_version = version;
    model.apply_events(vec![crate::engine::Event::Catalog(snapshot_naming(news))]);
    model
}

#[test]
fn notice_shows_for_a_newer_release_and_names_its_page() {
    let model = model_running("0.1.0", Some("0.1.1"));
    let notice = model.update_notice.as_ref().expect("a notice");
    assert_eq!(notice.version, "0.1.1");
    assert_eq!(
        notice.url,
        "https://github.com/MemerGamer/oxideshelf/releases/tag/v0.1.1"
    );
}

#[test]
fn notice_is_absent_for_the_same_older_or_unknown_version() {
    assert!(model_running("0.1.1", Some("0.1.1"))
        .update_notice
        .is_none());
    assert!(model_running("0.2.0", Some("0.1.1"))
        .update_notice
        .is_none());
    // An older catalog has no news at all.
    assert!(model_running("0.1.0", None).update_notice.is_none());
}

#[test]
fn newer_launcher_with_older_catalog_works_like_before() {
    let mut model = AppModel::new(snapshot_naming(None), Some(ThemeMode::Light));
    let apps = model.entries.len();
    assert!(apps > 0);
    assert!(model.update_notice.is_none());
    model.apply_events(vec![crate::engine::Event::Catalog(snapshot_naming(None))]);
    assert!(model.update_notice.is_none());
    assert_eq!(model.entries.len(), apps);
}

#[test]
fn notice_ignores_pre_releases_unless_this_copy_is_one() {
    assert!(model_running("0.1.0", Some("0.2.0-rc.1"))
        .update_notice
        .is_none());
    assert!(model_running("0.2.0-rc.1", Some("0.2.0-rc.2"))
        .update_notice
        .is_some());
    assert!(model_running("0.2.0-rc.1", Some("0.2.0"))
        .update_notice
        .is_some());
}

#[test]
fn notice_follows_the_latest_catalog() {
    let mut model = model_running("0.1.0", Some("0.1.1"));
    assert!(model.update_notice.is_some());
    // A catalog that no longer names a release takes the notice away; one that names a newer one
    // changes it.
    model.apply_events(vec![crate::engine::Event::Catalog(snapshot_naming(None))]);
    assert!(model.update_notice.is_none());
    model.apply_events(vec![crate::engine::Event::Catalog(snapshot_naming(Some(
        "0.3.0",
    )))]);
    assert_eq!(model.update_notice.as_ref().unwrap().version, "0.3.0");
}

#[test]
fn dismissing_hides_the_notice_for_that_version_only() {
    let mut model = model_running("0.1.0", Some("0.1.1"));
    assert_eq!(model.take_update_dismissal(), None);
    model.dismiss_update_notice();
    assert!(model.update_notice.is_none());
    assert_eq!(model.take_update_dismissal().as_deref(), Some("0.1.1"));
    assert_eq!(model.take_update_dismissal(), None, "written once");

    // The same catalog arrives again (a refresh): still dismissed.
    model.apply_events(vec![crate::engine::Event::Catalog(snapshot_naming(Some(
        "0.1.1",
    )))]);
    assert!(model.update_notice.is_none());
    // A newer release is news again.
    model.apply_events(vec![crate::engine::Event::Catalog(snapshot_naming(Some(
        "0.1.2",
    )))]);
    assert_eq!(model.update_notice.as_ref().unwrap().version, "0.1.2");
}

#[test]
fn dismissal_from_an_earlier_session_is_respected_from_the_first_frame() {
    let mut model = AppModel::new(snapshot_naming(Some("0.1.1")), Some(ThemeMode::Light));
    model.running_version = "0.1.0";
    model.set_dismissed_update(None);
    assert!(model.update_notice.is_some());
    model.set_dismissed_update(Some("0.1.1".into()));
    assert!(model.update_notice.is_none());
    model.set_dismissed_update(Some("0.1.0".into()));
    assert!(model.update_notice.is_some());
}

#[test]
fn release_page_goes_through_the_normal_link_command() {
    let mut model = model_running("0.1.0", Some("0.1.1"));
    let url = model.update_notice.as_ref().unwrap().url.clone();
    model.trigger_open_url(url.clone());
    let commands = model.drain_commands();
    assert_eq!(commands.len(), 1);
    assert!(matches!(&commands[0], Command::OpenUrl { url: sent } if *sent == url));
}

#[test]
fn notice_is_drawn_inside_the_window_from_480px_up() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    apply_theme(&ctx, ThemeMode::Light, true);
    let icons = IconAtlas::default();
    for width in [480.0_f32, 640.0, 1040.0] {
        let mut tops = Vec::new();
        for news in [None, Some("0.1.1")] {
            let mut model = model_running("0.1.0", news);
            let mut gallery = ScreenshotGallery::Idle;
            let mut report = LayoutReport::default();
            for _ in 0..2 {
                report = LayoutReport::default();
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 700.0))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    draw_app(
                        ui,
                        &mut model,
                        &icons,
                        &mut gallery,
                        ThemeMode::Light,
                        Some(&mut report),
                    );
                });
                out.textures_delta.clear();
            }
            for card in &report.card_rects {
                assert!(card.left() >= -0.5 && card.right() <= width + 0.5);
            }
            tops.push(report.card_rects.first().map(|c| c.top()).unwrap());
        }
        assert!(
            tops[1] > tops[0] + 20.0,
            "the notice takes room above the list at width {width}: {tops:?}"
        );
    }
}

#[test]
fn a_long_error_wraps_and_its_dismiss_button_stays_in_a_narrow_window() {
    let ctx = egui::Context::default();
    fonts::install_fonts(&ctx);
    apply_theme(&ctx, ThemeMode::Light, true);
    let icons = IconAtlas::default();
    let mut model = AppModel::new(sample_snapshot(), Some(ThemeMode::Light));
    model.global_error = Some(
        "The catalog has a newer format than this version of Oxideshelf can read; get the new version from its release page.".into(),
    );
    let mut gallery = ScreenshotGallery::Idle;
    let mut shapes = Vec::new();
    for _ in 0..2 {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(480.0, 700.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            draw_app(ui, &mut model, &icons, &mut gallery, ThemeMode::Light, None);
        });
        out.textures_delta.clear();
        shapes = out.shapes;
    }
    let text_rect = |start: &str| {
        shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text().starts_with(start) => {
                    Some(text.visual_bounding_rect())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{start} is not drawn"))
    };
    let (message, dismiss) = (text_rect("The catalog has a newer"), text_rect("Dismiss"));
    assert!(dismiss.right() <= 480.0, "{dismiss:?}");
    assert!(message.right() <= dismiss.left(), "{message:?} {dismiss:?}");
}
