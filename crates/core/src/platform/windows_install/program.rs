//! Which program to start in an unpacked archive.

/// Names that belong to an app but are not the app: removers, updaters, crash reporters.
fn is_helper(stem: &str) -> bool {
    let stem = stem.to_ascii_lowercase();
    [
        "unins",
        "uninstall",
        "setup",
        "install",
        "update",
        "crash",
        "vc_redist",
        "vcredist",
    ]
    .iter()
    .any(|word| stem.starts_with(word))
        || stem.contains("installer")
        || stem.contains("updater")
}

fn simple(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// A command-line twin of the app, like `sample-cli.exe` beside `sample.exe`.
fn is_command_line(stem: &str) -> bool {
    let stem = stem.to_ascii_lowercase();
    stem.ends_with("-cli") || stem.ends_with("_cli")
}

/// The file name and the name without `.exe` of a path, when it is a program.
fn program_names(file: &str) -> Option<(&str, &str)> {
    let leaf = file.rsplit('/').next()?;
    let dot = leaf.len().checked_sub(4)?;
    (leaf.is_char_boundary(dot) && leaf[dot..].eq_ignore_ascii_case(".exe"))
        .then(|| (leaf, &leaf[..dot]))
}

/// The program to start for an app: the `.exe` closest to the top of the unpacked folder.
/// A helper (an uninstaller, an updater) is not taken. When several programs sit at the same
/// level, the one named like the app wins, and then the only one that is not a `-cli` program.
/// When neither tells, the choice fails, because a wrong guess would start the wrong program.
///
/// `files` are the paths below the folder, written with `/`.
pub(crate) fn choose(id: &str, name: &str, files: &[String]) -> Result<String, String> {
    let mut programs: Vec<(usize, &str)> = files
        .iter()
        .filter(|file| program_names(file).is_some_and(|(_, stem)| !is_helper(stem)))
        .map(|file| (file.matches('/').count(), file.as_str()))
        .collect();
    let Some(top) = programs.iter().map(|(depth, _)| *depth).min() else {
        return Err("The archive has no program that the launcher can start".into());
    };
    programs.retain(|(depth, _)| *depth == top);
    if let [(_, only)] = programs.as_slice() {
        return Ok((*only).to_owned());
    }
    let wanted = [simple(id), simple(name)];
    let named: Vec<&str> = programs
        .iter()
        .map(|(_, file)| *file)
        .filter(|file| {
            program_names(file).is_some_and(|(_, stem)| {
                let stem = simple(stem);
                !stem.is_empty() && wanted.contains(&stem)
            })
        })
        .collect();
    if let [only] = named.as_slice() {
        return Ok((*only).to_owned());
    }
    let windowed: Vec<&str> = programs
        .iter()
        .map(|(_, file)| *file)
        .filter(|file| program_names(file).is_some_and(|(_, stem)| !is_command_line(stem)))
        .collect();
    if let [only] = windowed.as_slice() {
        return Ok((*only).to_owned());
    }
    let mut shown: Vec<&str> = programs.iter().map(|(_, file)| *file).collect();
    shown.sort_unstable();
    shown.truncate(3);
    Err(format!(
        "The archive has more than one program ({}) and the launcher cannot tell which one to start",
        shown.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_only_program_is_taken() {
        let list = files(&["readme.txt", "Sample.exe", "lib/helper.dll"]);
        assert_eq!(choose("sample", "Sample", &list).unwrap(), "Sample.exe");
        let list = files(&["bin/tool.exe", "share/a.txt"]);
        assert_eq!(choose("sample", "Sample", &list).unwrap(), "bin/tool.exe");
    }

    #[test]
    fn helpers_are_not_taken() {
        let list = files(&[
            "unins000.exe",
            "Sample.exe",
            "crashpad_handler.exe",
            "Updater.exe",
        ]);
        assert_eq!(choose("sample", "Sample", &list).unwrap(), "Sample.exe");
        let list = files(&["setup.exe", "uninstall.exe"]);
        assert!(choose("sample", "Sample", &list).is_err());
    }

    #[test]
    fn the_program_nearest_to_the_top_wins() {
        let list = files(&["tools/extra.exe", "app.exe", "tools/more/deep.exe"]);
        assert_eq!(choose("sample", "Sample", &list).unwrap(), "app.exe");
    }

    #[test]
    fn the_name_of_the_app_breaks_a_tie() {
        let list = files(&["alpha.exe", "rusty-teams.exe", "beta.exe"]);
        assert_eq!(
            choose("rusty-teams", "Rusty Teams", &list).unwrap(),
            "rusty-teams.exe"
        );
        let list = files(&["Rusty_Teams.EXE", "other.exe"]);
        assert_eq!(
            choose("rusty-teams", "Rusty Teams", &list).unwrap(),
            "Rusty_Teams.EXE"
        );
    }

    #[test]
    fn a_command_line_twin_is_not_taken() {
        let list = files(&["mailcraft-cli.exe", "mailcraft.exe"]);
        assert_eq!(
            choose("ucslabs-mailcraft", "UCS Labs MailCraft", &list).unwrap(),
            "mailcraft.exe"
        );
        // It is taken when there is nothing else.
        let list = files(&["sample-cli.exe"]);
        assert_eq!(choose("sample", "Sample", &list).unwrap(), "sample-cli.exe");
        let list = files(&["a.exe", "b.exe", "c_cli.exe"]);
        assert!(choose("sample", "Sample", &list).is_err());
    }

    #[test]
    fn an_unclear_choice_fails_and_says_why() {
        let list = files(&["a.exe", "b.exe"]);
        let error = choose("sample", "Sample", &list).unwrap_err();
        assert!(error.contains("a.exe, b.exe"), "{error}");
        let error = choose("sample", "Sample", &files(&["readme.txt"])).unwrap_err();
        assert!(error.contains("no program"), "{error}");
        assert!(choose("sample", "Sample", &[]).is_err());
    }
}
