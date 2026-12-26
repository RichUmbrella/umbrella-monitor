#!/usr/bin/env bash
# Remove Umbrella Monitor. Settings and recordings stay unless you pass --purge.
set -euo pipefail
PREFIX="${PREFIX:-$HOME/.local}"
rm -f "$PREFIX/bin/umbrella-monitor" \
      "$PREFIX/share/applications/umbrella-monitor.desktop" \
      "$PREFIX/share/icons/hicolor/scalable/apps/umbrella-monitor.svg" \
      "$PREFIX/share/icons/hicolor/256x256/apps/umbrella-monitor.png" \
      "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/umbrella-monitor.desktop"
rm -rf "$PREFIX/share/umbrella-monitor/profiles"
if [ "${1:-}" = "--purge" ]; then
    rm -rf "${XDG_CONFIG_HOME:-$HOME/.config}/umbrella-monitor" "${XDG_DATA_HOME:-$HOME/.local/share}/umbrella-monitor"
    echo "Removed, including settings and recordings."
else
    echo "Removed. Settings and recordings were kept; run with --purge to delete them too."
fi
