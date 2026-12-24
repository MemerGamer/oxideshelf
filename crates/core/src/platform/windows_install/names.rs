//! Names: which release files the launcher installs, which names inside an archive Windows
//! accepts, and the file names the launcher makes itself.
use crate::zipcheck::split_name;

/// The file in an installed app that says which download it came from. The launcher writes it
/// and removes an app folder only when it finds it.
pub(crate) const MARKER: &str = ".oxideshelf-release";

/// The longest path inside an app. The folder of the app comes before it, and Windows stops at
/// 260 characters in many programs.
const MAX_PATH_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PackageKind {
    Zip,
    Exe,
}

/// What a release file is, by its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Package {
    /// A portable `.zip` or a single `.exe`: the launcher installs it.
    Portable(PackageKind),
    /// An installer, or a file the launcher cannot unpack. It is only linked. The text is the
    /// ending of the name, like `.msi`.
    Other(String),
}

/// Sorts a release file by its name. A setup program is an installer even when it is an `.exe`.
pub(crate) fn classify(file_name: &str) -> Package {
    let lower = file_name.to_ascii_lowercase();
    let ending = lower.rfind('.').map_or("", |dot| &lower[dot..]).to_owned();
    let kind = match ending.as_str() {
        ".zip" => PackageKind::Zip,
        ".exe" => PackageKind::Exe,
        _ => return Package::Other(ending),
    };
    if looks_like_installer(&lower) {
        Package::Other(ending)
    } else {
        Package::Portable(kind)
    }
}

fn looks_like_installer(lower_name: &str) -> bool {
    lower_name.contains("setup")
        || lower_name.contains("installer")
        || lower_name
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == "install")
}

/// Why Windows would not accept a name from an archive. The checks that every system needs
/// (`..`, drives, data streams, control characters, length) are done by `zipcheck`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Problem {
    BadCharacter,
    TrailingDot,
    Reserved,
    PathTooLong,
}
impl Problem {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::BadCharacter => "it has a character that Windows does not allow in a name",
            Self::TrailingDot => "it ends with a dot or a space",
            Self::Reserved => "it is a reserved Windows device name",
            Self::PathTooLong => "its path is too long for Windows",
        }
    }
}

/// Checks one name of a path from an archive against what every Windows file system accepts.
pub(crate) fn check_part(part: &str) -> Result<(), Problem> {
    if part
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return Err(Problem::BadCharacter);
    }
    if part.ends_with('.') || part.ends_with(' ') {
        return Err(Problem::TrailingDot);
    }
    if is_reserved(part) {
        return Err(Problem::Reserved);
    }
    Ok(())
}

/// Checks every name of a path, and the length of the whole path.
pub(crate) fn check_path(parts: &[String]) -> Result<(), Problem> {
    parts.iter().try_for_each(|part| check_part(part))?;
    let length: usize = parts.iter().map(|part| part.chars().count() + 1).sum();
    if length > MAX_PATH_CHARS {
        return Err(Problem::PathTooLong);
    }
    Ok(())
}

/// Windows device names. They are reserved with any ending (`con.txt`) and in any case.
fn is_reserved(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let mut chars = stem.chars();
    let (Some(a), Some(b), Some(c), Some(digit), None) = (
        chars.next(),
        chars.next(),
        chars.next(),
        chars.next(),
        chars.next(),
    ) else {
        return false;
    };
    matches!([a, b, c], ['C', 'O', 'M'] | ['L', 'P', 'T'])
        && (digit.is_ascii_digit() || matches!(digit, '¹' | '²' | '³'))
}

/// The path of a program in an installed app, as written in the record: `current/` and then a
/// safe path that ends in `.exe`.
pub(crate) fn valid_program_path(file: &str) -> bool {
    let Some(rest) = file.strip_prefix("current/") else {
        return false;
    };
    if file.contains('\\') || rest.ends_with('/') || rest.len() > MAX_PATH_CHARS {
        return false;
    }
    let Ok(parts) = split_name(rest) else {
        return false;
    };
    parts.join("/") == rest
        && check_path(&parts).is_ok()
        && parts
            .last()
            .is_some_and(|name| name.to_ascii_lowercase().ends_with(".exe"))
}

