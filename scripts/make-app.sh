#!/bin/bash
# Assemble bsnes-rs.app from a built executable.
#
#   scripts/make-app.sh BINARY OUTPUT_DIR
#
# Creates OUTPUT_DIR/bsnes-rs.app: the executable as Contents/MacOS/bsnes-rs, an Info.plist,
# and the licence files and uninstall.sh in Contents/Resources. The bundle is signed ad hoc:
# there is no Apple Developer ID behind this project, so it is not notarized.
#
# Used by scripts/package.sh (release archives) and scripts/install.sh (source installs).
set -euo pipefail
unset CDPATH

ROOT=$(cd "$(dirname "$0")/.." && pwd)

if [ $# -ne 2 ]; then
  echo "usage: $0 BINARY OUTPUT_DIR" >&2
  exit 2
fi
BIN=$1
OUT=$2

if [ ! -f "$BIN" ] || [ ! -x "$BIN" ]; then
  echo "make-app: $BIN is not an executable file" >&2
  exit 1
fi

VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/crates/bsnes/Cargo.toml" | head -n 1)
if [ -z "$VERSION" ]; then
  echo "make-app: no version found in crates/bsnes/Cargo.toml" >&2
  exit 1
fi
COMMIT=${BSNES_RS_COMMIT:-unknown}

mkdir -p "$OUT"
APP="$OUT/bsnes-rs.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "$BIN" "$APP/Contents/MacOS/bsnes-rs"
chmod 755 "$APP/Contents/MacOS/bsnes-rs"
for f in LICENSE NOTICE.md THIRD-PARTY-LICENSES.md README.md; do
  cp "$ROOT/$f" "$APP/Contents/Resources/$f"
done
# Kept inside the application so that it can always be removed the way it was installed.
cp "$ROOT/scripts/uninstall.sh" "$APP/Contents/Resources/uninstall.sh"
chmod 755 "$APP/Contents/Resources/uninstall.sh"
printf 'APPL????' > "$APP/Contents/PkgInfo"

cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleExecutable</key>
  <string>bsnes-rs</string>
  <key>CFBundleIdentifier</key>
  <string>io.github.raphaelpanta.bsnes-rs</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>bsnes-rs</string>
  <key>CFBundleDisplayName</key>
  <string>bsnes-rs</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$VERSION</string>
  <key>CFBundleVersion</key>
  <string>$VERSION</string>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.games</string>
  <key>LSArchitecturePriority</key>
  <array>
    <string>arm64</string>
  </array>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
  <key>NSHumanReadableCopyright</key>
  <string>bsnes © 2004–2020 byuu et al. Rust port © 2026 the bsnes-rs contributors. GPL-3.0-or-later; see NOTICE.md.</string>
  <key>BsnesRsSourceCommit</key>
  <string>$COMMIT</string>
</dict>
</plist>
EOF

plutil -lint "$APP/Contents/Info.plist" > /dev/null
codesign --force --sign - "$APP" 2> /dev/null
codesign --verify --strict "$APP"

echo "$APP"
