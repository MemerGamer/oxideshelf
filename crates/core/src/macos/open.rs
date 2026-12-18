//! Opens an installed app the way Finder does, so that Gatekeeper checks it as usual, and says in
//! plain words what to do when macOS will not open it.
use super::{
    process::{run, Output},
    quarantine,
};
use std::{path::Path, process::Command, time::Duration};

const OPEN: &str = "/usr/bin/open";
const SPCTL: &str = "/usr/sbin/spctl";

/// Shown when Gatekeeper refuses an app because it is not notarised. The launcher does not
/// change that decision and does not offer a way around it.
const NOT_NOTARISED: &str = "macOS blocked this app because it is not notarised by Apple. \
If you trust it, open System Settings, go to Privacy & Security, scroll down to Security and \
choose Open Anyway next to the app's name, then confirm. You only need to do this once.";

const OPEN_FAILED: &str =
    "macOS could not open the app; try opening it from the Oxideshelf folder in Applications";

/// Whether the text that `spctl --assess` printed says that the app was refused.
pub(crate) fn assessment_refused(stderr: &str) -> bool {
    stderr.contains(": rejected")
}

/// The text to show for an app whose mark and assessment are known.
pub(crate) fn note(mark: Option<&str>, assessment: Option<&Output>) -> Option<&'static str> {
    if !quarantine::needs_check(mark?) {
        return None;
    }
    let output = assessment?;
    (!output.status.success() && assessment_refused(&String::from_utf8_lossy(&output.stderr)))
        .then_some(NOT_NOTARISED)
}

/// Starts the app with `open`, which hands it to macOS. For an app that macOS has not approved
/// yet, `spctl --assess` (which does not run the app) tells whether Gatekeeper will refuse it.
/// `open` goes first, so that the refusal is recorded and "Open Anyway" appears in the settings.
pub(crate) fn open_app(path: &Path) -> Result<(), String> {
    let started = run(Command::new(OPEN).arg(path), Duration::from_secs(15));
    let launched = started.is_ok_and(|output| output.status.success());
    let mark = quarantine::read(path);
    let assessment = mark
        .as_deref()
        .filter(|mark| quarantine::needs_check(mark))
        .and_then(|_| {
            run(
                Command::new(SPCTL)
                    .args(["--assess", "--type", "execute"])
                    .arg(path),
                Duration::from_secs(5),
            )
            .ok()
        });
    if let Some(text) = note(mark.as_deref(), assessment.as_ref()) {
        return Err(text.into());
    }
    if launched {
        Ok(())
    } else {
        Err(OPEN_FAILED.into())
    }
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

    #[test]
    fn the_note_is_shown_only_for_a_marked_app_that_gatekeeper_refuses() {
        let marked = Some("0081;5f0f0b9a;Oxideshelf;ID");
        let refused = output(
            3,
            "/Apps/A.app: rejected\nsource=Unnotarized Developer ID\n",
        );
        assert_eq!(note(marked, Some(&refused)), Some(NOT_NOTARISED));
        // Accepted by Gatekeeper.
        let accepted = output(0, "/Apps/A.app: accepted\nsource=Notarized Developer ID\n");
        assert_eq!(note(marked, Some(&accepted)), None);
        // The person has already approved it, or it has no mark: nothing to explain.
        assert_eq!(note(Some("00c1;5f0f0b9a;Safari;ID"), Some(&refused)), None);
        assert_eq!(note(None, Some(&refused)), None);
        // spctl failed for another reason, or did not run.
        assert_eq!(note(marked, Some(&output(1, "spctl: error"))), None);
        assert_eq!(note(marked, None), None);
    }

    #[test]
    fn the_note_gives_the_steps_in_system_settings() {
        for word in [
            "System Settings",
            "Privacy & Security",
            "Open Anyway",
            "not notarised",
        ] {
            assert!(NOT_NOTARISED.contains(word), "{word}");
        }
        assert!(!NOT_NOTARISED.to_lowercase().contains("safe"));
    }
}
