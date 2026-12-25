#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export MACOSX_DEPLOYMENT_TARGET=13.0
export CARGO_TARGET_DIR="$PWD/target"
# Keep developer directories out of Rust panic locations, including dependencies.
sep=$'\037'
if [[ -z "${CARGO_ENCODED_RUSTFLAGS:-}" && -n "${RUSTFLAGS:-}" ]]; then
  export CARGO_ENCODED_RUSTFLAGS="${RUSTFLAGS// /$sep}"
fi
for prefix in "$HOME" "${CARGO_HOME:-$HOME/.cargo}" "$PWD"; do
  export CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS:+$CARGO_ENCODED_RUSTFLAGS$sep}--remap-path-prefix=$prefix=."
done
cargo build --release --locked -p webly-worker
app="$PWD/dist/Webly.app"
flags=()
if [[ "${WEBLY_LOCAL_TEST:-}" == 1 ]]; then
  # A separate app for tools/test_app.py. Only this build trusts the test server on this computer.
  app="$PWD/target/local-test/Webly.app"
  flags=(-D LOCAL_TEST)
fi
bin="$app/Contents/MacOS"
mkdir -p "$bin" "$app/Contents/Resources"
cp apps/macos/Info.plist "$app/Contents/"
cp apps/macos/Webly.icns apps/macos/Artwork/*.png LICENSE THIRD_PARTY.md "$app/Contents/Resources/"
cp -R notices "$app/Contents/Resources/"
cp target/release/webly-worker "$bin/"
xcrun swiftc -O -swift-version 5 ${flags[@]+"${flags[@]}"} -module-cache-path "$PWD/target/SwiftCache" apps/macos/*.swift -o "$bin/Webly"
xcrun swiftc -O -swift-version 5 -module-cache-path "$PWD/target/SwiftCache" apps/macos/pictures/*.swift -o "$bin/webly-pictures"
if LC_ALL=C grep -aFq -e "$HOME/" -e "$PWD/" "$bin/Webly" "$bin/webly-worker" "$bin/webly-pictures"; then
  echo "Unexpected developer paths in the app" >&2
  exit 1
fi
if [[ ${#flags[@]} -eq 0 ]] && LC_ALL=C grep -aFq -e "--local-test" "$bin/Webly"; then
  echo "Test code in the app" >&2
  exit 1
fi
# The hardened runtime also refuses code made or injected at run time.
codesign --force --options runtime --sign - "$bin/webly-worker"
codesign --force --options runtime --sign - "$bin/webly-pictures"
codesign --force --sign - "$app"
codesign --verify --strict --deep "$app"
echo "$app"
