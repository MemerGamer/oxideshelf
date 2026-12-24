# The launcher

A small desktop app for Linux that shows the catalog and installs, updates, opens and removes the listed apps. Version 1 does that and nothing more.

## Budgets

Speed is the main feature. These are limits, checked before every release on the release build.

| What | Limit |
|---|---|
| Process start to first complete frame, files already in the disk cache | 150 ms |
| Reading and preparing the catalog | 5 ms |
| Filtering the list on a key press | 1 ms |
| Drawing a frame while scrolling or typing | 4 ms of CPU time |
| CPU use when nothing happens | 0 %, no repaint timer |
| Memory with the list open | 120 MB |
| Stripped executable | 11 MB |

How to stay inside them:

- The first frame never waits for the network, for a subprocess or for a lock. The app opens with the cached catalog, or with the snapshot built into the executable.
- Network, hashing, file work and subprocesses run on worker threads. The UI thread only draws and receives events.
- `oxideshelf --bench-startup` prints the time to the first complete frame and exits.
- To save space, file name patterns use `regex-lite`, the built-in catalog is stored compressed, and the release build leaves out the log messages of other crates, because the launcher has no logger. A test compares `regex-lite` with `regex` for every pattern in the catalog.

## Parts

| Crate | Job |
|---|---|
| `crates/catalog` | Catalog types and validation. No network. |
| `crates/core` (`oxideshelf-core`) | Catalog refresh, installed apps, downloads, checks, install, update, remove, open. No UI code. |
| `crates/app` (`oxideshelf`) | The window: egui with eframe and its `glow` renderer. No network or file work. |

Inside the core, `crates/core/src/platform/` holds everything that depends on the operating system, chosen with `cfg`: `linux.rs`, `macos.rs` and `windows.rs`. It covers the base folders, finding and opening apps, menu entries, opening a web page and the lock file. macOS has its own folders (`~/Library/Application Support/oxideshelf`, `~/Library/Caches/oxideshelf` and `~/Applications/Oxideshelf` for apps) and installs `.app` folders itself; see "Installing on macOS". Its code is in `crates/core/src/macos/` and `engine/macos.rs`, and reading `.zip` files safely is in `zipcheck.rs`, which does not depend on the system. Windows has `%LOCALAPPDATA%\Oxideshelf` and installs portable apps itself; see "Windows". Its code is in `platform/windows*` and `engine/windows.rs`, and it reads `.zip` files with the same `zipcheck.rs`. The catalog's `other_systems` facts (file name, address, size, SHA-256) are read from the live facts; an older catalog without them still loads.

The window talks to the core only through this interface:

```rust
/// Starts the workers. Returns at once. `wake` is called after each event, from any thread.
pub fn start(paths: Paths, wake: Box<dyn Fn() + Send + Sync>) -> Engine;

/// XDG base directories; the core adds `oxideshelf` below each directory.
pub struct Paths {
    pub data_dir: PathBuf, // $XDG_DATA_HOME
    pub cache_dir: PathBuf, // $XDG_CACHE_HOME
}

/// A validated catalog id.
pub struct AppId(pub String);

impl Engine {
    /// State known right now: the cached or built-in catalog and the installed apps.
    pub fn initial(&self) -> Snapshot;
    /// Never blocks.
    pub fn send(&self, command: Command);
    /// Events since the last call. Never blocks.
    pub fn poll(&self) -> Vec<Event>;
}

pub enum Command {
    Refresh,
    Install { app: AppId },
    Update { app: AppId },
    Cancel { app: AppId },
    Remove { app: AppId },
    Open { app: AppId },
    OpenUrl { url: String },
    /// Loads the pictures of one app. Answered with `Event::Screenshots`.
    LoadScreenshots { app: AppId },
}

pub enum Event {
    Catalog(Snapshot),
    Offline,
    State { app: AppId, state: AppState },
    Failed { app: Option<AppId>, message: String },
    /// PNG files, checked for size and SHA-256.
    Icons(Vec<(AppId, Arc<[u8]>)>),
    Screenshots { app: AppId, images: Vec<Screenshot> },
}

pub struct Screenshot {
    pub png: Arc<[u8]>,
    pub alt: String,
}

pub struct Snapshot {
    pub entries: Vec<Entry>,
    pub generated_at: String,
    /// The newest release of Oxideshelf, when the catalog names it.
    pub launcher: Option<LauncherRelease>,
}

pub struct Entry {
    pub app: oxideshelf_catalog::App,
    pub version: Option<String>,
    pub released: Option<String>,
    pub stars: Option<u64>,
    pub problems: Vec<String>,
    /// PNG, 96 x 96. Built in or cached, so it is there for the first frame.
    pub icon: Option<Arc<[u8]>>,
    pub offer: Offer,
    pub state: AppState,
}

/// What the launcher can do for this app on this computer.
pub enum Offer {
    /// The launcher installs it itself.
    Managed { version: String, size: u64 },
    /// The launcher shows commands or pages, and the person installs it.
    Manual { choices: Vec<ManualChoice> },
    /// No build for this processor.
    Unavailable,
}

pub struct ManualChoice {
    pub label: String,
    pub command: Option<String>,
    pub url: String,
}

pub enum AppState {
    NotInstalled,
    /// `found`: installed another way (a DEB, Arch or AUR package or a Flatpak). The launcher can open it, but does not change it.
    Installed { version: Option<String>, found: bool },
    UpdateAvailable { installed: String, available: String },
    Downloading { done: u64, total: u64 },
    Checking,
    Removing,
}
```

