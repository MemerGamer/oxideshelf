//! Install, update and remove of portable apps on Windows.
//!
//! The download, the size check and the SHA-256 check are the ones that Linux uses
//! (`download_checked`), and so are the checks of the record and the states in the window. What
//! is different is the end: the file is unpacked into `.new`, checked, and swapped in as the
//! folder `current`, with a Start menu entry. The steps need the system only through [`Host`],
//! so the tests run on every system, and on Windows they run with the real host as well.
//!
//! An app lives in `apps/<id>/current/`, and its record names the program below it.
use super::{begin_install, check_install_state, download_checked, Shared, TempCleanup};
use crate::{
    platform::{
        self,
        windows_install::{
            begin_remove, discard_staged, in_use_message, managed_release, program_path, stage,
            swap_in, zone_identifier, Download, Host, PackageKind, CURRENT,
        },
    },
    store::InstalledRecord,
    AppId,
};
use std::{
    fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

#[cfg(test)]
mod tests;

const CANCELED: &str = "The download was canceled; the previous version is still available";
const NO_FILE: &str =
    "This app has no portable Windows file for this computer; use the manual install choice";
const NO_MARK: &str = "Oxideshelf could not mark the files as downloaded from the internet, so it did not install them. The app folder needs a file system that keeps this mark (NTFS)";
const UNCHANGED: &str = "the current version is unchanged and still works.";

#[cfg(windows)]
pub(super) fn install(
    shared: &Shared,
    id: &AppId,
    cancel: &AtomicBool,
    updating: bool,
    agent: &ureq::Agent,
) -> Result<InstalledRecord, String> {
    let host = platform::windows_host(&shared.data_home);
    install_with(&host, shared, id, cancel, updating, agent)
}

#[cfg(windows)]
pub(super) fn remove(shared: &Shared, id: &AppId) -> Result<(), String> {
    let host = platform::windows_host(&shared.data_home);
    remove_with(&host, shared, id)
}

/// The size of the file that the launcher would download, for the progress of the download.
#[cfg(windows)]
pub(super) fn download_size(source: &crate::catalog::CatalogApp) -> Option<u64> {
    managed_release(source, platform::host_arch()).map(|(asset, _, _)| asset.size)
}

pub(super) fn install_with(
    host: &dyn Host,
    shared: &Shared,
    id: &AppId,
    cancel: &AtomicBool,
    updating: bool,
    agent: &ureq::Agent,
) -> Result<InstalledRecord, String> {
    let (source, _app_lock) = begin_install(shared, id, cancel, updating)?;
    let (asset, kind) = managed_release(&source, platform::host_arch())
        .map(|(asset, _, kind)| (asset.clone(), kind))
        .ok_or(NO_FILE)?;
    let name = source.app.name.clone();
    let version = source
        .version
        .clone()
        .ok_or("The catalog has no release tag; refresh the catalog and try again")?;
    let app_dir = shared.store.ensure_app_dir(id)?;
    // A running program stops the swap at the end. Say so before the download, not after it.
    if host.locked_file(&app_dir.join(CURRENT)).is_some() {
        return Err(in_use_message(&name, UNCHANGED));
    }
    let temp_path = app_dir.join(".download.part");
    let sha256 = download_checked(shared, id, &source, &asset, cancel, agent, &temp_path)?;
    let _temp_cleanup = TempCleanup(temp_path.clone());
    if cancel.load(Ordering::Acquire) {
        return Err(CANCELED.into());
    }
    // The files come from the internet: Windows checks them (SmartScreen) when they start.
    let zone = zone_identifier(
        &asset.url,
        &format!("https://github.com/{}/releases", source.app.repo),
    );
    let mut mark = |file: &Path| {
        host.mark_downloaded(file, &zone)
            .map_err(|_| NO_MARK.to_owned())
    };
    let download = match kind {
        PackageKind::Zip => Download::Zip(&temp_path),
        PackageKind::Exe => Download::Exe(&temp_path),
    };
    let staged = stage(&app_dir, download, &id.0, &name, &sha256, &mut mark)?;
    let record = InstalledRecord {
        version,
        released: source.released.clone(),
        repo: source.app.repo.clone(),
        signature: source.app.verify.signature.label().to_owned(),
        sha256,
        file: format!("{CURRENT}/{}", staged.program),
        name: Some(name.clone()),
        replaces: Some(source.app.replaces.clone()),
        category: Some(source.app.category),
        summary: Some(source.app.summary.clone()),
        homepage: source.app.homepage.clone(),
        license: Some(source.app.license.clone()),
        icon: None,
    };
    let result = activate(host, shared, id, &source, updating, &app_dir, &record);
    if result.is_err() {
        discard_staged(&app_dir);
    }
    result.map(|()| record)
}

/// Puts the staged version in place, writes the Start menu entry and the record. When a step
/// fails, the old version is back and the record is as it was.
fn activate(
    host: &dyn Host,
    shared: &Shared,
    id: &AppId,
    source: &crate::catalog::CatalogApp,
    updating: bool,
    app_dir: &Path,
    record: &InstalledRecord,
) -> Result<(), String> {
    let name = &source.app.name;
    let _global_lock = shared.store.acquire_lock_wait()?;
    let mut records = shared.store.read()?;
    let old = check_install_state(&records, id, source, updating)?;
    let swapped = swap_in(app_dir, host, name)?;
    // What to write in the Start menu again when a later step fails.
    let put_back_menu = || match &old {
        Some(old) => {
            let old_name = old.name.as_deref().unwrap_or(&id.0);
            let _ = host.write_menu_entry(&id.0, old_name, &program_path(app_dir, &old.file));
        }
        None => {
            let _ = host.remove_menu_entry(&id.0, name);
        }
    };
    let program = program_path(app_dir, &record.file);
    if let Err(error) = host.write_menu_entry(&id.0, name, &program) {
        swapped.undo(host);
        put_back_menu();
        return Err(error);
    }
    records.insert(id.0.clone(), record.clone());
    if let Err(error) = shared.store.write(&records) {
        swapped.undo(host);
        put_back_menu();
        return Err(error);
    }
    swapped.commit();
    if let Some(old_name) = old
        .as_ref()
        .and_then(|old| old.name.as_deref())
        .filter(|old_name| old_name != name)
    {
        // The catalog renamed the app: the entry of the old name is left over.
        let _ = host.remove_menu_entry(&id.0, old_name);
    }
    if let Ok(mut state) = shared.records.lock() {
        *state = records;
    }
    Ok(())
}

pub(super) fn remove_with(host: &dyn Host, shared: &Shared, id: &AppId) -> Result<(), String> {
    let _app_lock = shared.store.acquire_app_lock(id)?;
    let _lock = shared.store.acquire_lock_wait()?;
    let mut records = shared.store.read()?;
    let Some(record) = records.get(&id.0).cloned() else {
        return Err("This app is not managed by Oxideshelf; remove it with the package manager that installed it".into());
    };
    let name = record
        .name
        .clone()
        .or_else(|| {
            shared.catalog.lock().ok().and_then(|catalog| {
                catalog
                    .apps
                    .iter()
                    .find(|app| app.app.id == id.0)
                    .map(|app| app.app.name.clone())
            })
        })
        .unwrap_or_else(|| id.0.clone());
    let app_dir = shared.store.app_dir(id)?;
    let removal = begin_remove(&app_dir, host, &name)?;
    if let Err(error) = host.remove_menu_entry(&id.0, &name) {
        removal.undo(host);
        return Err(error);
    }
    records.remove(&id.0);
    if let Err(error) = shared.store.write(&records) {
        removal.undo(host);
        let _ = host.write_menu_entry(&id.0, &name, &program_path(&app_dir, &record.file));
        return Err(error);
    }
    removal.finish();
    // Only an empty folder goes; anything else in it is not ours.
    let _ = fs::remove_dir(&app_dir);
    if let Ok(mut state) = shared.records.lock() {
        *state = records;
    }
    Ok(())
}
