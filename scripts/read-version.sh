#!/usr/bin/env bash
# Prints the version being released. It is written in two places, src-tauri/Cargo.toml (which the app
# and tauri.conf.json take it from) and package.json; they must agree, or the app and its release
# would carry different numbers.
set -euo pipefail

cd "$(dirname "$0")/.."

cargo_version=$(sed -n '/^\[package\]/,/^\[/{s/^version = "\(.*\)"/\1/p;}' src-tauri/Cargo.toml)
npm_version=$(node -p "require('./package.json').version")
if [ -z "$cargo_version" ] || [ "$cargo_version" != "$npm_version" ]; then
  echo "::error::src-tauri/Cargo.toml says '${cargo_version}' and package.json says '${npm_version}'" >&2
  exit 1
fi
echo "$cargo_version"