## Installing

Version 1 manages **AppImage** files for the person's own account. It never asks for root. Apps without an AppImage get a manual choice: the name of the AUR package, the Flatpak command or the release page. Arch packages and the AUR are only shown on a computer with pacman.

On Linux the launcher also finds apps that somebody installed another way. It only reads files: the lists of dpkg, the database of pacman and the folders of Flatpak. It looks for the package name or Flatpak id in the catalog. It does not find RPM packages, because their database is not made of plain files. It does not find tarballs or AppImages that somebody downloaded. An app without a package name in the catalog is not found either. The two MailCraft apps both name their DEB package `mailcraft`, so neither is found from a DEB file.

- App files: `$XDG_DATA_HOME/oxideshelf/apps/<id>/`, with the record of what was installed in `installed.json` beside them.
- Menu entries: `$XDG_DATA_HOME/applications/oxideshelf-<id>.desktop`, written by the launcher. When the catalog has a checked 96x96 icon for the app, it is saved in the app's folder and used as the menu icon; otherwise the launcher's own icon is used. The launcher does not unpack or run an app to get its icon. The category of the app in the catalog decides its group in the system menu.
- An update changes a menu entry only where the launcher's own values are still in it: the name, the start command and the icon. Lines that the person changed or added stay, and a deleted entry does not come back. An entry that a version up to 0.3.0 put under Utilities moves to the group of the app.
- Without FUSE, an app unpacks itself into `unpacked` in its own folder, which only the person can open. The app also keeps its temporary files there, because it gets this folder as `TMPDIR`. The launcher deletes the unpacked copies at its start and after an update, and temporary files after ten days. A removal deletes the folder. While the app runs, nothing in it is deleted; the next start of the launcher does it.
- At its start, the launcher renews the start command of a menu entry that an earlier version wrote. A command that the person changed stays.
- Cache: `$XDG_CACHE_HOME/oxideshelf/`.
- Linked folders: the menu and icon folders may be links, because they belong to the person. The launcher's own folders may not.
- An app can update its own AppImage. Before an update, the launcher compares the file with the record. When the file already is the catalog release, only the record changes. When the file was changed after the catalog release came out, it can be newer, so it stays and the window says so. When the release is newer than the file, the update goes on.
- The record is written just before the new file goes into place. After an interrupted install or update, the next start finishes it when the download was already checked and recorded; otherwise the version before it stays. An interrupted removal is undone, with its menu entry. A file that is in place is never replaced by one that was set aside, because the app can have updated itself in the meantime.
- A file of an app without a record is not replaced when it can be newer than the catalog release; the window names the file.
- With two launchers open, each reads the record again after a file operation and after a refresh.

### Installing on macOS

On a Mac the launcher installs `.app` folders from `.dmg` and `.zip` release files, for the person's own account and without administrator rights. This is in the unsigned test builds. An app that only has a `.tar.gz` file gets a link to its release page, where the project explains how to install it.

