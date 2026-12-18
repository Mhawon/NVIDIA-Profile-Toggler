#!/usr/bin/env bash
# Builds the Windows release into dist/, then removes the (multi-GB) Cargo build directory.
# Nothing is cleaned if the build fails.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

usage="Usage: scripts/build-release.sh [--keep-cache]
  --keep-cache  keep target/ so that the next build is faster"

keep_cache=false
for arg in "$@"; do
    case "$arg" in
        --keep-cache) keep_cache=true ;;
        -h|--help) echo "$usage"; exit 0 ;;
        *) echo "Unknown argument: $arg" >&2; echo "$usage" >&2; exit 2 ;;
    esac
done

win_target=x86_64-pc-windows-gnu
exe=nvidia-profile-toggler.exe
target_dir="$PWD/target"

cargo build --release --locked --target "$win_target" --target-dir "$target_dir" -p nvidia-profile-toggler

# Copy then rename, so that dist/ never holds a partial executable.
mkdir -p dist
cp "$target_dir/$win_target/release/$exe" "dist/$exe.tmp"
mv -f "dist/$exe.tmp" "dist/$exe"

if [ "$keep_cache" = false ]; then
    cargo clean --target-dir "$target_dir"
fi

du -h "dist/$exe"
