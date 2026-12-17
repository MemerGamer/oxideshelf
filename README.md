# Oxideshelf

Oxideshelf is a curated list of Rust alternatives to Microsoft apps on Linux. Browse the [catalog](https://memergamer.github.io/oxideshelf/).

[![Oxideshelf in 21 seconds: search for Excel, install GridCraft, read its known limitations, open it](docs/media/promo.webp)](docs/media/promo.mp4)

[Watch the video in full size](docs/media/promo.mp4) (MP4, 21 seconds, no sound).

## Desktop launcher

The Linux desktop launcher (`crates/app`) browses the catalog offline-first and installs, updates, opens, and removes supported AppImage builds without root access.

![Oxideshelf desktop launcher showing the catalog list and app details](docs/images/launcher-details.png)

### Install the launcher

Download the Linux `x86_64` files and `SHA256SUMS` from the [GitHub releases](https://github.com/MemerGamer/oxideshelf/releases/latest) page.

Check the SHA-256 of the downloaded file against `SHA256SUMS`:

```sh
sha256sum -c --ignore-missing SHA256SUMS
```

- **AppImage** (`oxideshelf-0.1.0-x86_64.AppImage`): mark it executable with `chmod +x oxideshelf-0.1.0-x86_64.AppImage` and run it. If FUSE is not installed, run it with `--appimage-extract-and-run`.
- **Debian and Ubuntu** (`oxideshelf_0.1.0_amd64.deb`): install with `sudo apt install ./oxideshelf_0.1.0_amd64.deb`.
- **Arch Linux (AUR)**: install `oxideshelf-bin` with an AUR helper, such as `paru -S oxideshelf-bin` or `yay -S oxideshelf-bin`.

## Add an app

Create `catalog/<id>.toml` using the format in [AGENTS.md](AGENTS.md). Check every field against the project's source and release metadata. Keep descriptions plain and include known limitations. Do not list an app until it meets the inclusion rules.

## Checks and site

Install Rust, then run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo run -p xtask -- check`. Build the static site with `cargo run -p xtask -- site`; output goes to `dist/`. `cargo run -p xtask -- check-live` checks GitHub metadata and writes `.cache/live.json`; it uses `GITHUB_TOKEN` if set, without printing it. Both checks are optional for a local offline site build. The launcher export is documented in [docs/catalog-json.md](docs/catalog-json.md).

Oxideshelf is an independent project. It is not affiliated with, endorsed by or sponsored by Microsoft, or by any of the listed projects. Product names belong to their owners and are used only to say what an app replaces.

## Licence

MIT ([LICENSE](LICENSE)).
