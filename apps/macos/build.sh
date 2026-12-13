#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export MACOSX_DEPLOYMENT_TARGET=13.0
export CARGO_TARGET_DIR="$PWD/target"
cargo build --release --locked -p webly-worker
app="$PWD/dist/Webly.app"
bin="$app/Contents/MacOS"
mkdir -p "$bin" "$app/Contents/Resources"
cp apps/macos/Info.plist "$app/Contents/"
cp LICENSE THIRD_PARTY.md "$app/Contents/Resources/"
cp -R notices "$app/Contents/Resources/"
cp target/release/webly-worker "$bin/"
xcrun swiftc -O -swift-version 5 -module-cache-path "$PWD/target/SwiftCache" apps/macos/*.swift -o "$bin/Webly"
codesign --force --sign - "$bin/webly-worker"
codesign --force --sign - "$app"
codesign --verify --strict --deep "$app"
echo "$app"
