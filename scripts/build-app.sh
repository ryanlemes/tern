#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
if [ "$(uname -s)" != Darwin ]; then
    echo "Tern.app must be built on macOS." >&2
    exit 1
fi
# Select Xcode for this build only; do not change the machine's xcode-select setting.
if [ -z "${DEVELOPER_DIR:-}" ] && [ -d /Applications/Xcode.app/Contents/Developer ]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi
export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-13.0}"
if ! xcrun metal --version >/dev/null 2>&1; then
    echo "Xcode's Metal Toolchain component is missing or unavailable." >&2
    echo 'Install it with: DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer xcodebuild -downloadComponent MetalToolchain' >&2
    exit 1
fi
cargo build --release --locked
python3 scripts/package-app.py
plutil -lint dist/Tern.app/Contents/Info.plist
codesign --force --sign - dist/Tern.app
codesign --verify --strict dist/Tern.app
echo "Built dist/Tern.app (local ad-hoc signature)."

