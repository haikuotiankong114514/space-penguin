#!/bin/bash
set -eu
cd "$(dirname "$0")"
export MACOSX_DEPLOYMENT_TARGET=13.0
cargo test --locked --manifest-path Bridge/Cargo.toml -p penguin-bridge -p space-penguin-core
app="$PWD/dist/Space Penguin.app"
if [ ! -d "$app" ]; then ./build.sh; fi
codesign --verify --deep --strict "$app"
for f in "$app/Contents/MacOS/"*; do
  if otool -L "$f" | grep -E '/opt/homebrew/|/usr/local/|/Users/.+\.dylib'; then
    echo "Unexpected external dependency: $f" >&2
    exit 1
  fi
done
mkdir -p build
swiftc -target "$(uname -m)-apple-macos13.0" -parse-as-library Sources/Profile.swift Sources/Session.swift Tests/Interop.swift -o build/interop
build/interop "$app/Contents/MacOS/penguin-bridge"
