#!/bin/bash
# Install bsnes-rs on macOS (Apple Silicon). Run with --help for the options.
#
# Copies bsnes-rs.app into an applications folder (~/Applications by default) and writes a
# `bsnes-rs` launcher for the terminal (~/.local/bin by default). It never asks for
# administrator rights and changes nothing else. scripts/uninstall.sh undoes it.
#
# Everything runs inside main(), called on the last line, so that a download cut short while
# piping this script into bash cannot run half of it.
set -euo pipefail
unset CDPATH

REPO="raphaelpanta/bsnes-rs"
RELEASES_URL="https://github.com/$REPO/releases"
BUNDLE_ID="io.github.raphaelpanta.bsnes-rs"
APP_NAME="bsnes-rs.app"
LAUNCHER_MARK="# bsnes-rs launcher"
# Found in this file only: tells a copy of the script on disk from a placeholder name.
INSTALLER_MARK="bsnes-rs installer 3c1f9a"

TMP=""
SRC_APP=""
# What an installation in progress has put next to its destination (see cleanup).
STAGE_NEW=""
STAGE_OLD=""
STAGE_DEST=""
STAGE_LAUNCHER=""

usage() {
  cat <<'EOF'
usage: install.sh [options]

Installs bsnes-rs.app and a `bsnes-rs` command for the terminal. Where the app comes from
depends on where this script is:

  next to bsnes-rs.app      that app is installed (an unpacked release archive)
  in a source checkout      the app is built from the checkout (needs Rust)
  anywhere else, or piped   the latest release is downloaded from GitHub and checked
  from curl                 against its SHA256SUMS file

options:
  --download           download a release, wherever the script is
  --version VERSION    the release to download, for example 0.1.0 (default: the latest)
  --source             build from the checkout this script is in
  --app-dir DIR        folder for bsnes-rs.app (default: ~/Applications)
  --bin-dir DIR        folder for the bsnes-rs launcher (default: ~/.local/bin)
  --no-cli             do not write the launcher
  -h, --help           show this help

Nothing is installed outside those two folders, and administrator rights are never asked
for. To remove bsnes-rs again, run the uninstall.sh that comes with it.
EOF
}

say() { printf '%s\n' "$*"; }
die() {
  printf 'install: %s\n' "$*" >&2
  exit 1
}

# Runs when the script ends, also after Ctrl-C. An installation that was cut short leaves
# nothing behind: the half-made copy goes, and an earlier installation that had been moved
# aside comes back.
cleanup() {
  if [ -n "$STAGE_OLD" ] && [ -d "$STAGE_OLD" ]; then
    if [ -e "$STAGE_DEST" ]; then
      rm -rf "$STAGE_OLD" || true
    else
      mv "$STAGE_OLD" "$STAGE_DEST" || true
    fi
  fi
  if [ -n "$STAGE_NEW" ]; then rm -rf "$STAGE_NEW" || true; fi
  if [ -n "$STAGE_LAUNCHER" ]; then rm -f "$STAGE_LAUNCHER" || true; fi
  if [ -n "$TMP" ]; then rm -rf "$TMP"; fi
}

# Directory of this script, or nothing when bash reads it from a pipe. (Some versions of bash
# then report a placeholder name instead of none: the file must be this script.)
script_dir() {
  local src=${BASH_SOURCE[0]:-}
  if [ -n "$src" ] && [ -f "$src" ] && grep -q -F "$INSTALLER_MARK" "$src" 2> /dev/null; then
    (cd "$(dirname "$src")" && pwd)
  fi
}

bundle_id() {
  /usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$1/Contents/Info.plist" 2> /dev/null || true
}

bundle_version() {
  /usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$1/Contents/Info.plist" 2> /dev/null || true
}

# $1 quoted for /bin/sh.
quote() {
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}

check_app() {
  [ -f "$1/Contents/MacOS/bsnes-rs" ] && [ -x "$1/Contents/MacOS/bsnes-rs" ] \
    || die "$1 is not a bsnes-rs application"
  [ "$(bundle_id "$1")" = "$BUNDLE_ID" ] || die "$1 is not a bsnes-rs application"
  codesign --verify --strict "$1" 2> /dev/null \
    || die "$1 fails its code signature check (damaged or changed after it was built)"
}

