#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
if [ -z "${DEVELOPER_DIR:-}" ] && [ -d /Applications/Xcode.app/Contents/Developer ]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
cargo fmt --all -- --check
cargo fmt --manifest-path vendor/block/Cargo.toml -- --check
cargo clippy --locked --no-default-features --all-targets -- -D warnings
cargo test --locked --no-default-features
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked -p block
cargo rustc --locked -p block -- -D future-incompatible
sh scripts/build-app.sh

