#!/usr/bin/env bash
# Build one portable file: dist/Umbrella_Monitor-<version>-x86_64.AppImage
# It runs on systems whose glibc is at least as new as the one here, so build on the
# oldest distribution you want to support.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
CACHE=.cache/appimage
APPDIR=target/AppDir
OUT="dist/Umbrella_Monitor-$VERSION-x86_64.AppImage"

# This file is meant for sharing, so the builder's folder names are left out of it.
RUSTFLAGS="--remap-path-prefix=$HOME=/build" cargo build --release --locked --target-dir target/portable
BIN=target/portable/release/umbrella-monitor
rm -rf "$APPDIR"
install -Dm755 "$BIN" "$APPDIR/usr/bin/umbrella-monitor"
install -Dm644 packaging/umbrella-monitor.desktop "$APPDIR/umbrella-monitor.desktop"
install -Dm644 packaging/umbrella-monitor.png "$APPDIR/umbrella-monitor.png"
install -Dm644 packaging/umbrella-monitor.desktop "$APPDIR/usr/share/applications/umbrella-monitor.desktop"
install -Dm644 packaging/umbrella-monitor.png "$APPDIR/usr/share/icons/hicolor/256x256/apps/umbrella-monitor.png"
ln -s umbrella-monitor.png "$APPDIR/.DirIcon"
ln -s usr/bin/umbrella-monitor "$APPDIR/AppRun"

mkdir -p "$CACHE" dist
get() { [ -s "$CACHE/$1" ] || curl -fL --retry 3 -o "$CACHE/$1" "$2"; }
get appimagetool-x86_64.AppImage https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
get runtime-x86_64 https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64
chmod +x "$CACHE/appimagetool-x86_64.AppImage"
ARCH=x86_64 "$CACHE/appimagetool-x86_64.AppImage" --appimage-extract-and-run --runtime-file "$CACHE/runtime-x86_64" "$APPDIR" "$OUT"
echo "$OUT needs glibc $(objdump -T "$BIN" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1 | cut -d_ -f2) or newer"