# Downloads release $1 (the latest when empty), checks it and sets SRC_APP.
download_release() {
  local version=$1 base=$RELEASES_URL latest name want got
  local -a fetch
  command -v curl > /dev/null 2>&1 || die "curl not found"
  fetch=(curl --fail --silent --show-error --location --retry 2 --proto '=https' --tlsv1.2)
  if [ -n "${BSNES_RS_RELEASES_URL:-}" ]; then
    # For testing against a local server.
    base=${BSNES_RS_RELEASES_URL%/}
    fetch=(curl --fail --silent --show-error --location)
    say "Using the releases at $base"
  fi

  if [ -z "$version" ]; then
    latest=$("${fetch[@]}" --head --output /dev/null --write-out '%{url_effective}' "$base/latest") \
      || die "cannot reach $base"
    case "$latest" in
      */tag/v*) version=${latest##*/tag/v} ;;
      *) die "no release found at $base" ;;
    esac
  fi
  version=${version#v}
  case "$version" in
    [0-9]*) ;;
    *) die "not a release version: $version" ;;
  esac
  case "$version" in
    *[!0-9A-Za-z.+-]*) die "not a release version: $version" ;;
  esac

  name="bsnes-rs-$version-macos-arm64"
  say "Downloading $name.zip"
  "${fetch[@]}" --output "$TMP/$name.zip" "$base/download/v$version/$name.zip" \
    || die "cannot download $base/download/v$version/$name.zip"
  "${fetch[@]}" --output "$TMP/SHA256SUMS" "$base/download/v$version/SHA256SUMS" \
    || die "cannot download $base/download/v$version/SHA256SUMS"

  want=$(awk -v n="$name.zip" '{ f = $2; sub(/^\*/, "", f); if (f == n) { print $1; exit } }' "$TMP/SHA256SUMS")
  [ -n "$want" ] || die "SHA256SUMS has no entry for $name.zip"
  got=$(shasum -a 256 "$TMP/$name.zip" | awk '{ print $1 }')
  [ "$want" = "$got" ] || die "checksum mismatch for $name.zip: expected $want, got $got"
  say "Checksum matches SHA256SUMS"

  mkdir "$TMP/unpacked"
  ditto -x -k "$TMP/$name.zip" "$TMP/unpacked" || die "cannot unpack $name.zip"
  SRC_APP="$TMP/unpacked/$name/$APP_NAME"
  [ -d "$SRC_APP" ] || die "$name.zip does not contain $name/$APP_NAME"
}

