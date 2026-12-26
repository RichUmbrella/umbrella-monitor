#!/usr/bin/env bash
# Build and install Umbrella Monitor for the current user. Needs no administrator rights.
#   scripts/install.sh              into ~/.local
#   PREFIX=/usr/local scripts/install.sh
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
PREFIX="${PREFIX:-$HOME/.local}"

cargo build --release --locked
install -Dm755 target/release/umbrella-monitor "$PREFIX/bin/umbrella-monitor"
install -Dm644 packaging/umbrella-monitor.svg "$PREFIX/share/icons/hicolor/scalable/apps/umbrella-monitor.svg"
install -Dm644 packaging/umbrella-monitor.png "$PREFIX/share/icons/hicolor/256x256/apps/umbrella-monitor.png"
# A full path, because ~/.local/bin is not in every desktop's search path.
mkdir -p "$PREFIX/share/applications"
sed "s|^Exec=.*|Exec=\"$PREFIX/bin/umbrella-monitor\"|" packaging/umbrella-monitor.desktop > "$PREFIX/share/applications/umbrella-monitor.desktop"
for f in profiles/*.json; do install -Dm644 "$f" "$PREFIX/share/umbrella-monitor/profiles/$(basename "$f")"; done

command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
echo "Installed. Open Umbrella Monitor from the application launcher, or run $PREFIX/bin/umbrella-monitor"
