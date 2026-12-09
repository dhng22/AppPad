#!/bin/bash
# Builds Note.app, a tiny launcher for AppPad's note mode: clicking it opens apppad://note, so
# AppPad opens a new note window (one Untitled tab, no file tree; closing its last tab closes it),
# the same as "Note Mode" in AppPad's dock menu. AppPad must be installed (it handles apppad://).
# The icon, ruled lines on white paper, is drawn by icon.swift.
#
#   note-app/build.sh            # builds target/note/Note.app
#   note-app/build.sh --install  # and installs it as /Applications/Note.app
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
out="$here/../target/note"
app="$out/Note.app"
rm -rf "$out"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$out/Note.iconset"

# Target macOS 12 (as LSMinimumSystemVersion says): left to itself swiftc targets its SDK's newest
# release, and LaunchServices refuses to open an app whose binary needs a newer macOS than the one
# running (error -10825) even though running the binary directly works. Universal for Intel Macs.
for arch in arm64 x86_64; do
    swiftc -O -target "$arch-apple-macos12.0" "$here/main.swift" -o "$out/Note-$arch"
done
lipo -create "$out/Note-arm64" "$out/Note-x86_64" -output "$app/Contents/MacOS/Note"
swiftc -O "$here/icon.swift" -o "$out/icon"
"$out/icon" "$out/icon-1024.png"
for s in 16 32 128 256 512; do
    sips -z "$s" "$s" "$out/icon-1024.png" --out "$out/Note.iconset/icon_${s}x${s}.png" >/dev/null
    d=$((s * 2))
    sips -z "$d" "$d" "$out/icon-1024.png" --out "$out/Note.iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$out/Note.iconset" -o "$app/Contents/Resources/Note.icns"

cat >"$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.dhng22.apppad.note</string>
    <key>CFBundleName</key><string>Note</string>
    <key>CFBundleDisplayName</key><string>Note</string>
    <key>CFBundleExecutable</key><string>Note</string>
    <key>CFBundleIconFile</key><string>Note</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>1.0</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
    <!-- Opens a link and quits: no Dock icon of its own while it runs. -->
    <key>LSUIElement</key><true/>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$app" >/dev/null
echo "$app"

if [ "${1-}" = --install ]; then
    dst=/Applications/Note.app
    rm -rf "$dst"
    ditto "$app" "$dst"
    xattr -cr "$dst"
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$dst"
    echo "Installed $dst"
fi