# Builds the checkout at $1 and sets SRC_APP.
build_from_source() {
  local root=$1 target commit
  [ -f "$root/Cargo.toml" ] && [ -d "$root/crates/bsnes" ] && [ -x "$root/scripts/make-app.sh" ] \
    || die "$root is not a bsnes-rs source checkout: use --download"
  command -v cargo > /dev/null 2>&1 \
    || die "cargo not found: install Rust (https://www.rust-lang.org/tools/install), or use --download"
  xcrun --find clang > /dev/null 2>&1 \
    || die "the Xcode Command Line Tools are needed to build: run 'xcode-select --install', or use --download"

  say "Building bsnes-rs from $root (a few minutes the first time)"
  (cd "$root" && cargo build --release --locked -p bsnes) || die "the build failed"

  target=${CARGO_TARGET_DIR:-target}
  case "$target" in
    /*) ;;
    *) target="$root/$target" ;;
  esac
  [ -x "$target/release/bsnes" ] || die "the build left no executable at $target/release/bsnes"

  commit=unknown
  if command -v git > /dev/null 2>&1 && commit=$(git -C "$root" rev-parse HEAD 2> /dev/null); then
    if [ -n "$(git -C "$root" status --porcelain 2> /dev/null)" ]; then commit="$commit (with local changes)"; fi
  else
    commit=unknown
  fi
  BSNES_RS_COMMIT=$commit "$root/scripts/make-app.sh" "$target/release/bsnes" "$TMP/built" > /dev/null \
    || die "cannot assemble the application"
  SRC_APP="$TMP/built/$APP_NAME"
}

# Copies SRC_APP into $1, replacing an earlier bsnes-rs there.
install_app() {
  local dir=$1 dest new old
  dest="$dir/$APP_NAME"
  new="$dir/.bsnes-rs.new.$$"
  old="$dir/.bsnes-rs.old.$$"

  if [ -e "$dest" ] || [ -L "$dest" ]; then
    [ -d "$dest" ] && [ ! -L "$dest" ] && [ "$(bundle_id "$dest")" = "$BUNDLE_ID" ] \
      || die "$dest exists and is not a bsnes-rs application: not replacing it"
  fi

  # From here on cleanup() undoes whatever is half done, also when the script is interrupted.
  rm -rf "$new" "$old"
  STAGE_NEW=$new
  STAGE_OLD=$old
  STAGE_DEST=$dest
  ditto "$SRC_APP" "$new" || die "cannot copy the application into $dir"
  if [ -d "$dest" ]; then
    mv "$dest" "$old" || die "cannot replace $dest"
  fi
  mv "$new" "$dest" || die "cannot install into $dir"
  STAGE_NEW=""
  if [ -d "$old" ]; then
    rm -rf "$old" || say "Note: the previous copy could not be removed, it is at $old"
  fi
  STAGE_OLD=""
  check_app "$dest"
}

# Writes the launcher $2/bsnes-rs for the application in $1. Sets LAUNCHER, empty if skipped.
install_launcher() {
  local dir=$1 bin=$2 exe tmp
  exe="$dir/$APP_NAME/Contents/MacOS/bsnes-rs"
  LAUNCHER="$bin/bsnes-rs"
  if [ -e "$LAUNCHER" ] || [ -L "$LAUNCHER" ]; then
    if [ -L "$LAUNCHER" ] || [ ! -f "$LAUNCHER" ] || ! grep -q -F "$LAUNCHER_MARK" "$LAUNCHER" 2> /dev/null; then
      say "Note: $LAUNCHER already exists and was not written by this installer; it is left alone."
      say "      Use --bin-dir to put the launcher somewhere else."
      LAUNCHER=""
      return 0
    fi
  fi
  tmp="$bin/.bsnes-rs.launcher.$$"
  STAGE_LAUNCHER=$tmp
  # The application is in place by now, so a launcher that cannot be written is reported and
  # the installation still ends with its summary.
  if ! {
    printf '#!/bin/sh\n'
    printf '%s: starts the application install.sh put in place. uninstall.sh removes this file.\n' "$LAUNCHER_MARK"
    printf 'exec %s "$@"\n' "$(quote "$exe")"
  } 2> /dev/null > "$tmp" || ! chmod 755 "$tmp" || ! mv "$tmp" "$LAUNCHER"; then
    rm -f "$tmp" || true
    STAGE_LAUNCHER=""
    say "Note: the launcher $LAUNCHER could not be written. The application itself is installed."
    LAUNCHER=""
    return 0
  fi
  STAGE_LAUNCHER=""
}

main() {
  local want_source=0 want_download=0 version="" app_dir="" bin_dir="" cli=1 mode dir remove

  while [ $# -gt 0 ]; do
    case "$1" in
      --download) want_download=1 ;;
      --source) want_source=1 ;;
      --version)
        [ $# -ge 2 ] || die "--version needs a release number, for example 0.1.0"
        version=$2
        want_download=1
        shift
        ;;
      --version=*)
        version=${1#*=}
        want_download=1
        ;;
      --app-dir)
        [ $# -ge 2 ] || die "--app-dir needs a folder"
        app_dir=$2
        shift
        ;;
      --app-dir=*) app_dir=${1#*=} ;;
      --bin-dir)
        [ $# -ge 2 ] || die "--bin-dir needs a folder"
        bin_dir=$2
        shift
        ;;
      --bin-dir=*) bin_dir=${1#*=} ;;
      --no-cli) cli=0 ;;
      -h | --help)
        usage
        exit 0
        ;;
      *) die "unknown option: $1 (see --help)" ;;
    esac
    shift
  done
  if [ "$want_source" -eq 1 ] && [ "$want_download" -eq 1 ]; then
    die "--source cannot be combined with --download or --version"
  fi

  [ "$(uname -s)" = Darwin ] || die "bsnes-rs runs on macOS only"
  [ "$(sysctl -n hw.optional.arm64 2> /dev/null || echo 0)" = 1 ] \
    || die "bsnes-rs needs a Mac with Apple Silicon"
  [ -n "${HOME:-}" ] || die "HOME is not set"
  for tool in codesign ditto shasum awk sed; do
    command -v "$tool" > /dev/null 2>&1 || die "$tool not found"
  done
  if [ -z "$app_dir" ]; then app_dir="$HOME/Applications"; fi
  if [ -z "$bin_dir" ]; then bin_dir="$HOME/.local/bin"; fi

  dir=$(script_dir)
  if [ "$want_download" -eq 1 ]; then
    mode=download
  elif [ "$want_source" -eq 1 ]; then
    [ -n "$dir" ] || die "--source needs the script to be run from a source checkout"
    mode=source
  elif [ -n "$dir" ] && [ -d "$dir/$APP_NAME" ]; then
    mode=archive
  elif [ -n "$dir" ] && [ -f "$dir/../Cargo.toml" ] && [ -d "$dir/../crates/bsnes" ]; then
    mode=source
  else
    mode=download
  fi

  TMP=$(mktemp -d "${TMPDIR:-/tmp}/bsnes-rs-install.XXXXXX") || die "cannot create a temporary folder"
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP

  case "$mode" in
    archive) SRC_APP="$dir/$APP_NAME" ;;
    source) build_from_source "$(cd "$dir/.." && pwd)" ;;
    download) download_release "$version" ;;
  esac
  check_app "$SRC_APP"

  # Both folders are made sure of before anything is installed into either.
  mkdir -p "$app_dir" || die "cannot create $app_dir"
  app_dir=$(cd "$app_dir" && pwd)
  [ -w "$app_dir" ] || die "$app_dir is not writable: choose another folder with --app-dir"
  if [ "$cli" -eq 1 ]; then
    mkdir -p "$bin_dir" || die "cannot create $bin_dir: choose another folder with --bin-dir, or pass --no-cli"
    bin_dir=$(cd "$bin_dir" && pwd)
    [ -w "$bin_dir" ] || die "$bin_dir is not writable: choose another folder with --bin-dir, or pass --no-cli"
  fi

  install_app "$app_dir"
  LAUNCHER=""
  if [ "$cli" -eq 1 ]; then
    install_launcher "$app_dir" "$bin_dir"
  fi

  say ""
  say "Installed bsnes-rs $(bundle_version "$app_dir/$APP_NAME")"
  say "  application: $app_dir/$APP_NAME"
  if [ -n "$LAUNCHER" ]; then
    say "  launcher:    $LAUNCHER"
    case ":$PATH:" in
      *":$bin_dir:"*) ;;
      *)
        say ""
        say "$bin_dir is not on your PATH. To use the bsnes-rs command, add this line to ~/.zprofile:"
        say "  export PATH=$(quote "$bin_dir"):\"\$PATH\""
        ;;
    esac
  fi
  if xattr -p com.apple.quarantine "$app_dir/$APP_NAME" > /dev/null 2>&1; then
    say ""
    say "This copy was downloaded with a browser, so macOS will stop it the first time it is"
    say "opened: bsnes-rs is not notarized by Apple. To allow it, try to open it once, then use"
    say "System Settings > Privacy & Security > Open Anyway."
  fi
  say ""
  say "No game starts until you supply the console's boot ROM (ipl.rom, 64 bytes), which bsnes-rs"
  say "does not include: see \"Boot ROMs\" in $app_dir/$APP_NAME/Contents/Resources/README.md"
  say ""
  say "Licences and credits: $app_dir/$APP_NAME/Contents/Resources/NOTICE.md"
  remove="bash $(quote "$app_dir/$APP_NAME/Contents/Resources/uninstall.sh")"
  if [ -n "$LAUNCHER" ] && [ "$bin_dir" != "$HOME/.local/bin" ]; then
    # uninstall.sh looks in ~/.local/bin and on the PATH: tell it about any other folder.
    remove="$remove --bin-dir $(quote "$bin_dir")"
  fi
  say "To remove it: $remove"
}

main "$@"
