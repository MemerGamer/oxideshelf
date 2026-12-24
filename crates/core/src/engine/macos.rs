//! Installing, updating, removing and recovering `.app` folders on macOS.
//!
//! The download, the SHA-256 check, the update rules, the busy states and the record of installed
//! apps are the ones of the other systems (see `download_verified` and `ensure_update_compatible`
//! in the parent module). What is different is what is done with the file once it is checked:
//! it is unpacked or copied out of a disk image into a hidden folder next to the apps, checked,
//! marked as downloaded, and only then renamed into place.
//!
//! Next to the apps, `.oxideshelf-stage-<id>` holds, while one app is changed:
//! - `new/`: the unpacked app, before it is renamed into place;
//! - `old/`: the previous version while an update is made, so that a failure can bring it back;
//! - `removed/`: the app while it is removed;
//! - `target`: the name of the new app, so that a crash can be cleaned up.
//!
//! The folder is on the same volume as the apps, so every step is a rename. It is also compiled in
//! tests on other Unix systems, with `.zip` files only.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]
use super::*;
use crate::{
    catalog::{find_bundle_asset, validate_asset, BundleFile},
    macos::{bundle, dmg, quarantine, running, STAGE_PREFIX},
    store::valid_bundle_name,
    zipcheck::{self, Archive},
};

fn stage_path(bundles: &Path, id: &AppId) -> PathBuf {
    bundles.join(format!("{STAGE_PREFIX}{}", id.0))
}

/// `Ok(true)` for a real folder, `Ok(false)` for nothing, an error for anything else.
fn folder_exists(path: &Path, what: &str) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => Ok(true),
        Ok(_) => Err(format!(
            "{what} is not a real folder; remove the unexpected file or link and try again"
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(format!(
            "Oxideshelf could not inspect {}",
            what.to_lowercase()
        )),
    }
}
fn anything_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("Oxideshelf could not inspect the apps folder".into()),
    }
}
fn folder_has_entries(path: &Path) -> bool {
    fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
}

