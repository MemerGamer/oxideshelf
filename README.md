# Oxideshelf

Oxideshelf is a curated list of Rust alternatives to Microsoft apps on Linux. Browse the [catalog](https://memergamer.github.io/oxideshelf/).

## Desktop launcher

The Linux desktop launcher (`crates/app`) browses the catalog offline-first and installs, updates, opens, and removes supported AppImage builds without root access.

![Oxideshelf desktop launcher showing the catalog list and app details](docs/images/launcher-details.png)

## Add an app

Create `catalog/<id>.toml` using the format in [AGENTS.md](AGENTS.md). Check every field against the project's source and release metadata. Keep descriptions plain and include known limitations. Do not list an app until it meets the inclusion rules.

## Checks and site

Install Rust, then run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo run -p xtask -- check`. Build the static site with `cargo run -p xtask -- site`; output goes to `dist/`. `cargo run -p xtask -- check-live` checks GitHub metadata and writes `.cache/live.json`; it uses `GITHUB_TOKEN` if set, without printing it. Both checks are optional for a local offline site build. The launcher export is documented in [docs/catalog-json.md](docs/catalog-json.md).

Oxideshelf is an independent project. It is not affiliated with, endorsed by or sponsored by Microsoft, or by any of the listed projects. Product names belong to their owners and are used only to say what an app replaces.

## Licence

MIT ([LICENSE](LICENSE)).
