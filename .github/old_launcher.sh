#!/usr/bin/env bash
# Lets the core of a released launcher read dist/catalog.json. Every entry must come out again.
# Usage: old_launcher.sh <tag>, after `cargo run -p xtask -- site`.
set -euo pipefail
tag=$1
root=$PWD
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

git rev-parse -q --verify "refs/tags/$tag" >/dev/null ||
  git fetch --depth 1 origin "refs/tags/$tag:refs/tags/$tag"
mkdir "$work/source" "$work/tmp"
git archive "$tag" | tar -x -C "$work/source"

# The names are marked, because the launcher uses its built-in list when it refuses the file.
cache=$work/tmp/oxideshelf-example-xdg/cache/oxideshelf
mkdir -p "$cache"
jq '.apps[].catalog.name |= "new " + .' dist/catalog.json >"$cache/catalog.json"

cd "$work/source"
# Its own folder: cargo would take the newer catalog crate of this branch from a shared one.
export CARGO_TARGET_DIR=$work/target
cargo build -q -p oxideshelf-core --example engine
list=$(TMPDIR=$work/tmp cargo run -q -p oxideshelf-core --example engine -- list)
expected=$(jq -r '.apps[].catalog.id' "$root/dist/catalog.json" | sort)
read_back=$(awk -F '\t' '$2 ~ /^new / {print $1}' <<<"$list" | sort)
if ! diff <(echo "$expected") <(echo "$read_back"); then
  echo "Launcher $tag does not accept the entries marked with <" >&2
  exit 1
fi
echo "Launcher $tag reads all $(wc -l <<<"$expected") entries"
