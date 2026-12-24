//! What installing an app on macOS needs, apart from the shared download, checksum and state
//! logic of the engine: checking an unpacked `.app`, reading a `.dmg`, the Gatekeeper mark and
//! running system programs.
//!
//! Most of it is plain file work, so it is compiled and tested on every Unix system. Only the
//! calls into macOS itself (`hdiutil`, `spctl`, `open`, extended attributes) need a Mac, and they
//! are small.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

pub(crate) mod bundle;
pub(crate) mod dmg;
pub(crate) mod open;
pub(crate) mod process;
pub(crate) mod quarantine;
pub(crate) mod running;

/// The folder next to the apps where one app's new, previous or removed `.app` waits while it is
/// being changed. The id of the app follows. It starts with a dot, so Finder and Launchpad do not
/// show it.
pub(crate) const STAGE_PREFIX: &str = ".oxideshelf-stage-";