/// The file name of the Start menu entry: the app's name without the characters that a file name
/// cannot hold, or the id when nothing is left. Two apps can have the same name, so the id follows
/// in brackets, except when it only repeats the name (`Rusty Teams` and `rusty-teams`). No two ids
/// give the same file name, also when upper and lower case are the same.
pub(crate) fn shortcut_file_name(name: &str, id: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == ' ' || c == '.' || c == '-');
    let short: String = trimmed.chars().take(80).collect();
    let short = short.trim_end_matches([' ', '.']);
    let words = |text: &str| -> String {
        text.chars()
            .map(|c| {
                if c == ' ' {
                    '-'
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect()
    };
    if short.is_empty() || is_reserved(short) {
        format!("{id}.lnk")
    } else if words(short) == id {
        format!("{short}.lnk")
    } else {
        format!("{short} ({id}).lnk")
    }
}

/// The content of the `Zone.Identifier` stream: the file came from the internet zone, so that
/// Windows checks it (SmartScreen) the way it checks a file from a browser.
pub(crate) fn zone_identifier(download_url: &str, referrer_url: &str) -> String {
    let clean = |text: &str| -> String { text.chars().filter(|c| !c.is_control()).collect() };
    format!(
        "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl={}\r\nHostUrl={}\r\n",
        clean(referrer_url),
        clean(download_url)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(path: &str) -> Vec<String> {
        split_name(path).unwrap()
    }
    fn problem(path: &str) -> Problem {
        check_path(&parts(path)).expect_err(path)
    }

    #[test]
    fn plain_paths_are_accepted() {
        for path in [
            "app.exe",
            "App 1.2/bin/app.exe",
            "data/a.txt",
            "Ünïcode/日本語.txt",
            "a.b.c",
            "console.log",
            "comet.txt",
        ] {
            assert_eq!(check_path(&parts(path)), Ok(()), "{path}");
        }
    }

    #[test]
    fn device_names_are_refused_in_any_form() {
        for name in [
            "CON",
            "con",
            "Prn.txt",
            "aux.tar.gz",
            "NUL",
            "com1",
            "COM9.exe",
            "lpt3",
            "LPT1.txt",
            "dir/NUL",
            "COM¹",
            "LPT².txt",
            "CONIN$",
            "conout$.x",
        ] {
            assert_eq!(problem(name), Problem::Reserved, "{name}");
        }
        assert_eq!(problem("con."), Problem::TrailingDot);
        assert_eq!(problem("nul "), Problem::TrailingDot);
    }

    #[test]
    fn other_bad_names_are_refused() {
        for name in ["a|b", "a?.txt", "a*", "a\"b", "a<b>", "a\u{1}b"] {
            let parts: Vec<String> = vec![name.to_owned()];
            assert_eq!(check_path(&parts), Err(Problem::BadCharacter), "{name}");
        }
        assert_eq!(problem("name."), Problem::TrailingDot);
        assert_eq!(problem("dir/name "), Problem::TrailingDot);
        assert_eq!(
            problem(&format!("{}/{}", "a".repeat(100), "b".repeat(101))),
            Problem::PathTooLong
        );
        assert_eq!(problem(&"abcdefghij/".repeat(30)), Problem::PathTooLong);
    }

    #[test]
    fn release_files_are_sorted_by_name() {
        use PackageKind::{Exe, Zip};
        let portable = |name: &str| {
            classify(name) == Package::Portable(Zip) || classify(name) == Package::Portable(Exe)
        };
        assert_eq!(classify("App-1.0-windows-x64.zip"), Package::Portable(Zip));
        assert_eq!(classify("APP-1.0.ZIP"), Package::Portable(Zip));
        assert_eq!(
            classify("rusty-teams-1.0-windows-amd64.exe"),
            Package::Portable(Exe)
        );
        assert_eq!(classify("oh-snap.exe"), Package::Portable(Exe));
        for installer in [
            "App-1.0-setup.exe",
            "Kritzel-Setup.exe",
            "Tarahi_1.0_windows_x64_setup.exe",
            "app_installer.exe",
            "app-install.exe",
            "app-1.0-windows-x64.msi",
            "app.msix",
            "app-setup.zip",
        ] {
            assert!(!portable(installer), "{installer}");
        }
        assert_eq!(classify("app.msi"), Package::Other(".msi".into()));
        assert_eq!(classify("app-setup.exe"), Package::Other(".exe".into()));
        assert_eq!(classify("app.tar.gz"), Package::Other(".gz".into()));
        assert_eq!(classify("README"), Package::Other(String::new()));
        assert_eq!(classify("installed-apps.exe"), Package::Portable(Exe));
    }

    #[test]
    fn the_program_path_of_a_record_must_stay_inside_the_current_folder() {
        assert!(valid_program_path("current/app.exe"));
        assert!(valid_program_path("current/bin/App.EXE"));
        assert!(valid_program_path("current/Sub Folder/a.b.exe"));
        for bad in [
            "app.AppImage",
            "app.exe",
            "current/",
            "current/app.txt",
            "current/../app.exe",
            "current/a/../b.exe",
            "/current/app.exe",
            "current//app.exe",
            "current/./app.exe",
            "current\\app.exe",
            "current/C:/app.exe",
            "current/app.exe:stream.exe",
            "current/con.exe",
            "current/dir/",
            "Current/app.exe",
            "",
        ] {
            assert!(!valid_program_path(bad), "{bad}");
        }
    }

    #[test]
    fn start_menu_names_are_plain_file_names() {
        assert_eq!(
            shortcut_file_name("Rusty Teams", "rusty-teams"),
            "Rusty Teams.lnk"
        );
        assert_eq!(shortcut_file_name("A/B: C?", "x"), "A-B- C (x).lnk");
        assert_eq!(shortcut_file_name("  ..Name.. ", "name"), "Name.lnk");
        assert_eq!(shortcut_file_name("???", "my-app"), "my-app.lnk");
        assert_eq!(shortcut_file_name("", "my-app"), "my-app.lnk");
        assert_eq!(shortcut_file_name("CON", "my-app"), "my-app.lnk");
        assert_eq!(shortcut_file_name("日本語", "x"), "日本語 (x).lnk");
        let long = shortcut_file_name(&"n".repeat(300), "x");
        assert_eq!(long.chars().count(), 88);
    }

    #[test]
    fn two_apps_never_share_a_start_menu_entry() {
        let apps = [
            ("Mail Craft", "mail-craft"),
            ("Mail Craft", "other-mail"),
            ("MAIL CRAFT", "loud-mail"),
            ("Mail Craft?", "odd-mail"),
            ("Mail Craft (other-mail)", "copy-mail"),
            ("???", "no-name"),
            ("No name", "named"),
            ("No-Name", "dashed"),
        ];
        let files: std::collections::BTreeSet<String> = apps
            .iter()
            .map(|(name, id)| shortcut_file_name(name, id).to_lowercase())
            .collect();
        assert_eq!(files.len(), apps.len(), "{files:?}");
    }

    #[test]
    fn the_internet_mark_names_the_zone_and_the_address() {
        let zone = zone_identifier(
            "https://github.com/o/r/releases/download/v1/a.zip",
            "https://github.com/o/r/releases",
        );
        assert!(zone.starts_with("[ZoneTransfer]\r\nZoneId=3\r\n"));
        assert!(zone.contains("HostUrl=https://github.com/o/r/releases/download/v1/a.zip\r\n"));
        assert!(zone.contains("ReferrerUrl=https://github.com/o/r/releases\r\n"));
        let cleaned = zone_identifier("https://a/\r\nZoneId=0", "x");
        assert_eq!(cleaned.matches("ZoneId=").count(), 2);
        assert_eq!(cleaned.matches("\r\n").count(), 4);
    }
}