- Apps: `~/Applications/Oxideshelf/<Name>.app`. The record (`installed.json`), downloads and icons stay in `~/Library/Application Support/oxideshelf/`.
- File: the one made for this processor (Apple silicon or Intel) comes before a universal one. The processor is the one of the Mac, also when the Intel launcher runs on Apple silicon. Only `.dmg` and `.zip` are installed, and only with a SHA-256 from GitHub.
- Download, size, SHA-256, update rules, busy states and the record are the same code as on Linux.
- A `.zip` is checked from its list of entries before anything is written. The launcher refuses absolute paths, `..`, backslashes and colons in names, links that point outside the app, a link that is written through, encrypted or split archives, zip64, and entries that unpack to another size than they say or have a wrong CRC-32. At most 30,000 entries, 2 GiB unpacked and 1 GiB for one file.
- A `.dmg` is attached with `hdiutil attach -readonly -nobrowse -noverify -noautoopen`, with no input and a time limit of two minutes. A licence prompt therefore ends the install with a message; it never waits and the launcher never accepts a licence for the person. The one `.app` in it is copied with the same limits and link rules, and the image is detached again when the copy ends, also after an error.
- Programs (`hdiutil`, `open`, `spctl`) run with a list of arguments and never through a shell.
- `open` does not return while macOS asks whether to open a downloaded app. The launcher leaves it running and shows no error. When the signature inside an app does not match its files, macOS calls the app damaged and has no Open Anyway; the window says so.
- Every change is made in `.oxideshelf-stage-<id>`, a hidden folder next to the apps, so that each step is a rename on the same volume. The new app is unpacked there, checked (an `Info.plist`, a program in `Contents/MacOS`, only files, folders and links that stay inside the app) and marked. Then the previous version steps aside, the new one is renamed into place and the record is written. If any step fails, the previous version is put back. After a crash, the next start finishes or undoes the change from the record.
- Gatekeeper: the `.app` folder and every file and folder in it get the `com.apple.quarantine` mark before the app is put in place, as a browser's archive tool would give it. Links are not marked. The launcher never removes the mark and never changes its flags. It opens an app with `open`, so macOS checks it as usual. When the app has not been approved and `spctl --assess` (which does not run it) says that Gatekeeper refuses it, the window explains how to use **System Settings → Privacy & Security → Open Anyway**. macOS makes that decision, not the launcher.
- An app that is open is not updated or removed; the window asks to quit it first. macOS itself would allow it, and the open app would then miss its files. macOS runs a downloaded app from a read-only copy under a random name; the launcher finds the real folder of such a copy.
- Two apps can have the same `.app` name. The second one is not installed, and the window names the first one. A release that changes only the case of the name keeps the installed name, because most Macs see no difference.
- Removing deletes only the `.app` folder that the record names, and only if it is a real folder. Documents and settings of the app stay.

### Rules that must hold

1. The catalog comes from `https://memergamer.github.io/oxideshelf/catalog.json` only, at most 4 MB, with a supported `schema_version`, and every entry passes the same validation as in `crates/catalog`. A bad download never replaces a good cache. A catalog in a newer format, or one that cannot be read, is named as such, not as a network problem. A catalog that is older than the one in use is ignored. The launcher does not compare the dates in an entry with the clock of the computer. A catalog that cannot be saved is used until the launcher closes.
2. A download address must be `https://github.com/<repo of that entry>/releases/download/...`. Redirects may only go to `github.com` or `*.githubusercontent.com`, over HTTPS.
3. The file must match its SHA-256. It comes from the catalog. When the catalog has none for an AppImage, it comes from the checksum file of the same release, which the launcher reads before the download. That finds a damaged download, but not a release that somebody replaced together with its checksum file. Without a SHA-256 the app is not installed, and the window says why.
4. The file goes to a temporary name in the same folder, is checked, made executable, and only then renamed into place. An interrupted update leaves a working version, the old or the new one.
5. The size limit of a download is the size in the catalog.
6. Names used in paths come from the validated `id` only. Text from the catalog that goes into a `.desktop` file is escaped. Nothing is passed through a shell.
7. Removing deletes only files listed in `installed.json` under the launcher's own folder, plus the unpacked copy and temporary files there and its own menu entry. It keeps the app's documents and settings, and says so.
8. An update that has a different signature type or repository than the installed version is not installed; the window explains it.
9. Opening starts the app detached from the launcher, with a clean environment for AppImage variables. The browser gets one too. An app from a system package is opened from its menu entry with `gio launch`, and the window says when that fails or when the package has no menu entry. If FUSE is missing (no access to `/dev/fuse`, or no setuid `fusermount`), use `APPIMAGE_EXTRACT_AND_RUN=1`, also in the menu entry. When the app ends with an error in the first ten seconds, the window says so and shows the command to run in a terminal.
10. Pictures come only from `https://memergamer.github.io/oxideshelf/media/`, must match the SHA-256 in the catalog, and are at most 64 KB (icon) or 1 MB (screenshot), and at most 2000 pixels on a side.
11. Only one launcher changes files at a time (a lock file in the data folder).
12. The launcher never replaces its own files and never runs a package manager. See "Its own updates".