/// The stage folder of one app. It is removed when this is dropped, unless it still holds an
/// app that only the recovery can bring back.
struct Stage {
    path: PathBuf,
}
impl Stage {
    fn create(path: PathBuf) -> Result<Self, String> {
        fs::create_dir(&path)
            .map_err(|_| "Oxideshelf could not create a folder to unpack the app")?;
        Ok(Self { path })
    }
    fn part(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !folder_has_entries(&self.part("old")) && !folder_has_entries(&self.part("removed")) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

pub(super) fn install(
    shared: &Shared,
    id: &AppId,
    cancel: &AtomicBool,
    updating: bool,
    agent: &ureq::Agent,
) -> Result<InstalledRecord, String> {
    let source = shared
        .catalog
        .lock()
        .map_err(|_| "The catalog is unavailable")?
        .apps
        .iter()
        .find(|x| x.app.id == id.0)
        .cloned()
        .ok_or("The app is not in the catalog; refresh the catalog and try again")?;
    let canceled = || cancel.load(Ordering::Acquire);
    const CANCELED: &str = "The download was canceled; the previous version is still available";
    if canceled() {
        return Err(CANCELED.into());
    }
    let _app_lock = shared.store.acquire_app_lock(id)?;
    let old = shared.store.read()?.get(&id.0).cloned();
    if updating && old.is_none() {
        return Err("This app is not managed by Oxideshelf; install it before updating".into());
    }
    if !updating && old.is_some() {
        return Err(
            "This app is already managed by Oxideshelf; use Update to replace its release".into(),
        );
    }
    if let Some(record) = &old {
        ensure_update_compatible(record, &source)?;
        // Say so before the download, not after it.
        ensure_closed(shared, record, &source.app.name)?;
    }
    let (choice, asset, kind) = find_bundle_asset(&source, platform::host_arch())
        .ok_or("This app has no .dmg or .zip file for this Mac; use the release page")?;
    validate_asset(&source, Some(&choice.asset), asset)?;
    let asset = asset.clone();
    let work = shared.store.ensure_app_dir(id)?;
    let download = work.join(".download.part");
    let sha256 = download_verified(shared, id, agent, &source, &asset, &download, cancel)?;
    let _download_cleanup = TempCleanup(download.clone());
    if canceled() {
        return Err(CANCELED.into());
    }

    let bundles = shared.store.bundles_dir();
    store::ensure_dir(&bundles)?;
    let stage_path = stage_path(&bundles, id);
    {
        let _lock = shared.store.acquire_lock_wait()?;
        recover_stage(&shared.store, id, &bundles)?;
    }
    let stage = Stage::create(stage_path)?;
    fs::create_dir(stage.part("new"))
        .map_err(|_| "Oxideshelf could not create a folder to unpack the app")?;
    let name = match kind {
        BundleFile::Zip => unpack_zip(&download, &stage.part("new"), &source.app.name, &canceled)?,
        BundleFile::Dmg => {
            let mount = shared.cache_home.join(platform::DIR_NAME).join(format!(
                "mnt-{}-{}",
                std::process::id(),
                id.0
            ));
            store::ensure_dir(mount.parent().ok_or("The cache folder is invalid")?)?;
            let _ = fs::remove_dir(&mount);
            copy_from_dmg(
                &download,
                &mount,
                &stage.part("new"),
                &source.app.name,
                &canceled,
            )?
        }
    };
    // A release that changes only the case of the name keeps the installed one. Most Macs see no
    // difference between the two, so the new app could not be put next to the old one.
    let name = match &old {
        Some(old) if old.file != name && old.file.to_lowercase() == name.to_lowercase() => {
            fs::rename(
                stage.part("new").join(&name),
                stage.part("new").join(&old.file),
            )
            .map_err(|_| "Oxideshelf could not give the new app the name of the installed one")?;
            old.file.clone()
        }
        _ => name,
    };
    // The download is not needed any more; give its space back before the copy is checked.
    let _ = fs::remove_file(&download);
    let staged = stage.part("new").join(&name);
    bundle::check(&staged)?;
    if canceled() {
        return Err(CANCELED.into());
    }
    // The mark that a browser puts on a download, on the app and on everything in it. Gatekeeper
    // checks the app when it is opened for the first time. It is put on before the app is in
    // place and never removed.
    quarantine::mark_tree(&staged)?;

    let icon = release_icon(shared, id, &source);
    let version = source
        .version
        .clone()
        .ok_or("The catalog has no release tag; refresh the catalog and try again")?;
    let record = InstalledRecord {
        version,
        released: source.released.clone(),
        repo: source.app.repo.clone(),
        signature: source.app.verify.signature.label().to_owned(),
        sha256,
        file: name,
        name: Some(source.app.name.clone()),
        replaces: Some(source.app.replaces.clone()),
        category: Some(source.app.category),
        summary: Some(source.app.summary.clone()),
        homepage: source.app.homepage.clone(),
        license: Some(source.app.license.clone()),
        icon: icon.as_ref().map(|_| "icon.png".into()),
    };
    commit(
        shared, id, &source, updating, record, icon, &stage, &work, &bundles,
    )
}

/// An open app must be quit before an update takes its files away.
fn ensure_closed(shared: &Shared, record: &InstalledRecord, name: &str) -> Result<(), String> {
    if running::is_running(&shared.store.bundles_dir().join(&record.file)) {
        return Err(running::message(
            name,
            "the current version is unchanged and still works.",
        ));
    }
    Ok(())
}

fn unpack_zip(
    download: &Path,
    new_dir: &Path,
    app_name: &str,
    stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    let archive = Archive::open(download, zipcheck::LIMITS)?;
    let folders: Vec<String> = archive.top_folders().into_iter().collect();
    let name = bundle::pick(&folders, app_name)?;
    archive.extract(new_dir, Some(&name), stop)?;
    Ok(name)
}

/// Copies the app out of a disk image that is mounted only for this. The image is detached again
/// when this returns, also after an error.
fn copy_from_dmg(
    download: &Path,
    mount: &Path,
    new_dir: &Path,
    app_name: &str,
    stop: &dyn Fn() -> bool,
) -> Result<String, String> {
    let mounted = dmg::Mounted::attach(download, mount)?;
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for point in mounted.mount_points() {
        for name in bundle::names_in(point) {
            found.push((name.clone(), point.join(name)));
        }
    }
    let names: Vec<String> = found.iter().map(|(name, _)| name.clone()).collect();
    let name = bundle::pick(&names, app_name)?;
    let source = found
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, path)| path.clone())
        .ok_or("The disk image has no app in it")?;
    bundle::copy_app(&source, &new_dir.join(&name), stop)?;
    Ok(name)
}

