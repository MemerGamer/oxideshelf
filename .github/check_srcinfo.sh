#!/usr/bin/env bash
# AUR helpers read .SRCINFO, so it must say the same as PKGBUILD.
# Usage: check_srcinfo.sh <folder>. Correct it with `makepkg --printsrcinfo > .SRCINFO`.
set -euo pipefail
cd "$1"
# shellcheck disable=SC1091
source ./PKGBUILD
failed=0
expect() {
  if ! grep -qxF "$(printf '\t%s = %s' "$1" "$2")" .SRCINFO; then
    echo ".SRCINFO does not have: $1 = $2" >&2
    failed=1
  fi
}
# shellcheck disable=SC2154
{
  expect pkgver "$pkgver"
  expect pkgrel "$pkgrel"
  expect source "${source[0]}"
  expect sha256sums "${sha256sums[0]}"
}
exit "$failed"
