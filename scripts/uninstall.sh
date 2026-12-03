#!/bin/bash
# Remove bsnes-rs. Run with --help for the options.
#
# Removes what scripts/install.sh put in place: bsnes-rs.app and the `bsnes-rs` launcher.
# Only things it can identify as bsnes-rs are touched (the application by its bundle
# identifier, the launcher by the marker line install.sh writes into it), and the list is
# shown for confirmation first.
#
# Everything runs inside main(), called on the last line: the script may be removing the
# application folder it is stored in.
set -euo pipefail
unset CDPATH

BUNDLE_ID="io.github.raphaelpanta.bsnes-rs"
APP_NAME="bsnes-rs.app"
LAUNCHER_MARK="# bsnes-rs launcher"

APPS=()
FILES=()
STATE=()

usage() {
  cat <<'EOF'
usage: uninstall.sh [options]

Removes bsnes-rs.app and the `bsnes-rs` launcher written by install.sh. The settings are kept
unless --purge is given. Games, save files, states, cheats and screenshots are never touched:
they are next to your games or in the folders set under Settings > Paths. Nor are the boot ROM
and firmware files you put in ~/Library/Application Support/bsnes-rs/Firmware.

options:
  --app-dir DIR   folder that holds bsnes-rs.app (default: the application this script is
                  stored in, otherwise ~/Applications and /Applications)
  --bin-dir DIR   folder that holds the launcher (default: ~/.local/bin and wherever
                  bsnes-rs is found on the PATH)
  --purge         also remove the settings file (~/Library/Application Support/bsnes-rs)
                  and what macOS keeps for the application (window state, preferences,
                  caches, compiled shaders)
  --dry-run       show what would be removed, remove nothing
  -y, --yes       do not ask for confirmation
  -h, --help      show this help
EOF
}

say() { printf '%s\n' "$*"; }
die() {
  printf 'uninstall: %s\n' "$*" >&2
  exit 1
}

script_dir() {
  local src=${BASH_SOURCE[0]:-}
  if [ -n "$src" ] && [ -f "$src" ]; then
    (cd "$(dirname "$src")" && pwd -P)
  fi
}

bundle_id() {
  /usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$1/Contents/Info.plist" 2> /dev/null || true
}

# Adds $1 to APPS if it is a bsnes-rs application (and not listed yet).
add_app() {
  local app=$1 seen
  [ -d "$app" ] && [ ! -L "$app" ] || return 0
  if [ "$(bundle_id "$app")" != "$BUNDLE_ID" ]; then
    say "Skipping $app: it is not a bsnes-rs application."
    return 0
  fi
  app="$(cd "$(dirname "$app")" && pwd -P)/$APP_NAME"
  if [ "${#APPS[@]}" -gt 0 ]; then
    for seen in "${APPS[@]}"; do
      if [ "$seen" = "$app" ]; then return 0; fi
    done
  fi
  APPS+=("$app")
}

# Adds $1 to FILES if it is a launcher written by install.sh (and not listed yet).
add_launcher() {
  local file=$1 seen
  [ -e "$file" ] || [ -L "$file" ] || return 0
  if [ -L "$file" ] || [ ! -f "$file" ] || ! grep -q -F "$LAUNCHER_MARK" "$file" 2> /dev/null; then
    say "Skipping $file: it was not written by the bsnes-rs installer."
    return 0
  fi
  file="$(cd "$(dirname "$file")" && pwd -P)/bsnes-rs"
  if [ "${#FILES[@]}" -gt 0 ]; then
    for seen in "${FILES[@]}"; do
      if [ "$seen" = "$file" ]; then return 0; fi
    done
  fi
  FILES+=("$file")
}

# After --purge has removed the settings file: removes the settings folder, and the Firmware
# folder in it, if nothing is left in them. Files in Firmware are the user's own and stay.
tidy_settings_dir() {
  local dir=$1
  [ -d "$dir" ] && [ ! -L "$dir" ] || return 0
  if [ -d "$dir/Firmware" ] && [ ! -L "$dir/Firmware" ]; then
    rm -f "$dir/Firmware/.DS_Store" 2> /dev/null || true
    rmdir "$dir/Firmware" 2> /dev/null || true
  fi
  rm -f "$dir/.DS_Store" 2> /dev/null || true
  if ! rmdir "$dir" 2> /dev/null; then
    if [ -e "$dir/Firmware" ]; then
      say "Kept: $dir/Firmware (the boot ROM and firmware files you put there)"
    else
      say "Left in place (not empty): $dir"
    fi
  fi
}

confirm() {
  local answer=""
  if ! { : > /dev/tty; } 2> /dev/null; then
    die "there is no terminal to ask for confirmation: run again with --yes"
  fi
  printf 'Remove these? [y/N] ' > /dev/tty
  read -r answer < /dev/tty || answer=""
  case "$answer" in
    y | Y | yes | YES | Yes) return 0 ;;
    *) return 1 ;;
  esac
}

