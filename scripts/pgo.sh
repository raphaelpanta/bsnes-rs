#!/bin/bash
# Profile-guided release build (macOS arm64).
#
#   scripts/pgo.sh [ROM ...]
#
# Builds an instrumented bsnes, runs it headless over the given ROMs (fast and accurate PPU),
# then rebuilds with the collected profile. The result is target/pgo/release/bsnes; the normal
# `cargo build --release` output is left alone.
#
# The profile only helps code the workload runs: pass ROMs that cover what you play, including
# coprocessor games (SuperFX, SA-1, DSP-n). Without arguments it uses a few test ROMs from
# testdata/peterlemon. Needs an llvm-profdata of the same LLVM version as rustc
# (`rustc -vV`): Homebrew `llvm`, or `rustup component add llvm-tools`.
set -euo pipefail
cd "$(dirname "$0")/.."

FRAMES=${FRAMES:-3000}
TARGET=${TARGET:-target/pgo}
DATA=$PWD/$TARGET/profiles

profdata=${LLVM_PROFDATA:-}
if [ -z "$profdata" ]; then
  for c in "$(rustc --print sysroot)"/lib/rustlib/*/bin/llvm-profdata /opt/homebrew/opt/llvm/bin/llvm-profdata /usr/local/opt/llvm/bin/llvm-profdata; do
    if [ -x "$c" ]; then profdata=$c; break; fi
  done
fi
if [ -z "$profdata" ]; then
  echo "llvm-profdata not found: install Homebrew llvm or set LLVM_PROFDATA" >&2
  exit 1
fi

roms=("$@")
if [ ${#roms[@]} -eq 0 ]; then
  t=testdata/peterlemon
  for r in PPU/Mode7/StarWars/StarWars.sfc PPU/Interlace/InterlaceRPG/InterlaceRPG.sfc \
           PPU/HDMA/RedSpaceHDMA/RedSpaceHDMA.sfc CHIP/GSU/8BPP/FillPoly/256x128/GSU8BPP256x128FillPoly.sfc; do
    if [ -f "$t/$r" ]; then roms+=("$t/$r"); fi
  done
fi
if [ ${#roms[@]} -eq 0 ]; then
  echo "no ROMs: pass some as arguments" >&2
  exit 1
fi

echo "== instrumented build"
rm -rf "$DATA"
RUSTFLAGS="-Cprofile-generate=$DATA" cargo build --release -p bsnes --target-dir "$TARGET/gen"

echo "== workload: ${#roms[@]} ROMs x 2 PPUs, $FRAMES frames each"
for rom in "${roms[@]}"; do
  "$TARGET/gen/release/bsnes" --headless --frames "$FRAMES" "$rom"
  "$TARGET/gen/release/bsnes" --headless --frames "$FRAMES" --accurate-ppu "$rom"
done

"$profdata" merge -o "$DATA/merged.profdata" "$DATA"

echo "== optimized build"
RUSTFLAGS="-Cprofile-use=$DATA/merged.profdata" cargo build --release -p bsnes --target-dir "$TARGET"
echo "built $TARGET/release/bsnes"
