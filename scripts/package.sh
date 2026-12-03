#!/bin/bash
# Build the release files.
#
#   scripts/package.sh [--allow-dirty]
#
# Exports the committed tree (git archive HEAD), builds it with the dependency versions locked
# in Cargo.lock, assembles bsnes-rs.app and writes:
#
#   dist/bsnes-rs-<version>-macos-arm64.zip          the app, the licence files and the install scripts
#   dist/bsnes-rs-<version>-third-party-source.tar   the crates.io packages it was built from
#   dist/SHA256SUMS                                  their checksums
#
# The build runs from the exported copy, so the executable corresponds exactly to the commit
# (recorded in the app's Info.plist as BsnesRsSourceCommit), and with remapped paths, so no
# local directory names end up in it. Uncommitted changes are refused unless --allow-dirty is
# given; they are never part of the build either way.
#
# Needs: macOS on Apple Silicon, a Rust toolchain, the Xcode Command Line Tools and python3.
set -euo pipefail
unset CDPATH

die() {
  echo "package: $*" >&2
  exit 1
}

ALLOW_DIRTY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --allow-dirty) ALLOW_DIRTY=1 ;;
    -h | --help)
      sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) die "unknown option: $1" ;;
  esac
  shift
done

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

[ "$(uname -s)" = Darwin ] || die "release archives are built on macOS"
[ "$(uname -m)" = arm64 ] || die "release archives are built on Apple Silicon"
for tool in cargo git python3 codesign ditto shasum strings; do
  command -v "$tool" > /dev/null 2>&1 || die "$tool not found"
done

if [ -n "$(git status --porcelain)" ] && [ "$ALLOW_DIRTY" -ne 1 ]; then
  die "uncommitted changes: commit them first (the release is built from HEAD) or pass --allow-dirty"
fi

COMMIT=$(git rev-parse HEAD)

# A fixed export location lets cargo reuse the compiled third-party crates from one run to the
# next. The exported files get the time of the export, not of the commit (tar -m): cargo goes
# by file times, and would otherwise take a commit older than the last build for unchanged.
BUILD="$ROOT/target/dist"
SRC="$BUILD/src"
rm -rf "$SRC"
mkdir -p "$SRC"
git archive --format=tar "$COMMIT" | tar -x -m -C "$SRC"

# The version is the committed one, like everything else in the archive.
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$SRC/crates/bsnes/Cargo.toml" | head -n 1)
[ -n "$VERSION" ] || die "no version found in crates/bsnes/Cargo.toml"
NAME="bsnes-rs-$VERSION-macos-arm64"

echo "== checking THIRD-PARTY-LICENSES.md against Cargo.lock"
python3 "$SRC/scripts/third-party-licenses.py" --check

echo "== building $NAME from commit $COMMIT"
CARGO_HOME_DIR=${CARGO_HOME:-$HOME/.cargo}
# The remapping flags below are lists separated by spaces, so the paths cannot contain any.
case "$HOME$CARGO_HOME_DIR$SRC" in
  *[[:space:]]*) die "the home folder, CARGO_HOME and the checkout must have no spaces in their paths" ;;
esac
export CARGO_TARGET_DIR="$BUILD/target"
# The minimum macOS version make-app.sh writes into Info.plist, for the C++ parts too.
export MACOSX_DEPLOYMENT_TARGET=11.0
# When several prefixes match, the last one given wins: the most specific goes last.
export RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$CARGO_HOME_DIR/registry/src=crates.io --remap-path-prefix=$SRC=bsnes-rs"
export CFLAGS="-ffile-prefix-map=$HOME=~ -ffile-prefix-map=$CARGO_HOME_DIR/registry/src=crates.io"
export CXXFLAGS="$CFLAGS"
(cd "$SRC" && cargo build --release --locked -p bsnes)
BIN="$CARGO_TARGET_DIR/release/bsnes"

# grep reads the file itself: in a pipeline it would stop at the first match and, with
# pipefail, the broken pipe would hide that match.
if LC_ALL=C grep -a -q -F -- "$HOME" "$BIN"; then
  die "the executable still contains the path $HOME"
fi

echo "== assembling the app"
STAGE="$BUILD/$NAME"
rm -rf "$STAGE"
mkdir -p "$STAGE"
BSNES_RS_COMMIT=$COMMIT "$SRC/scripts/make-app.sh" "$BIN" "$STAGE" > /dev/null
for f in LICENSE NOTICE.md THIRD-PARTY-LICENSES.md README.md; do
  cp "$SRC/$f" "$STAGE/$f"
done
cp "$SRC/scripts/install.sh" "$SRC/scripts/uninstall.sh" "$STAGE/"
chmod 755 "$STAGE/install.sh" "$STAGE/uninstall.sh"

"$STAGE/bsnes-rs.app/Contents/MacOS/bsnes-rs" --version > /dev/null || die "the built executable does not run"

mkdir -p "$ROOT/dist"
ZIP="$ROOT/dist/$NAME.zip"
rm -f "$ZIP"
(cd "$BUILD" && ditto -c -k --norsrc --noextattr --keepParent "$NAME" "$ZIP")

echo "== collecting the sources of the third-party crates"
THIRD="bsnes-rs-$VERSION-third-party-source.tar"
rm -f "$ROOT/dist/$THIRD"
python3 "$SRC/scripts/third-party-source.py" --commit "$COMMIT" --mtime "$(git show -s --format=%ct "$COMMIT")" "$ROOT/dist/$THIRD"

(cd "$ROOT/dist" && shasum -a 256 "$NAME.zip" "$THIRD" > SHA256SUMS)

echo "== done"
echo "$ZIP"
echo "$ROOT/dist/$THIRD"
cat "$ROOT/dist/SHA256SUMS"