The window never calls an app safe. It says what was checked: "Matches the file published on GitHub".

## Its own updates

The launcher tells the person when a newer Oxideshelf is out. It does nothing more.

- The newest version comes with the catalog: the optional `launcher` object of `catalog.json` (see `docs/catalog-json.md`). There is no extra request. A catalog without the object means no news, so a new launcher works with an old catalog and an old launcher ignores the object.
- Versions are compared as semantic versions. A pre-release is only offered to a copy that is itself a pre-release. The same or an older version gives no notice.
- The notice is one small line above the list: the new version, how to get it, a "Release page" button and "Dismiss". The release page address is built from the version, never taken from the catalog.
- How to get it depends on how this copy was installed, found without starting any program: the `APPIMAGE` variable (AppImage), `/usr/bin/oxideshelf` with a dpkg record (`.deb`) or the `oxideshelf-bin` folder in pacman's database (AUR), or the folder layout of the release tarball. These are a few file checks, made once and only when a notice is about to be shown. When none fits, the text names both ways.
- "Dismiss" hides the notice for that version. The version is saved in `update-dismissed.txt`, beside the theme file. A newer version shows the notice again.

## The built-in catalog

The first start has no downloaded catalog yet, and may have no network. For that the program contains `crates/core/assets/catalog.json` and the icons in `icons.bin`, for all systems. The launcher uses the newer of the built-in and the downloaded catalog, and tries to download a new one at every start.

- `cargo run -p xtask -- snapshot` makes both files from `catalog/` and the current releases. It changes nothing when a listed release file, a version or an icon could not be read. The catalog is stored without spaces, one app on a line. `crates/core/build.rs` compresses it for the program.
- Every pull request tests that the built-in catalog has the facts for each file it lists, and that the launcher can install apps from it on Linux, macOS and Windows. These tests read only the file in the repository, so time and new releases of the listed apps do not change them.
- `cargo run -p xtask -- check-snapshot` is for a release. It also fails when the built-in catalog is older than 7 days or differs from `catalog/`. The **Release** workflow runs it for a tag and when it is started by hand.
- An entry can still be older than the project's newest release. The address in it names one version, and the SHA-256 must match as always, so the person gets that version, and then an update when the catalog is refreshed. When the project has removed the file, the window says to refresh the catalog.

## Making a release

1. Refresh the built-in catalog: `GITHUB_TOKEN=$(gh auth token) cargo run -p xtask -- snapshot`. GitHub refuses so many requests without a token.
2. Set the version in `crates/app/Cargo.toml` and `Cargo.lock`, and add the release to `data/io.github.memergamer.oxideshelf.metainfo.xml`. Open a pull request with both steps.
3. After the merge, start the **Release** and **Test Builds** workflows by hand on `main`. They check the built-in catalog, the size and the start of the program. A run by hand publishes nothing.
4. Push the tag `v<version>`. The **Release** workflow checks and builds again, and makes a draft release. Read it, then publish it.
5. Update `packaging/aur` to the new version.

## Look and feel

- One window, 1040 x 700 at first, usable from 480 px wide. The position and size are remembered.
- Left: categories plus Installed and Updates, with counts. Right: search on top, then the shelf of apps grouped by the Microsoft app they replace. In a narrow window the categories become a row above the list.
- A card: icon, name, what it replaces, one sentence, status, and **one** main button that fits the state (Install, Update, Open, How to install). Progress is drawn inside that button.
- Choosing a card opens the details beside the list, not in a dialog: status and reason, caveats, account need, licence, version and date, size, what is checked, links, remove.
- Typing anywhere starts a search. `Ctrl+F` search, `Esc` clears or closes, arrows move, `Enter` opens the details, `Ctrl+R` refreshes, `Ctrl+Q` quits.
- Calm colours: warm paper and dark slate as the two themes, one oxide accent. It follows the system theme. Status never relies on colour alone. Text contrast is at least 4.5:1.
- Motion only where it explains something, at most 120 ms, and none when the system asks for reduced motion.
- Every app shows its own icon from the catalog, or a letter tile until the icon is there and when there is none. No Microsoft logos.
- The details show the first screenshot large, with the others as small pictures below it. They load when the details open, and the space is reserved so nothing jumps.
- A "GitHub" button is always visible at the top of the details.
- Errors are one plain sentence saying what happened and what to do. No dialogs for things that can be undone; removing asks once.
- Screen readers: every control has a name (AccessKit stays on).

