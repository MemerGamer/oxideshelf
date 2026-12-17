mod live;
mod media;
mod site;
use std::path::PathBuf;
fn catalog_dir() -> PathBuf {
    std::env::var_os("OXIDESHELF_CATALOG_DIR")
        .map(Into::into)
        .unwrap_or_else(|| "catalog".into())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
fn run() -> Result<(), String> {
    match std::env::args().nth(1).as_deref() {
        Some("check") => {
            let a = oxideshelf_catalog::read_dir(&catalog_dir())?;
            println!("{} catalog entries valid", a.len());
            Ok(())
        }
        Some("check-live") => live::run(&catalog_dir()),
        Some("media") => media::run(&catalog_dir()),
        Some("site") => site::run(&catalog_dir()),
        _ => Err("usage: cargo run -p xtask -- check|check-live|media|site".into()),
    }
}
