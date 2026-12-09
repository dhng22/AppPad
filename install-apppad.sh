#!/bin/bash
# Installs the locally built AppPad (the Winc fork with app run targets: a command menu, Run/Stop,
# Sync and a device picker for Android, iOS, desktop and web modules) as /Applications/AppPad.app.
# It has its own bundle id, data folders, socket, URL scheme and `apppad` command, so it runs side
# by side with the official Winc (/Applications/winc.app), which this script never touches.
#
# Build first:
#   WINC_UPDATE_CHANNELS='stable=https://winc.si/releases' \
#   WINC_REMOTE_SERVERS='<the manifest of the upstream release this branch is based on>' \
#   cargo xtask app
# (Both are optional: without them SSH remotes are off. No update key is set, so this build never
# updates itself over the fork.)
#
# Quit AppPad first, then run this from another terminal (Terminal.app). The current app is kept as
# ~/Applications/AppPad-<version>.app.bak.
set -euo pipefail
src="$(cd "$(dirname "$0")" && pwd)/target/release/bundle/AppPad.app"
dst=/Applications/AppPad.app
[ -d "$src" ] || { echo "No build at $src: run cargo xtask app first." >&2; exit 1; }
# The executable inside both bundles is named winc: match AppPad's own path, not the official Winc.
if pgrep -f "/AppPad.app/Contents/MacOS/winc" >/dev/null; then
    echo "AppPad is still running: quit it (⌘Q), then run this again from Terminal.app." >&2
    exit 1
fi
if [ -d "$dst" ]; then
    version=$(defaults read "$dst/Contents/Info.plist" CFBundleShortVersionString 2>/dev/null || echo old)
    mkdir -p "$HOME/Applications"
    backup="$HOME/Applications/AppPad-$version.app.bak"
    rm -rf "$backup"
    mv "$dst" "$backup"
    echo "Kept the previous app as $backup"
    echo "  (to go back: rm -rf $dst && mv '$backup' $dst)"
fi
ditto "$src" "$dst"
echo "Installed $dst"
open "$dst"
