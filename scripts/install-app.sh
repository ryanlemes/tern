#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
destination="$HOME/Applications/Tern.app"
if [ -e "$destination" ] || [ -L "$destination" ]; then
    echo "An app already exists at $destination. Quit it and replace it with dist/Tern.app in Finder." >&2
    exit 1
fi
sh scripts/build-app.sh
mkdir -p "$HOME/Applications"
ditto dist/Tern.app "$destination"
echo "Installed $destination. Open it and choose Set as Default Browser when ready."

