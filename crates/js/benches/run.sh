#!/bin/bash
cd "$(dirname "$0")"
BIN=../../../target/release/examples/run
for f in ${@:-*.js}; do
  f="${f%.js}.js"
  echo "=== $f (smiley-js)"
  $BIN "$f"
  if command -v node > /dev/null; then
    echo "--- $f (node --jitless)"
    node --jitless "$f"
  fi
done
