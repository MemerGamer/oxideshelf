use oxideshelf_core::{start, AppId, Command, Event, Paths};
use std::{
    env,
    path::PathBuf,
    time::{Duration, Instant},
};

fn main() {
    if let Err(message) = run() {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let mut args = env::args().skip(1);
    let action = args.next().ok_or("usage: cargo run -p oxideshelf-core --example engine -- list|install|update|remove|open [app-id]")?;
    let root = env::temp_dir().join("oxideshelf-example-xdg");
    let data = root.join("data");
    let cache = root.join("cache");
    fs_create(&data)?;
    fs_create(&cache)?;
    env::set_var("XDG_DATA_HOME", &data);
    env::set_var("XDG_CACHE_HOME", &cache);
    let engine = start(
        Paths {
            data_dir: data,
            cache_dir: cache,
        },
        Box::new(|| {}),
    );
    if action == "list" {
        for entry in engine.initial().entries {
            println!("{}\t{}\t{:?}", entry.app.id, entry.app.name, entry.state);
        }
        return Ok(());
    }
    let id = AppId(args.next().ok_or("an app id is required")?);
    let command = match action.as_str() {
        "install" => Command::Install { app: id.clone() },
        "update" => Command::Update { app: id.clone() },
        "remove" => Command::Remove { app: id.clone() },
        "open" => Command::Open { app: id.clone() },
        _ => return Err("usage: cargo run -p oxideshelf-core --example engine -- list|install|update|remove|open [app-id]".into()),
    };
    engine.send(command);
    let until = Instant::now() + Duration::from_secs(60 * 60);
    let mut finished: Option<Instant> = None;
    while Instant::now() < until {
        // A failure message follows the state, so wait a moment before reporting success.
        if finished.is_some_and(|at| at.elapsed() > Duration::from_millis(300)) {
            return Ok(());
        }
        for event in engine.poll() {
            match event {
                Event::Failed {
                    app: Some(app),
                    message,
                } if app == id => return Err(message),
                Event::State { app, state } if app == id => {
                    println!("{state:?}");
                    if matches!(
                        state,
                        oxideshelf_core::AppState::Installed { .. }
                            | oxideshelf_core::AppState::NotInstalled
                    ) {
                        finished = Some(Instant::now());
                    }
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err("the operation did not finish within one hour".into())
}
fn fs_create(path: &PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|_| "could not create the temporary XDG folder".into())
}