## Test builds for macOS and Windows

Unsigned test builds for Apple silicon (`aarch64-apple-darwin`), Intel Mac (`x86_64-apple-darwin`), and Windows (`x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`) are built by the **Test Builds** workflow in GitHub Actions. You can download them from the workflow run's artifacts while signed in to GitHub (kept for 14 days, with `SHA256SUMS`).

- These test builds are unsigned and not notarised. The macOS app has a seal without an identity (an ad-hoc signature), because macOS calls an app without one damaged.
- The workflow also runs when a pull request changes the app or the built-in catalog. It fails when the program is larger than the limit under "Budgets", or when it does not start in five seconds on the CI machine. The start is not measured on ARM64 Windows.
- On macOS, unzip the archive, open `Oxideshelf.app`, and when Gatekeeper blocks it, go to **System Settings → Privacy & Security → Open Anyway**.
- On Windows, unzip the archive, run `oxideshelf.exe`, and in Microsoft Defender SmartScreen choose **More info → Run anyway**.
- If the window cannot open on Windows, a message says why. The launcher needs OpenGL 2.0 or newer, which comes with the graphics driver.
- On macOS they install, open, update and remove `.app` folders from `.dmg` and `.zip` files as described above. On Windows they install, open, update and remove portable apps (see "Windows"). This has been tested in CI only, not yet on a real Windows PC.

## Windows

The launcher installs a portable `.zip` or a single `.exe` from the project's release, in the person's own folder, without administrator rights.

- **Files.** An app lives in `%LOCALAPPDATA%\Oxideshelf\apps\<id>\current`. The Start menu entry is a shortcut in `Start Menu\Programs\Oxideshelf`. It has the name of the app, followed by the id in brackets when the id is not just that name. No two apps can share a shortcut.
- **Which file.** The file for the processor of the computer (x64 or ARM64) that the catalog lists, or a file for any processor. On an ARM64 computer an x64 file is used when there is nothing else; Windows 11 runs it with its built-in emulation. A file with a SHA-256 in the catalog is needed; the launcher downloads and checks it the same way as on Linux and macOS. An app that only has an installer (`.msi`, `.msix`, a setup `.exe`) shows a link to it. The launcher never runs an installer.
- **Mark of the web.** Every file that the launcher unpacks gets the `Zone.Identifier` stream, as a browser would add it, and the launcher never removes it. SmartScreen checks the app when it starts, as for any download. An app is started through the shell for this reason.
- **Archives are not trusted.** The `.zip` is read with `zipcheck.rs`, the same code as on macOS, and then checked for what only Windows needs. Some Windows tools write `\` between folder names, which is read as `/`. An archive with an absolute path, a drive letter, `..`, a data stream, a reserved device name (`CON`, `NUL`, `COM1`, ...), a name that ends with a dot or a space, two names that differ only in case, a link, a password, or a wrong CRC-32 is refused as a whole, before a file is written. An archive may have at most 30 000 entries, and 2 GB when unpacked (1 GB for one file). Programs start with an argument list, never through `cmd` or a shell string.
- **Update and removal.** The new version is unpacked and checked in `.new` next to `current`, and then swapped in with two renames on the same volume. When the app is running, or a step fails, `current` is unchanged and the launcher says so. Only a folder with the launcher's own marker file is removed. After an interruption, the next start of the launcher repairs the folders from the installed-app record.
- **Files that an app makes in its own folder.** Many portable apps keep settings there, and some keep all their data there. `.oxideshelf-files` in `current` lists the files of the release. A file that is not on the list, or that was changed, belongs to the person. An update carries it over to the new version, except that a program of the new release is never replaced. When the app has updated itself, or was installed by a build without this list, a changed file of the release cannot be told from a setting. Then a file that the new release also has comes from the new release. A removal puts the person's files in `apps\<id>\kept`, and the next install of the app brings them back. To delete them, delete that folder. When a removal cannot save them, they stay in `apps\<id>\.removing`. Nothing deletes them there: the launcher names the folder and what to do, and does not install the app again until they are saved or moved away. A link inside `current` stops an update, with a message.

## Not in version 1

Accounts, telemetry, background service, tray icon, plugins, ratings, installing system packages, replacing its own files.