main() {
  local app_dir="" bin_dir="" purge=0 dry_run=0 yes=0 dir found item failed=0
  local settings_dir settings_file shader_cache=""

  while [ $# -gt 0 ]; do
    case "$1" in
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
      --purge) purge=1 ;;
      --dry-run) dry_run=1 ;;
      -y | --yes) yes=1 ;;
      -h | --help)
        usage
        exit 0
        ;;
      *) die "unknown option: $1 (see --help)" ;;
    esac
    shift
  done
  [ -n "${HOME:-}" ] || die "HOME is not set"

  # The application.
  if [ -n "$app_dir" ]; then
    add_app "$app_dir/$APP_NAME"
  else
    dir=$(script_dir)
    case "$dir" in
      */"$APP_NAME"/Contents/Resources)
        add_app "${dir%/Contents/Resources}"
        ;;
      *)
        add_app "$HOME/Applications/$APP_NAME"
        add_app "/Applications/$APP_NAME"
        ;;
    esac
  fi

  # The launcher.
  if [ -n "$bin_dir" ]; then
    add_launcher "$bin_dir/bsnes-rs"
  else
    add_launcher "$HOME/.local/bin/bsnes-rs"
    found=$(command -v bsnes-rs 2> /dev/null || true)
    case "$found" in
      /*) add_launcher "$found" ;;
    esac
  fi

  # Settings and per-application state, with --purge.
  settings_dir="$HOME/Library/Application Support/bsnes-rs"
  settings_file="$settings_dir/settings.bml"
  if [ "$purge" -eq 1 ]; then
    if [ -f "$settings_file" ] && [ ! -L "$settings_file" ]; then FILES+=("$settings_file"); fi
    for item in \
      "$HOME/Library/Saved Application State/$BUNDLE_ID.savedState" \
      "$HOME/Library/Preferences/$BUNDLE_ID.plist" \
      "$HOME/Library/Caches/$BUNDLE_ID" \
      "$HOME/Library/HTTPStorages/$BUNDLE_ID"; do
      if [ -e "$item" ] && [ ! -L "$item" ]; then STATE+=("$item"); fi
    done
    # The shaders macOS compiled for the application are in the user's cache folder.
    shader_cache=$(getconf DARWIN_USER_CACHE_DIR 2> /dev/null || true)
    case "$shader_cache" in
      /*) shader_cache="${shader_cache%/}/$BUNDLE_ID" ;;
      *) shader_cache="" ;;
    esac
    if [ -n "$shader_cache" ] && [ -d "$shader_cache" ] && [ ! -L "$shader_cache" ]; then STATE+=("$shader_cache"); fi
  fi

  if [ "${#APPS[@]}" -eq 0 ] && [ "${#FILES[@]}" -eq 0 ] && [ "${#STATE[@]}" -eq 0 ]; then
    say "Nothing to remove: no bsnes-rs installation was found."
    if [ "$purge" -eq 0 ] && [ -f "$settings_file" ]; then
      say "The settings are still at $settings_file (remove them with --purge)."
    fi
    if [ "$purge" -eq 1 ] && [ "$dry_run" -eq 0 ]; then tidy_settings_dir "$settings_dir"; fi
    exit 0
  fi

  say "To be removed:"
  if [ "${#APPS[@]}" -gt 0 ]; then
    for item in "${APPS[@]}"; do say "  $item"; done
  fi
  if [ "${#FILES[@]}" -gt 0 ]; then
    for item in "${FILES[@]}"; do say "  $item"; done
  fi
  if [ "${#STATE[@]}" -gt 0 ]; then
    for item in "${STATE[@]}"; do say "  $item"; done
  fi
  if [ "$purge" -eq 0 ] && [ -f "$settings_file" ]; then
    say "Kept: $settings_file (remove it with --purge)"
  fi

  if [ "$dry_run" -eq 1 ]; then
    say "Dry run: nothing was removed."
    exit 0
  fi
  if [ "$purge" -eq 1 ] && pgrep -x bsnes-rs > /dev/null 2>&1; then
    die "bsnes-rs is running: quit it first (it writes its settings when it quits)"
  fi
  if [ "$yes" -eq 0 ] && ! confirm; then
    say "Nothing was removed."
    exit 1
  fi

  if [ "${#APPS[@]}" -gt 0 ]; then
    for item in "${APPS[@]}"; do
      # Checked again right before removing: a bsnes-rs application folder, nothing else.
      if [ "${item##*/}" = "$APP_NAME" ] && [ -d "$item" ] && [ ! -L "$item" ] && [ "$(bundle_id "$item")" = "$BUNDLE_ID" ]; then
        if rm -rf "$item" 2> /dev/null; then
          say "Removed $item"
        else
          say "Could not remove $item: move it to the Trash from the Finder instead."
          failed=1
        fi
      fi
    done
  fi
  if [ "${#FILES[@]}" -gt 0 ]; then
    for item in "${FILES[@]}"; do
      if [ -f "$item" ] && [ ! -L "$item" ]; then
        if rm -f "$item" 2> /dev/null; then
          say "Removed $item"
        else
          say "Could not remove $item"
          failed=1
        fi
      fi
    done
  fi
  if [ "${#STATE[@]}" -gt 0 ]; then
    for item in "${STATE[@]}"; do
      case "$item" in
        "$HOME/Library/"*"/$BUNDLE_ID" | "$HOME/Library/"*"/$BUNDLE_ID".* | "${shader_cache:-/nonexistent}")
          if rm -rf "$item" 2> /dev/null; then
            say "Removed $item"
          else
            say "Could not remove $item"
            failed=1
          fi
          ;;
      esac
    done
  fi
  # Only empty folders are removed: anything else in them is not ours to delete.
  if [ "$purge" -eq 1 ]; then tidy_settings_dir "$settings_dir"; fi

  if [ "$failed" -ne 0 ]; then exit 1; fi
  say "bsnes-rs was removed."
}

main "$@"