/// Puts the new app in place, keeping the previous one until the record is written. When a step
/// fails, the earlier ones are undone, so that the previous version still works.
#[allow(clippy::too_many_arguments)]
fn commit(
    shared: &Shared,
    id: &AppId,
    source: &CatalogApp,
    updating: bool,
    record: InstalledRecord,
    icon: Option<Arc<[u8]>>,
    stage: &Stage,
    work: &Path,
    bundles: &Path,
) -> Result<InstalledRecord, String> {
    let _global_lock = shared.store.acquire_lock_wait()?;
    let mut current = shared.store.read()?;
    let current_old = current.get(&id.0).cloned();
    if updating && current_old.is_none() {
        return Err("This app is not managed by Oxideshelf; install it before updating".into());
    }
    if !updating && current_old.is_some() {
        return Err(
            "This app is already managed by Oxideshelf; use Update to replace its release".into(),
        );
    }
    if let Some(existing) = &current_old {
        ensure_update_compatible(existing, source)?;
        ensure_closed(shared, existing, &source.app.name)?;
    }
    let before = current.clone();
    let name = record.file.clone();
    let target = bundles.join(&name);
    let old_name = current_old.as_ref().map(|old| old.file.clone());
    if anything_exists(&target)? && old_name.as_deref() != Some(name.as_str()) {
        let other = current.iter().find(|(other, record)| {
            **other != id.0 && record.file.to_lowercase() == name.to_lowercase()
        });
        if let Some((other, record)) = other {
            let other = record.name.as_deref().unwrap_or(other);
            return Err(format!(
                "{other} is installed and is also named {name}; remove {other} first, then install this app"
            ));
        }
        return Err(format!(
            "Something named {name} is already in the apps folder and was not installed by Oxideshelf; move it away and try again"
        ));
    }
    let icon_path = work.join("icon.png");
    let old_icon =
        match fs::symlink_metadata(&icon_path) {
            Ok(meta) if meta.file_type().is_file() => fs::read(&icon_path).ok(),
            Ok(_) => return Err(
                "The app icon path is not a regular file; remove the unexpected link and try again"
                    .into(),
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err("Oxideshelf could not inspect the app icon path".into()),
        };
    fs::write(stage.part("target"), name.as_bytes())
        .map_err(|_| "Oxideshelf could not write in its folder for the new app")?;

    // The previous version steps aside.
    let mut parked: Option<(PathBuf, PathBuf)> = None;
    if let Some(old_name) = &old_name {
        let from = bundles.join(old_name);
        if folder_exists(&from, "The installed app")? {
            fs::create_dir(stage.part("old"))
                .map_err(|_| "Oxideshelf could not make room for the previous version")?;
            let to = stage.part("old").join(old_name);
            fs::rename(&from, &to).map_err(|_| {
                "The previous version could not be put aside; is it in use by another user?"
            })?;
            parked = Some((from, to));
        }
    }
    let undo = |placed: bool| {
        if placed {
            let _ = fs::rename(&target, stage.part("new").join(&name));
        }
        if let Some((from, to)) = &parked {
            let _ = fs::rename(to, from);
        }
        match &old_icon {
            Some(bytes) => {
                let _ = store::atomic_write(&icon_path, bytes, 0o644);
            }
            None => {
                let _ = fs::remove_file(&icon_path);
            }
        }
        let _ = shared.store.write(&before);
    };
    if fs::rename(stage.part("new").join(&name), &target).is_err() {
        undo(false);
        return Err("Oxideshelf could not put the new app in place; the previous version is still available".into());
    }
    if let Some(bytes) = &icon {
        if let Err(error) = store::atomic_write(&icon_path, bytes, 0o644) {
            undo(true);
            return Err(error);
        }
    }
    current.insert(id.0.clone(), record.clone());
    if let Err(error) = shared.store.write(&current) {
        undo(true);
        return Err(error);
    }
    if icon.is_none() && old_icon.is_some() {
        let _ = fs::remove_file(&icon_path);
    }
    // The previous version is Oxideshelf's own: it was named by the record until now.
    let _ = fs::remove_dir_all(stage.part("old"));
    if let Ok(mut records) = shared.records.lock() {
        *records = current;
    }
    Ok(record)
}

pub(super) fn remove(shared: &Shared, id: &AppId) -> Result<(), String> {
    let _app_lock = shared.store.acquire_app_lock(id)?;
    let _lock = shared.store.acquire_lock_wait()?;
    let mut records = shared.store.read()?;
    let Some(record) = records.get(&id.0).cloned() else {
        return Err("This app is not managed by Oxideshelf; remove it with the package manager that installed it".to_owned());
    };
    let bundles = shared.store.bundles_dir();
    let work = shared.store.app_dir(id)?;
    recover_stage(&shared.store, id, &bundles)?;
    let target = bundles.join(&record.file);
    // Only the folder that the record names, and only if it is a real folder.
    let present = folder_exists(&target, "The installed app")?;
    if present && running::is_running(&target) {
        let name = record.name.as_deref().unwrap_or(&record.file);
        return Err(running::message(name, "nothing was removed."));
    }
    let stage_path = stage_path(&bundles, id);
    let mut stage = None;
    if present {
        let made = Stage::create(stage_path)?;
        let parked = made.part("removed");
        fs::create_dir(&parked).map_err(|_| "Oxideshelf could not make room to remove the app")?;
        fs::rename(&target, parked.join(&record.file)).map_err(|_| {
            "Oxideshelf could not move the app away to remove it; is it in use by another user?"
        })?;
        stage = Some(made);
    }
    records.remove(&id.0);
    if let Err(error) = shared.store.write(&records) {
        if let Some(made) = &stage {
            let _ = fs::rename(made.part("removed").join(&record.file), &target);
        }
        return Err(error);
    }
    // The record is gone, so what was moved away is deleted. Documents and settings of the app
    // are not in the app, and stay.
    if let Some(made) = &stage {
        let _ = fs::remove_dir_all(made.part("removed"));
    }
    let _ = fs::remove_file(work.join("icon.png"));
    let _ = fs::remove_dir(&work);
    if let Ok(mut state) = shared.records.lock() {
        *state = records;
    }
    Ok(())
}

/// Finishes or undoes what a crash left in the stage folder of one app. The caller holds the lock
/// of the app and the lock of the data folder.
///
/// The record says what is true: the app that it names must be in place. A previous version or an
/// app that is being removed comes back when that app is missing, and an app that was moved in
/// but never recorded goes away again.
fn recover_stage(store: &Store, id: &AppId, bundles: &Path) -> Result<(), String> {
    let stage = stage_path(bundles, id);
    if !folder_exists(&stage, "The folder for an interrupted change")? {
        return Ok(());
    }
    let records = store.read()?;
    let record = records.get(&id.0);
    if let Some(record) = record {
        let target = bundles.join(&record.file);
        if !anything_exists(&target)? {
            for place in ["old", "removed"] {
                let parked = stage.join(place).join(&record.file);
                if anything_exists(&parked)? {
                    fs::rename(&parked, &target).map_err(|_| {
                        "Oxideshelf could not bring back the app after an interrupted change"
                    })?;
                    break;
                }
            }
        }
    }
    if let Ok(name) = fs::read_to_string(stage.join("target")) {
        let unrecorded = record.is_none_or(|record| record.file != name);
        if valid_bundle_name(&name)
            && unrecorded
            && !anything_exists(&stage.join("new").join(&name))?
        {
            let placed = bundles.join(&name);
            if folder_exists(&placed, "An app")? {
                fs::remove_dir_all(&placed).map_err(|_| {
                    "Oxideshelf could not remove an app that was not fully installed"
                })?;
            }
        }
    }
    fs::remove_dir_all(&stage)
        .map_err(|_| "Oxideshelf could not clear the folder of an interrupted change".into())
}

/// Recovery at start-up for every app that has a stage folder. Returns what could not be done.
#[cfg(target_os = "macos")]
pub(super) fn recover(shared: &Shared) -> Vec<(Option<AppId>, String)> {
    let mut failures = Vec::new();
    let bundles = shared.store.bundles_dir();
    let Ok(entries) = fs::read_dir(&bundles) else {
        return failures;
    };
    for entry in entries.flatten() {
        let Some(id) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix(STAGE_PREFIX))
            .map(|id| AppId(id.to_owned()))
        else {
            continue;
        };
        if !id.is_valid() {
            continue;
        }
        let result = (|| {
            let Some(_app_lock) = shared.store.try_acquire_app_lock(&id)? else {
                return Ok(());
            };
            let _lock = shared.store.acquire_lock_wait()?;
            recover_stage(&shared.store, &id, &bundles)
        })();
        if let Err(error) = result {
            failures.push((Some(id), error));
        }
    }
    failures
}

#[cfg(test)]
mod tests;
