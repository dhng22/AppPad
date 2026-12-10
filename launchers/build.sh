#!/bin/bash
# Builds the launchers for AppPad's window modes. Each is a tiny app that opens one apppad:// link
# and quits, so AppPad (which must be installed: it handles apppad://) opens a window in that mode:
#
#   Note.app  apppad://note  a note window: one Untitled tab, no file tree; closing its last tab
#                            closes it. Icon: ruled lines on white paper.
#   Git.app   apppad://git   a git window: lists every repository on this Mac; opening one shows
#                            only its Git view. Icon: the Git logo in black on white.
#
# They do the same as "Note Mode" and "Git Mode" in AppPad's dock menu. The icons are drawn by
# icon.swift; main.swift reads the link from the APLink key of the app's Info.plist.
#
#   launchers/build.sh                 # builds target/launchers/{Note,Git}.app
#   launchers/build.sh git             # only Git.app (note: only Note.app)
#   launchers/build.sh [app] --install # and installs them in /Applications
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/../target/launchers"
apps=(note git)
install=false
for arg in "$@"; do
    case "$arg" in
        note | git) apps=("$arg") ;;
        --install) install=true ;;
        *) echo "usage: $0 [note|git] [--install]" >&2; exit 2 ;;
    esac
done
mkdir -p "$out"

# Target macOS 12 (as LSMinimumSystemVersion says): left to itself swiftc targets its SDK's newest
# release, and LaunchServices refuses to open an app whose binary needs a newer macOS than the one
# running (error -10825) even though running the binary directly works. Universal for Intel Macs.
for arch in arm64 x86_64; do
    swiftc -O -target "$arch-apple-macos12.0" "$here/main.swift" -o "$out/launcher-$arch"
done
lipo -create "$out/launcher-arm64" "$out/launcher-x86_64" -output "$out/launcher"
swiftc -O "$here/icon.swift" -o "$out/icon"

for kind in "${apps[@]}"; do
    case "$kind" in
        note) name=Note; category=public.app-category.productivity ;;
        git) name=Git; category=public.app-category.developer-tools ;;
    esac
    app="$out/$name.app"
    rm -rf "$app" "$out/$name.iconset"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$out/$name.iconset"
    cp "$out/launcher" "$app/Contents/MacOS/$name"
    "$out/icon" "$kind" "$out/$name-1024.png"
    for s in 16 32 128 256 512; do
        sips -z "$s" "$s" "$out/$name-1024.png" --out "$out/$name.iconset/icon_${s}x${s}.png" >/dev/null
        d=$((s * 2))
        sips -z "$d" "$d" "$out/$name-1024.png" --out "$out/$name.iconset/icon_${s}x${s}@2x.png" >/dev/null
    done
    iconutil -c icns "$out/$name.iconset" -o "$app/Contents/Resources/$name.icns"

    cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.dhng22.apppad.$kind</string>
    <key>CFBundleName</key><string>$name</string>
    <key>CFBundleDisplayName</key><string>$name</string>
    <key>CFBundleExecutable</key><string>$name</string>
    <key>CFBundleIconFile</key><string>$name</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>LSApplicationCategoryType</key><string>$category</string>
    <!-- The link main.swift opens. -->
    <key>APLink</key><string>apppad://$kind</string>
    <!-- Opens a link and quits: no Dock icon of its own while it runs. -->
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
    # Quiet: swiftc's linker already signed the binary ad hoc, and codesign says it replaces that.
    codesign --force --sign - "$app" >/dev/null 2>&1
    echo "$app"

    if $install; then
        dst="/Applications/$name.app"
        rm -rf "$dst"
        ditto "$app" "$dst"
        xattr -cr "$dst"
        /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$dst"
        echo "Installed $dst"
    fi
done
