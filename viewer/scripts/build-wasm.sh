#!/usr/bin/env bash
# Builds the simulation to WebAssembly and generates the JS glue.
#   viewer/scripts/build-wasm.sh [web|nodejs]   (default: web)
# Output goes to viewer/pkg (web) or viewer/pkg-node (nodejs).
set -euo pipefail
target="${1:-web}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
out="$root/viewer/pkg"
[ "$target" = "nodejs" ] && out="$root/viewer/pkg-node"
cargo build --release --target wasm32-unknown-unknown -p lc-wasm --manifest-path "$root/Cargo.toml"
wasm-bindgen --target "$target" --out-dir "$out" \
  "$root/target/wasm32-unknown-unknown/release/lc_wasm.wasm"
# The viewer package is an ES module; mark the Node build as CommonJS.
[ "$target" = "nodejs" ] && echo '{"type": "commonjs"}' > "$out/package.json"
exit 0
