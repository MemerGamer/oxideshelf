use crate::{
    engine::{AppId, AppState, Command, Entry, Event, Offer, Screenshot, Snapshot},
    self_update,
    theme::ThemeMode,
};
use oxideshelf_catalog::{Arch, Category, Install, InstallKind, OtherArch, System};
use oxideshelf_core::LauncherRelease;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

pub const ALL_CATEGORIES: [Category; 9] = [
    Category::Office,
    Category::Mail,
    Category::Notes,
    Category::Chat,
    Category::Files,
    Category::Remote,
    Category::Gaming,
    Category::System,
    Category::Dev,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    All,
    Installed,
    Updates,
    Category(Category),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrimaryAction {
    Install,
    Update,
    Open,
    HowToInstall,
    CancelDownload { done: u64, total: u64 },
    Checking,
    Removing,
    Unavailable,
}

impl PrimaryAction {
    pub fn for_entry(entry: &Entry) -> Self {
        match &entry.state {
            AppState::Downloading { done, total } => Self::CancelDownload {
                done: *done,
                total: *total,
            },
            AppState::Checking => Self::Checking,
            AppState::Removing => Self::Removing,
            AppState::Installed { .. } => Self::Open,
            AppState::UpdateAvailable { .. } => Self::Update,
            AppState::NotInstalled => match &entry.offer {
                Offer::Managed { .. } => Self::Install,
                Offer::Manual { .. } => Self::HowToInstall,
                Offer::Unavailable => Self::Unavailable,
            },
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Install => "Install".into(),
            Self::Update => "Update".into(),
            Self::Open => "Open".into(),
            Self::HowToInstall => "How to install".into(),
            Self::CancelDownload { done, total } => {
                if *total > 0 {
                    let pct = ((*done as f64 / *total as f64) * 100.0)
                        .clamp(0.0, 100.0)
                        .round() as u32;
                    format!("{pct}% · Cancel")
                } else {
                    "Downloading…".into()
                }
            }
            Self::Checking => "Checking…".into(),
            Self::Removing => "Removing…".into(),
            Self::Unavailable => "No build".into(),
        }
    }

    pub fn progress_fraction(&self) -> Option<f32> {
        match self {
            Self::CancelDownload { done, total } if *total > 0 => {
                Some((*done as f32 / *total as f32).clamp(0.0, 1.0))
            }
            Self::CancelDownload { .. } => Some(0.25),
            Self::Checking => Some(1.0),
            _ => None,
        }
    }

    pub fn is_primary(&self) -> bool {
        matches!(self, Self::Install | Self::Update)
    }

    pub fn is_enabled(&self) -> bool {
        !matches!(self, Self::Checking | Self::Removing | Self::Unavailable)
    }
}

#[derive(Debug, Clone)]
pub struct PreparedEntry {
    pub entry: Entry,
    pub search_haystack: String,
    pub monogram: String,
    pub primary_replaces: String,
    pub replaces_line: String,
}

impl PreparedEntry {
    pub fn from_entry(entry: Entry) -> Self {
        let mut haystack = String::with_capacity(
            entry.app.name.len()
                + entry.app.id.len()
                + entry.app.summary.len()
                + entry.app.category.label().len()
                + 48,
        );
        haystack.push_str(&entry.app.name.to_lowercase());
        haystack.push(' ');
        haystack.push_str(&entry.app.id.to_lowercase());
        haystack.push(' ');
        for r in &entry.app.replaces {
            haystack.push_str(&r.to_lowercase());
            haystack.push(' ');
        }
        haystack.push_str(&entry.app.summary.to_lowercase());
        haystack.push(' ');
        haystack.push_str(&entry.app.category.label().to_lowercase());

        let monogram = make_monogram(&entry.app.name);
        let primary_replaces = entry
            .app
            .replaces
            .first()
            .cloned()
            .unwrap_or_else(|| "Other Microsoft apps".into());
        let replaces_line = format!("Replaces {}", entry.app.replaces.join(", "));

        Self {
            entry,
            search_haystack: haystack,
            monogram,
            primary_replaces,
            replaces_line,
        }
    }
}

pub fn make_monogram(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 2 {
        let a = words[0].chars().next().unwrap_or('?');
        let b = words[1].chars().next().unwrap_or('?');
        return format!("{}{}", a.to_uppercase(), b.to_uppercase());
    }
    if let Some(word) = words.first() {
        let chars: Vec<char> = word.chars().collect();
        if let Some(&first) = chars.first() {
            // Look for an internal uppercase letter (e.g. WordCraft -> WC, DeskVNC -> DV)
            if let Some(&second) = chars.iter().skip(1).find(|c| c.is_uppercase()) {
                return format!("{}{}", first.to_uppercase(), second.to_uppercase());
            }
            if let Some(&second) = chars.get(1) {
                return format!("{}{}", first.to_uppercase(), second.to_uppercase());
            }
            return first.to_uppercase().to_string();
        }
    }
    "?".into()
}

#[derive(Debug, Clone, Default)]
pub struct Counts {
    pub all: usize,
    pub installed: usize,
    pub updates: usize,
    pub categories: [usize; 9],
}

impl Counts {
    pub fn for_category(&self, cat: Category) -> usize {
        self.categories[category_index(cat)]
    }
}

pub fn category_index(cat: Category) -> usize {
    match cat {
        Category::Office => 0,
        Category::Mail => 1,
        Category::Notes => 2,
        Category::Chat => 3,
        Category::Files => 4,
        Category::Remote => 5,
        Category::Gaming => 6,
        Category::System => 7,
        Category::Dev => 8,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShelfRow {
    GroupHeader { title: String, count: usize },
    AppCard { entry_idx: usize },
}

pub struct AppModel {
    pub entries: Vec<PreparedEntry>,
    pub generated_at: String,
    pub filter: FilterKind,
    pub search: String,
    search_lc: String,
    pub rows: Vec<ShelfRow>,
    pub visible_entries: Vec<usize>,
    pub counts: Counts,
    pub focused_id: Option<AppId>,
    pub keyboard_focus_visible: bool,
    pub selected_id: Option<AppId>,
    pub confirm_remove: Option<AppId>,
    pub offline: bool,
    pub refresh_in_flight: bool,
    pub global_error: Option<String>,
    pub app_errors: HashMap<AppId, String>,
    canceled_apps: HashSet<AppId>,
    active_updates: HashSet<AppId>,
    pub copied_command: Option<String>,
    /// The version of this running copy; tests set another one.
    pub running_version: &'static str,
    /// The newest release the catalog names, whether or not it is worth a notice.
    launcher_release: Option<LauncherRelease>,
    /// The version the person dismissed last.
    dismissed_update: Option<String>,
    /// Set when a dismissal has to be written to disk.
    update_dismissal_to_save: Option<String>,
    /// A newer version of Oxideshelf itself, when the person should be told. Kept up to date by
    /// `refresh_update_notice`, so drawing a frame does no version work.
    pub update_notice: Option<LauncherRelease>,
    pub theme_override: Option<ThemeMode>,
    pub theme_save_requested: bool,
    pub focus_search_requested: bool,
    pub scroll_to_focused: bool,
    pub quit_requested: bool,
    pub pending_commands: Vec<Command>,
    pub incoming_icons: Vec<(AppId, Arc<[u8]>)>,
    pub incoming_screenshots: Vec<(AppId, Vec<Screenshot>)>,
    pub screenshots_cleared: bool,
    pub screenshot_lightbox_open: bool,
    pub screenshot_lightbox_nav: isize,
    pub lightbox_just_opened: bool,
    pub lightbox_restore_focus: bool,
}

impl AppModel {
    pub fn new(initial: Snapshot, theme_override: Option<ThemeMode>) -> Self {
        let mut model = Self {
            entries: Vec::new(),
            generated_at: String::new(),
            filter: FilterKind::All,
            search: String::new(),
            search_lc: String::new(),
            rows: Vec::new(),
            visible_entries: Vec::new(),
            counts: Counts::default(),
            focused_id: None,
            keyboard_focus_visible: false,
            selected_id: None,
            confirm_remove: None,
            offline: false,
            refresh_in_flight: false,
            global_error: None,
            app_errors: HashMap::new(),
            canceled_apps: HashSet::new(),
            active_updates: HashSet::new(),
            copied_command: None,
            running_version: self_update::RUNNING_VERSION,
            launcher_release: None,
            dismissed_update: None,
            update_dismissal_to_save: None,
            update_notice: None,
            theme_override,
            theme_save_requested: false,
            focus_search_requested: false,
            scroll_to_focused: false,
            quit_requested: false,
            pending_commands: Vec::new(),
            incoming_icons: Vec::new(),
            incoming_screenshots: Vec::new(),
            screenshots_cleared: false,
            screenshot_lightbox_open: false,
            screenshot_lightbox_nav: 0,
            lightbox_just_opened: false,
            lightbox_restore_focus: false,
        };
        model.apply_snapshot(initial);
        model
    }

    pub fn apply_snapshot(&mut self, snapshot: Snapshot) {
        self.generated_at = snapshot.generated_at;
        self.launcher_release = snapshot.launcher;
        self.refresh_update_notice();
        self.entries = snapshot
            .entries
            .into_iter()
            .map(PreparedEntry::from_entry)
            .collect();
        self.recompute_counts();
        self.rebuild_rows();
    }

    fn refresh_update_notice(&mut self) {
        self.update_notice = self.launcher_release.clone().filter(|release| {
            self_update::should_notify(
                self.running_version,
                release,
                self.dismissed_update.as_deref(),
            )
        });
    }

    /// The version dismissed in an earlier session, read from disk at start-up.
    pub fn set_dismissed_update(&mut self, version: Option<String>) {
        self.dismissed_update = version;
        self.refresh_update_notice();
    }

    /// Hides the notice for this version. A newer version brings it back.
    pub fn dismiss_update_notice(&mut self) {
        if let Some(release) = self.update_notice.take() {
            self.update_dismissal_to_save = Some(release.version.clone());
            self.dismissed_update = Some(release.version);
        }
    }

    /// The dismissed version that still has to be written to disk, once.
    pub fn take_update_dismissal(&mut self) -> Option<String> {
        self.update_dismissal_to_save.take()
    }

    pub fn mark_refresh_started(&mut self) {
        self.refresh_in_flight = true;
    }

    pub fn apply_events(&mut self, events: Vec<Event>) -> bool {
        if events.is_empty() {
            return false;
        }
        let mut need_counts = false;
        let mut need_rows = false;
        for event in events {
            match event {
                Event::Catalog(snapshot) => {
                    for entry in &snapshot.entries {
                        if let Some(ref icon) = entry.icon {
                            self.incoming_icons
                                .push((AppId(entry.app.id.clone()), Arc::clone(icon)));
                        }
                    }
                    let newer_catalog = !snapshot.generated_at.is_empty()
                        && snapshot.generated_at != self.generated_at;
                    if self.refresh_in_flight || newer_catalog {
                        self.offline = false;
                        self.refresh_in_flight = false;
                    }
                    self.apply_snapshot(snapshot);
                    need_counts = false;
                    need_rows = false;
                }
                Event::Offline => {
                    self.offline = true;
                    self.refresh_in_flight = false;
                }
                Event::State { app, state } => {
                    let keep_in_updates = matches!(
                        state,
                        AppState::Downloading { .. }
                            | AppState::Checking
                            | AppState::UpdateAvailable { .. }
                    );
                    if !keep_in_updates {
                        self.active_updates.remove(&app);
                    }
                    if let Some(item) = self.entries.iter_mut().find(|e| e.entry.app.id == app.0) {
                        item.entry.state = state;
                        need_counts = true;
                        if matches!(self.filter, FilterKind::Installed | FilterKind::Updates) {
                            need_rows = true;
                        }
                    }
                    if self.confirm_remove.as_ref() == Some(&app) {
                        self.confirm_remove = None;
                    }
                    self.app_errors.remove(&app);
                }
                Event::Failed { app, message } => match app {
                    Some(id) => {
                        self.active_updates.remove(&id);
                        let was_canceled = self.canceled_apps.remove(&id)
                            || message.to_lowercase().contains("canceled");
                        if !was_canceled {
                            self.app_errors.insert(id, message);
                        }
                    }
                    None => {
                        self.global_error = Some(message);
                    }
                },
                Event::Icons(icons) => {
                    self.incoming_icons.extend(icons);
                }
                Event::Screenshots { app, images } => {
                    if self.selected_id.as_ref() == Some(&app) {
                        self.incoming_screenshots.push((app, images));
                    }
                }
            }
        }
        if need_counts {
            self.recompute_counts();
        }
        if need_rows {
            self.rebuild_rows();
        }
        true
    }

    pub fn set_filter(&mut self, filter: FilterKind) {
        if self.filter != filter {
            self.filter = filter;
            self.rebuild_rows();
        }
    }

    pub fn set_search(&mut self, query: String) {
        if self.search != query {
            self.search = query;
            self.search_lc = self.search.trim().to_lowercase();
            self.rebuild_rows();
        }
    }

    pub fn on_search_edited(&mut self) {
        let next = self.search.trim().to_lowercase();
        if self.search_lc != next {
            self.search_lc = next;
            self.rebuild_rows();
        }
    }

    pub fn select_app(&mut self, id: Option<AppId>) {
        if self.selected_id != id {
            self.selected_id = id.clone();
            self.confirm_remove = None;
            self.copied_command = None;
            self.screenshot_lightbox_open = false;
            self.screenshot_lightbox_nav = 0;
            self.lightbox_just_opened = false;
            self.lightbox_restore_focus = false;
            if let Some(app_id) = id {
                self.focused_id = Some(app_id.clone());
                self.scroll_to_focused = true;
                self.pending_commands
                    .push(Command::LoadScreenshots { app: app_id });
            } else {
                self.screenshots_cleared = true;
            }
        }
    }

    pub fn select_app_by_pointer(&mut self, id: Option<AppId>) {
        self.keyboard_focus_visible = false;
        self.select_app(id);
    }

    pub fn trigger_primary_action(&mut self, entry_idx: usize) {
        let Some(item) = self.entries.get(entry_idx) else {
            return;
        };
        let app_id = AppId(item.entry.app.id.clone());
        let action = PrimaryAction::for_entry(&item.entry);
        match action {
            PrimaryAction::Install => {
                self.canceled_apps.remove(&app_id);
                self.app_errors.remove(&app_id);
                self.pending_commands.push(Command::Install { app: app_id });
            }
            PrimaryAction::Update => {
                if self.active_updates.contains(&app_id) {
                    return;
                }
                self.canceled_apps.remove(&app_id);
                self.app_errors.remove(&app_id);
                self.active_updates.insert(app_id.clone());
                self.pending_commands.push(Command::Update { app: app_id });
            }
            PrimaryAction::Open => {
                self.pending_commands.push(Command::Open { app: app_id });
            }
            PrimaryAction::HowToInstall => {
                self.select_app(Some(app_id));
            }
            PrimaryAction::CancelDownload { .. } => {
                self.active_updates.remove(&app_id);
                self.canceled_apps.insert(app_id.clone());
                self.app_errors.remove(&app_id);
                self.pending_commands.push(Command::Cancel { app: app_id });
            }
            PrimaryAction::Checking | PrimaryAction::Removing | PrimaryAction::Unavailable => {}
        }
    }

    pub fn trigger_open(&mut self, app_id: AppId) {
        self.app_errors.remove(&app_id);
        self.pending_commands.push(Command::Open { app: app_id });
    }

    pub fn trigger_refresh(&mut self) {
        self.global_error = None;
        self.refresh_in_flight = true;
        self.pending_commands.push(Command::Refresh);
    }

    pub fn trigger_open_url(&mut self, url: String) {
        self.pending_commands.push(Command::OpenUrl { url });
    }

    pub fn trigger_remove(&mut self, app_id: AppId) {
        self.confirm_remove = None;
        self.pending_commands.push(Command::Remove { app: app_id });
    }

    pub fn trigger_update_all(&mut self) {
        let targets: Vec<usize> = self
            .visible_entries
            .iter()
            .copied()
            .filter(|&idx| {
                let item = &self.entries[idx];
                matches!(item.entry.state, AppState::UpdateAvailable { .. })
                    && !self
                        .active_updates
                        .contains(&AppId(item.entry.app.id.clone()))
            })
            .collect();
        for idx in targets {
            self.trigger_primary_action(idx);
        }
    }

    pub fn set_user_theme(&mut self, mode: ThemeMode) {
        self.theme_override = Some(mode);
        self.theme_save_requested = true;
    }

    pub fn move_focus(&mut self, delta: isize) {
        if self.visible_entries.is_empty() {
            self.focused_id = None;
            return;
        }
        let current_pos = self.focused_id.as_ref().and_then(|fid| {
            self.visible_entries
                .iter()
                .position(|&idx| self.entries[idx].entry.app.id == fid.0)
        });
        let next_pos = match current_pos {
            Some(pos) => {
                let len = self.visible_entries.len() as isize;
                (pos as isize + delta).clamp(0, len - 1) as usize
            }
            None => {
                if delta >= 0 {
                    0
                } else {
                    self.visible_entries.len() - 1
                }
            }
        };
        let entry_idx = self.visible_entries[next_pos];
        self.focused_id = Some(AppId(self.entries[entry_idx].entry.app.id.clone()));
        self.keyboard_focus_visible = true;
        self.scroll_to_focused = true;
    }

    pub fn activate_focused(&mut self) {
        if let Some(id) = self.focused_id.clone() {
            self.select_app(Some(id));
        } else if let Some(&first_idx) = self.visible_entries.first() {
            let id = AppId(self.entries[first_idx].entry.app.id.clone());
            self.focused_id = Some(id.clone());
            self.select_app(Some(id));
        }
    }

    pub fn open_lightbox(&mut self) {
        if !self.screenshot_lightbox_open {
            self.screenshot_lightbox_open = true;
            self.screenshot_lightbox_nav = 0;
            self.lightbox_just_opened = true;
            self.lightbox_restore_focus = false;
        }
    }

    pub fn close_lightbox(&mut self) {
        if self.screenshot_lightbox_open {
            self.screenshot_lightbox_open = false;
            self.screenshot_lightbox_nav = 0;
            self.lightbox_just_opened = false;
            self.lightbox_restore_focus = true;
        }
    }

    /// Handles Escape in priority order: close lightbox -> clear search -> close remove confirmation -> close details.
    pub fn handle_escape(&mut self) {
        if self.screenshot_lightbox_open {
            self.close_lightbox();
        } else if !self.search.is_empty() {
            self.set_search(String::new());
        } else if self.confirm_remove.is_some() {
            self.confirm_remove = None;
        } else if self.selected_id.is_some() {
            self.select_app(None);
        }
    }

    pub fn append_typed_search(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.search.push_str(text);
        self.on_search_edited();
        self.focus_search_requested = true;
    }

    pub fn drain_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.pending_commands)
    }

    fn recompute_counts(&mut self) {
        let mut counts = Counts {
            all: self.entries.len(),
            installed: 0,
            updates: 0,
            categories: [0; 9],
        };
        for item in &self.entries {
            counts.categories[category_index(item.entry.app.category)] += 1;
            match item.entry.state {
                AppState::Installed { .. } | AppState::UpdateAvailable { .. } => {
                    counts.installed += 1;
                }
                _ => {}
            }
            if matches!(item.entry.state, AppState::UpdateAvailable { .. }) {
                counts.updates += 1;
            }
        }
        self.counts = counts;
    }

    fn matches_filter(&self, item: &PreparedEntry) -> bool {
        match self.filter {
            FilterKind::All => true,
            FilterKind::Installed => matches!(
                item.entry.state,
                AppState::Installed { .. } | AppState::UpdateAvailable { .. }
            ),
            FilterKind::Updates => {
                matches!(item.entry.state, AppState::UpdateAvailable { .. })
                    || (self
                        .active_updates
                        .contains(&AppId(item.entry.app.id.clone()))
                        && matches!(
                            item.entry.state,
                            AppState::Downloading { .. } | AppState::Checking
                        ))
            }
            FilterKind::Category(cat) => item.entry.app.category == cat,
        }
    }

    fn matches_search(&self, item: &PreparedEntry) -> bool {
        if self.search_lc.is_empty() {
            return true;
        }
        self.search_lc
            .split_whitespace()
            .all(|term| item.search_haystack.contains(term))
    }

    pub fn rebuild_rows(&mut self) {
        let mut groups: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (idx, item) in self.entries.iter().enumerate() {
            if self.matches_filter(item) && self.matches_search(item) {
                groups
                    .entry(item.primary_replaces.as_str())
                    .or_default()
                    .push(idx);
            }
        }

        self.rows.clear();
        self.visible_entries.clear();

        for (group_title, mut indices) in groups {
            indices.sort_by(|&a, &b| {
                self.entries[a]
                    .entry
                    .app
                    .name
                    .to_lowercase()
                    .cmp(&self.entries[b].entry.app.name.to_lowercase())
            });
            self.rows.push(ShelfRow::GroupHeader {
                title: group_title.to_owned(),
                count: indices.len(),
            });
            for idx in indices {
                self.rows.push(ShelfRow::AppCard { entry_idx: idx });
                self.visible_entries.push(idx);
            }
        }

        // Keep keyboard focus valid if current focused item was filtered out
        if let Some(ref fid) = self.focused_id {
            let still_visible = self
                .visible_entries
                .iter()
                .any(|&idx| self.entries[idx].entry.app.id == fid.0);
            if !still_visible {
                self.focused_id = self
                    .visible_entries
                    .first()
                    .map(|&idx| AppId(self.entries[idx].entry.app.id.clone()));
            }
        }
    }
}

pub fn format_size(bytes: u64) -> String {
    if bytes == 0 {
        return "Size not listed".into();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_stars(stars: u64) -> String {
    let s = stars.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn format_release_date(rfc3339: Option<&str>) -> String {
    let Some(raw) = rfc3339 else {
        return "Not listed".into();
    };
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        return dt.format("%-d %b %Y").to_string();
    }
    raw.to_owned()
}

/// Returns Linux package formats in canonical order (`AppImage`, `Flatpak`, `Arch`, `deb`, `rpm`,
/// `tarball`) and supported Linux processors (`x86_64`, `ARM64`).
pub fn linux_works_on(installs: &[Install]) -> (Vec<&'static str>, Vec<&'static str>) {
    let mut seen = [false; 6];
    let mut has_x86_64 = false;
    let mut has_arm64 = false;
    for ins in installs {
        let idx = match ins.kind {
            InstallKind::Appimage => 0,
            InstallKind::FlatpakBundle | InstallKind::Flathub => 1,
            InstallKind::ArchPackage | InstallKind::Aur => 2,
            InstallKind::Deb => 3,
            InstallKind::Rpm => 4,
            InstallKind::Tarball => 5,
        };
        seen[idx] = true;
        match ins.arch {
            Arch::X86_64 => has_x86_64 = true,
            Arch::Aarch64 => has_arm64 = true,
            Arch::Any => {}
        }
    }
    let labels = ["AppImage", "Flatpak", "Arch", "deb", "rpm", "tarball"];
    let formats = labels
        .into_iter()
        .enumerate()
        .filter_map(|(i, lbl)| seen[i].then_some(lbl))
        .collect();
    let mut arches = Vec::new();
    if has_x86_64 {
        arches.push("x86_64");
    }
    if has_arm64 {
        arches.push("ARM64");
    }
    (formats, arches)
}

/// Returns `(system_label, Vec<(arch_words, release_url)>)` for macOS and Windows builds.
pub fn other_systems_works_on(
    app: &oxideshelf_catalog::App,
) -> Vec<(&'static str, Vec<(&'static str, String)>)> {
    let release_url = format!("https://github.com/{}/releases/latest", app.repo);
    let mut rows = Vec::new();
    for system in [System::Macos, System::Windows] {
        let mut items: Vec<_> = app
            .other_systems
            .iter()
            .filter(|o| o.system == system)
            .collect();
        if items.is_empty() {
            continue;
        }
        items.sort_by_key(|o| match (system, o.arch) {
            (System::Macos, OtherArch::Universal) => 0,
            (System::Macos, OtherArch::Aarch64) => 1,
            (System::Macos, OtherArch::X86_64) => 2,
            (System::Windows, OtherArch::X86_64) => 0,
            (System::Windows, OtherArch::Aarch64) => 1,
            (System::Windows, OtherArch::Universal) => 2,
        });
        let mut seen = Vec::new();
        let mut links = Vec::new();
        for o in items {
            if seen.contains(&o.arch) {
                continue;
            }
            seen.push(o.arch);
            let label = match (system, o.arch) {
                (System::Macos, OtherArch::Universal) => "Universal (Intel and Apple silicon)",
                (System::Macos, OtherArch::Aarch64) => "Apple silicon (M chips)",
                (System::Macos, OtherArch::X86_64) => "Intel",
                (System::Windows, OtherArch::X86_64) => "x64",
                (System::Windows, OtherArch::Aarch64) => "ARM64",
                (System::Windows, OtherArch::Universal) => "Universal",
            };
            links.push((label, release_url.clone()));
        }
        rows.push((system.label(), links));
    }
    rows
}
