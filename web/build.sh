#!/usr/bin/env bash
# Builds the browser's controller: web/dist/{superremote.js,pkg/*}.
# Needs the wasm32-unknown-unknown target and wasm-bindgen-cli of the version in core/Cargo.toml.
set -euo pipefail
cd "$(dirname "$0")"
(cd core && cargo build --release --target wasm32-unknown-unknown)
rm -rf dist && mkdir -p dist
wasm-bindgen --target web --out-dir dist/pkg \
  core/target/wasm32-unknown-unknown/release/superremote_web_core.wasm
rm -f dist/pkg/*.d.ts
cp superremote.js dist/
ls -l dist dist/pkg
