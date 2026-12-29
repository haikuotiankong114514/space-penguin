#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
export MACOSX_DEPLOYMENT_TARGET=13.0
mkdir -p build/AppIcon.iconset dist
# Keep absolute local paths out of panic locations and C assertion messages.
# Use Cargo's unit separator encoding so checkout paths can contain spaces.
flags_for_rust=${CARGO_ENCODED_RUSTFLAGS:-}
if [[ -z "$flags_for_rust" && -n "${RUSTFLAGS:-}" ]]; then
  flags_for_rust="${RUSTFLAGS// /$'\x1f'}"
fi
for mapping in "$HOME=~" "$PWD/..=/src" "$(cd .. && pwd)=/src"; do
  flags_for_rust="${flags_for_rust:+$flags_for_rust$'\x1f'}--remap-path-prefix=$mapping"
done
export CARGO_ENCODED_RUSTFLAGS="$flags_for_rust"
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=~"
cargo build --release --manifest-path Bridge/Cargo.toml --locked
swift Icon.swift
iconutil -c icns build/AppIcon.iconset -o build/AppIcon.icns
name="Space Penguin"
flags=(-O -whole-module-optimization)
if [[ "${1:-}" == --screenshots ]]; then
  name="Space Penguin QA"
  flags=(-Onone -D SCREENSHOTS)
fi
app="$PWD/dist/$name.app"
# Assemble a new bundle before replacing a previous local build.
stage="$(mktemp -d "$PWD/build/stage.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
root="$stage/$name.app/Contents"
mkdir -p "$root/MacOS" "$root/Resources"
cp -R Resources/. "$root/Resources/"
cp build/AppIcon.icns "$root/Resources/"
cp Info.plist "$root/"
plutil -lint "$root/Info.plist"
cp Bridge/target/release/penguin-bridge "$root/MacOS/"
swiftc -file-prefix-map "$PWD=/src/mac" -target "$(uname -m)-apple-macos13.0" -swift-version 5 -parse-as-library "${flags[@]}" Sources/*.swift -o "$root/MacOS/SpacePenguin"
for binary in "$root/MacOS/"*; do
  if LC_ALL=C grep -aqF "$HOME/" "$binary"; then
    echo "Build contains a home directory path: $(basename "$binary")" >&2
    exit 1
  fi
done
codesign --force --sign - --timestamp=none "$root/MacOS/penguin-bridge"
codesign --force --sign - --timestamp=none "$stage/$name.app"
codesign --verify --deep --strict "$stage/$name.app"
if [[ -e "$app" ]]; then mv "$app" "$stage/previous.app"; fi
mv "$stage/$name.app" "$app"
printf '%s\n' "$app"
