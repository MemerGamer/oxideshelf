# Catalog JSON format

`dist/catalog.json` is the export consumed by the launcher. It is UTF-8 JSON. The schema version is `1`; consumers must reject unsupported versions and may ignore unknown fields. `generated_at` is an RFC 3339 UTC timestamp for the export. An offline build writes the current time and empty live facts.

## Fields

| Field | Type | Meaning |
|---|---|---|
| `schema_version` | integer | Export format version; currently `1`. |
| `generated_at` | string | RFC 3339 timestamp with UTC offset, when this export was built. |
| `apps` | array of objects | Catalog entries in stable name order. |
| `launcher` | object, optional | The newest stable release of Oxideshelf itself. Left out when it could not be read, and in catalogs published before this field existed. |
| `launcher.version` | string | Release version without a leading `v`, for example `0.1.1`. Plain `MAJOR.MINOR.PATCH`. |
| `launcher.released` | string or null | RFC 3339 timestamp of that release. |
| `apps[].catalog` | object | Validated catalog record from its TOML file. |
| `apps[].live` | object | Facts and issues from the latest live check. |
| `catalog.id` | string | Stable lowercase, hyphenated identifier; also the TOML filename stem. |
| `catalog.name` | string | Display name. |
| `catalog.replaces` | array of strings | Microsoft products this app replaces. |
| `catalog.category` | string enum | `office`, `mail`, `notes`, `chat`, `files`, `remote`, `gaming`, `system`, or `dev`. |
| `catalog.summary` | string | Short plain-language summary. |
| `catalog.repo` | string | GitHub `owner/name`. |
| `catalog.release_tag` | string, optional | Regular expression, anchored at its start, for the release tags of this app in a repository that releases several products. Left out for most apps. |
| `catalog.homepage` | string or null | HTTPS project homepage, if supplied. |
| `catalog.license` | string | SPDX licence expression. |
| `catalog.status` | string enum | `usable`, `early`, or `experimental`. |
| `catalog.status_reason` | string | Evidence for the status. |
| `catalog.account` | string enum | `none`, `optional`, or `required`. |
| `catalog.caveats` | array of strings | Known limitations and caveats. |
| `catalog.checked` | string | Calendar date (`YYYY-MM-DD`) when fields were checked. |
| `catalog.verify.checksums` | string or null | Release checksum filename, if listed. |
| `catalog.verify.signature` | string enum | `none`, `gpg`, `minisign`, `cosign`, `sigstore`, or `other`. |
| `catalog.verify.signature_note` | string | Where signature verification information is published. |
| `catalog.install` | array of objects | Linux install choices in catalog order. |
| `install.kind` | string enum | `appimage`, `flatpak-bundle`, `deb`, `rpm`, `arch-package`, `tarball`, `aur`, or `flathub`. |
| `install.arch` | string enum | `x86_64`, `aarch64`, or `any`. |
| `install.asset` | string or null | Anchored regular expression matching a release asset; absent for repository package choices. |
| `install.package` | string or null | AUR package name or Flathub app ID; absent for release assets. |
| `install.installed_as` | string, optional | For `deb`, `arch-package` and `flatpak-bundle`: the package name or Flatpak ID that the app has once it is installed. Left out when it is not known, or when two apps have the same one. |
| `catalog.other_systems` | array of objects | Optional macOS and Windows download entries in catalog order (empty when absent). |
| `other_systems.system` | string enum | `macos` or `windows`. |
| `other_systems.arch` | string enum | `universal`, `aarch64`, or `x86_64`. |
| `other_systems.asset` | string | Anchored regular expression matching a release asset. |
| `live.stars` | integer or null | Current GitHub star count. |
| `live.version` | string or null | Tag of the latest stable GitHub release; with `catalog.release_tag`, of the latest one with such a tag. |
| `live.released` | string or null | RFC 3339 release timestamp. |
| `live.last_commit` | string or null | RFC 3339 timestamp of the latest commit. |
| `live.installs` | array | Live facts aligned by index with `catalog.install`. Missing or unavailable facts are `null`. |
| `live.installs[].name` | string | Matched release asset filename. |
| `live.installs[].url` | string | Download URL under `https://github.com/<owner>/<repo>/releases/download/`. |
| `live.installs[].size` | integer | Asset size in bytes. |
| `live.installs[].sha256` | string or null | 64 lowercase hexadecimal digits from GitHub's SHA-256 digest, or null if absent or malformed. |
| `live.installs[].checksum` | object or null | Matching `.sha256` or `.sha512sum` sidecar, when present. Its `name` and `url` are strings; `algorithm` is `sha256` or `sha512`. |
| `live.other_systems` | array | Live facts aligned by index with `catalog.other_systems`. Missing or unavailable entries are `null`. |
| `live.other_systems[].name` | string | Matched release asset filename. |
| `live.other_systems[].url` | string | Download URL under `https://github.com/<owner>/<repo>/releases/download/`. |
| `live.other_systems[].size` | integer | Asset size in bytes. |
| `live.other_systems[].sha256` | string or null | 64 lowercase hexadecimal digits from GitHub's SHA-256 digest, or null if absent or malformed. |
| `live.checksum_file` | object or null | Release checksum asset named by `catalog.verify.checksums`, when it was found. Fields are `name`, `url`, and `algorithm` (strings). |
| `live.problems` | array of strings | Checks needing attention for this app. Facts successfully read remain available when this array is non-empty. |

## Example

```json
{
  "schema_version": 1,
  "generated_at": "2026-12-17T12:00:00Z",
  "apps": [
    {
      "catalog": {
        "id": "sample",
        "name": "Sample Client",
        "replaces": ["Microsoft Teams"],
        "category": "chat",
        "summary": "A small example client.",
        "repo": "example/sample",
        "homepage": "https://example.org",
        "license": "MIT",
        "status": "early",
        "status_reason": "Some features remain unfinished.",
        "account": "optional",
        "caveats": [],
        "checked": "2026-12-17",
        "verify": {"checksums": null, "signature": "none", "signature_note": ""},
        "install": [
          {"kind": "appimage", "arch": "x86_64", "asset": "^sample-[0-9.]+\\.AppImage$", "package": null}
        ],
        "other_systems": [
          {"system": "macos", "arch": "universal", "asset": "^sample-[0-9.]+-macos-universal\\.dmg$"}
        ]
      },
      "live": {
        "stars": 42,
        "version": "v1.2.0",
        "released": "2026-12-16T08:30:00Z",
        "last_commit": "2026-12-17T09:00:00Z",
        "installs": [
          {"name": "sample-1.2.0.AppImage", "url": "https://github.com/example/sample/releases/download/v1.2.0/sample-1.2.0.AppImage", "size": 123456, "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "checksum": null}
        ],
        "other_systems": [
          {"name": "sample-1.2.0-macos-universal.dmg", "url": "https://github.com/example/sample/releases/download/v1.2.0/sample-1.2.0-macos-universal.dmg", "size": 234567, "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}
        ],
        "checksum_file": null,
        "problems": []
      }
    }
  ]
}
```

## Pictures

`live.media` is present when the catalog entry has a `[media]` table. Paths are relative to the address of `catalog.json`.

```json
{
  "icon": { "path": "media/example/icon.png", "width": 96, "height": 96, "sha256": "<64 hex>", "size": 5120 },
  "screenshots": [
    {
      "path": "media/example/1.png", "width": 1280, "height": 800, "sha256": "<64 hex>", "size": 412000,
      "alt": "The main window with an open document.",
      "source": "https://github.com/owner/name/blob/<commit>/docs/images/main-window.png"
    }
  ]
}
```
