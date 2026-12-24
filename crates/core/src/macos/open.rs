//! Opens an installed app the way Finder does, so that Gatekeeper checks it as usual, and says in
//! plain words what to do when macOS will not open it.
use super::{
    process::{run, Output},
    quarantine,
};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const OPEN: &str = "/usr/bin/open";
const SPCTL: &str = "/usr/sbin/spctl";

/// Shown when Gatekeeper refuses an app because it is not notarised. The launcher does not
/// change that decision and does not offer a way around it.
const NOT_NOTARISED: &str = "macOS blocked this app because it is not notarised by Apple. \
If you trust it, open System Settings, go to Privacy & Security, scroll down to Security and \
choose Open Anyway next to the app's name, then confirm. You only need to do this once.";

/// Shown when the signature inside the app does not fit its files. macOS calls such an app
/// damaged and has no Open Anyway for it.
const DAMAGED: &str = "macOS will not open this app and may call it damaged, because the \
signature inside it does not match its files. This usually comes from the way the project built \
the app. Try a newer version when there is one, or report it to the project.";

const OPEN_FAILED: &str =
    "macOS could not open the app; try opening it from the Oxideshelf folder in Applications";

/// The app has not been approved yet, so macOS asks first, and the answer can be no.
const NOT_OPENED: &str = "The app was not opened. If you chose Cancel when macOS asked, this is \
expected; to open the app, click Open again and confirm";

/// How long to wait for `open`. It does not return while macOS asks the person about the app.
const OPEN_LIMIT: Duration = Duration::from_secs(15);

/// What `spctl --assess` prints about an app whose signature is broken.
const BROKEN: [&str; 3] = [
    "a sealed resource is missing or invalid",
    "code has no resources but signature indicates they must be present",
    "invalid signature",
];

/// The text to show for an app that `spctl --assess` did not accept.
pub(crate) fn note(assessment: &Output) -> Option<&'static str> {
    if assessment.status.success() {
        return None;
    }
    let said = String::from_utf8_lossy(&assessment.stderr);
    if BROKEN.iter().any(|text| said.contains(text)) {
        Some(DAMAGED)
    } else if said.contains(": rejected") {
        Some(NOT_NOTARISED)
    } else {
        None
    }
}

/// Starts the app with `open`, which hands it to macOS. For an app that macOS has not approved
/// yet, `spctl --assess` (which does not run the app) tells whether Gatekeeper will refuse it.
/// `open` goes first, so that the refusal is recorded and "Open Anyway" appears in the settings.
pub(crate) fn open_app(path: &Path) -> Result<(), String> {
    let unapproved = quarantine::read(path).is_some_and(|mark| quarantine::needs_check(&mark));
    open_with(
        Command::new(OPEN).arg(path),
        unapproved.then(|| {
            let mut assess = Command::new(SPCTL);
            assess.args(["--assess", "--type", "execute"]).arg(path);
            assess
        }),
        OPEN_LIMIT,
    )
}

/// Runs `open`, and at the same time `assess` for an app that is not approved yet.
fn open_with(open: &mut Command, assess: Option<Command>, limit: Duration) -> Result<(), String> {
    let mut opening = open
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| OPEN_FAILED)?;
    let unapproved = assess.is_some();
    let refusal = assess
        .and_then(|mut command| run(&mut command, limit).ok())
        .and_then(|output| note(&output));
    if let Some(text) = refusal {
        leave(opening);
        return Err(text.into());
    }
    let started = Instant::now();
    loop {
        match opening.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) if unapproved => return Err(NOT_OPENED.into()),
            Ok(None) if started.elapsed() < limit => thread::sleep(Duration::from_millis(15)),
            // macOS still asks "are you sure you want to open it?". That is not an error.
            Ok(None) => {
                leave(opening);
                return Ok(());
            }
            _ => return Err(OPEN_FAILED.into()),
        }
    }
}

/// Lets `open` end by itself, when the person answers macOS.
fn leave(mut opening: Child) {
    thread::spawn(move || opening.wait());
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn output(code: i32, stderr: &str) -> Output {
        Output {
            status: std::process::ExitStatus::from_raw(code << 8),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn the_note_tells_a_missing_notarisation_from_a_broken_signature() {
        let refused = output(
            3,
            "/Apps/A.app: rejected\nsource=Unnotarized Developer ID\n",
        );
        assert_eq!(note(&refused), Some(NOT_NOTARISED));
        for broken in [
            "/Apps/A.app: a sealed resource is missing or invalid\n",
            "/Apps/A.app: code has no resources but signature indicates they must be present\n",
            "/Apps/A.app: invalid signature (code or signature have been modified)\n",
        ] {
            assert_eq!(note(&output(1, broken)), Some(DAMAGED), "{broken}");
        }
        let accepted = output(0, "/Apps/A.app: accepted\nsource=Notarized Developer ID\n");
        assert_eq!(note(&accepted), None);
        // spctl failed for another reason.
        assert_eq!(note(&output(1, "spctl: error")), None);
    }

    #[test]
    fn a_refusal_is_told_at_once_while_macos_still_shows_its_window() {
        let started = Instant::now();
        let result = open_with(
            &mut sh("sleep 20"),
            Some(sh("echo 'A.app: rejected' >&2; exit 3")),
            Duration::from_secs(15),
        );
        assert_eq!(result, Err(NOT_NOTARISED.into()));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_question_that_macos_still_asks_is_not_an_error() {
        let limit = Duration::from_millis(200);
        assert_eq!(
            open_with(&mut sh("sleep 2"), Some(sh("exit 0")), limit),
            Ok(())
        );
        assert_eq!(open_with(&mut sh("sleep 2"), None, limit), Ok(()));
    }

    #[test]
    fn the_answer_of_open_is_used() {
        let limit = Duration::from_secs(10);
        assert_eq!(open_with(&mut sh("exit 0"), None, limit), Ok(()));
        assert_eq!(
            open_with(&mut sh("exit 1"), None, limit),
            Err(OPEN_FAILED.into())
        );
        assert_eq!(
            open_with(&mut sh("exit 1"), Some(sh("exit 0")), limit),
            Err(NOT_OPENED.into())
        );
        assert_eq!(
            open_with(&mut Command::new("/nonexistent/open"), None, limit),
            Err(OPEN_FAILED.into())
        );
    }

    #[test]
    fn the_notes_are_plain_and_promise_nothing() {
        for word in [
            "System Settings",
            "Privacy & Security",
            "Open Anyway",
            "not notarised",
        ] {
            assert!(NOT_NOTARISED.contains(word), "{word}");
        }
        for text in [NOT_NOTARISED, DAMAGED] {
            assert!(!text.to_lowercase().contains("safe"));
        }
    }
}
