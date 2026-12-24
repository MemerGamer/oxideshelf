# Oxideshelf: rules for contributors and agents

Two parts: a curated **catalog** (first) and a desktop **launcher** that reads it (second).

## What may be listed

An app is listed only if all of these are true. Check each one at the source, never from memory.

1. It replaces a Microsoft app or service client (Word, Teams, OneDrive, Remote Desktop, the Xbox app and so on). Nothing else: no Adobe, no general developer tools.
2. The app is written mainly in Rust. Libraries and parsers do not count.
3. It has an open source licence (an OSI-approved SPDX id) and public source code.
4. It has a graphical or terminal app that runs on Linux, with a published release.
5. It is maintained: a commit in the last 90 days.
6. It is the original project, not a copy or an unchanged fork. Copies with "Download ..." in the description are a warning sign.

Say plainly what is unfinished. Never copy a project's marketing claims as facts. Never call an app "safe" or "audited".

## Catalog format

One file per app: `catalog/<id>.toml`.

```toml
id = "example"                     # same as the file name, lowercase and hyphens
name = "Example"
replaces = ["Microsoft Word"]      # one or more Microsoft products
category = "office"                # office | mail | notes | chat | files | remote | gaming | system | dev
summary = "One plain sentence, under 120 characters."
repo = "owner/name"                # on GitHub
# release_tag = '^app-v'           # only when the repository releases several products: the tags of this app
homepage = "https://example.org"   # optional
license = "MIT OR Apache-2.0"      # SPDX expression, from the licence files
status = "usable"                  # usable | early | experimental
status_reason = "One sentence with the evidence for the status."
account = "none"                   # none | optional | required
caveats = ["Unofficial: uses the service's web API, which can change."]  # may be empty
checked = 2026-12-17               # the day a person or agent checked every field

[verify]
checksums = "SHA256SUMS.txt"       # release file with SHA-256 sums; leave out if there is none
signature = "none"                 # none | gpg | minisign | cosign | sigstore | other
signature_note = ""                # where the public key is published; empty when signature is "none"

[[install]]
kind = "appimage"                  # appimage | flatpak-bundle | deb | rpm | arch-package | tarball | aur | flathub
arch = "x86_64"                    # x86_64 | aarch64 | any
asset = '^example-[0-9.]+-linux-x86_64\.AppImage$'  # regex for exactly one file in the latest stable release
# package = "example-bin"          # instead of asset, for aur and flathub
# installed_as = "example"         # for deb, arch-package and flatpak-bundle: the package name or Flatpak id in the file

[[other_systems]]                  # optional, one per system and arch
system = "windows"                 # macos | windows
arch = "x86_64"                    # universal | aarch64 | x86_64
asset = '^example-[0-9.]+-windows-x64-portable\.zip$'
```

- Read `installed_as` from the package file itself, never from its file name: `Package:` in the `control` file of a `.deb`, `pkgname` in `.PKGINFO` of an Arch package, the app id of a Flatpak. The launcher uses it to find an app that somebody installed from that file.
- Two apps may not have the same package name. `check` refuses that; leave `installed_as` out of both.
- Do not add it next to `rpm` or `tarball`. The launcher cannot look those up.
- Launchers that are already installed read the same catalog, and refuse a whole entry when a field that they know has a new meaning. Give a new thing a new field. CI reads every change with launcher 0.3.0.

For Windows, list the portable `.zip` or single `.exe` when the project has one: the launcher installs only those. For macOS, list the `.dmg` or `.zip` with the app, not a `.tar.gz` or the command-line tool.

### Pictures

```toml
[media]
commit = "0123456789abcdef0123456789abcdef01234567"  # full commit of `repo` the pictures were checked at
icon = "assets/icon.png"                              # path in the repo: PNG, SVG, JPEG or WebP; leave out if there is none

[[media.screenshots]]                                 # 1 to 4, the best one first
path = "docs/images/main-window.png"
alt = "The main window with an open document."
# frame = 0                                           # only for a GIF, and then required: the picture to show, counted from 0
```

- Use only the project's own pictures from its own repository, at a fixed commit, so that a picture cannot change after it was looked at. The commit must be on the default branch; GitHub also serves commits of forks under the original address. SVG files are plain text, at most 1 MB.
- Many projects only have a GIF in their README. Use one or more still frames of it; the site and the launcher show no animations. Look for the app icon in the whole repository, also in packaging folders, before leaving it out.
- Look at every picture before adding it. It must show the app itself. No pictures with personal data, real documents of people, or Microsoft logos as the main subject.
- The build copies and resizes the pictures. The site and the launcher never load them from somewhere else. Each picture links to its source, and the page names the project it belongs to.

Facts that change by themselves (stars, latest version, last commit) are not written by hand. A script reads them from the GitHub API.

The app table in the README is generated. After a change in `catalog/`, run `cargo run -p xtask -- readme`; `check` fails if the table is out of date.

## Working rules

- Work on a branch, open a pull request to `main`. Keep it small.
- Never commit tokens. The site and tools must work without an account.
- Never run a listed app or its installer on a contributor's machine as part of a check. Reading release metadata is enough.
- Text is plain English: short sentences, no hype. Public text is finished text: no open choices, notes to the author or placeholders.
- This repository is licensed under MIT only.
