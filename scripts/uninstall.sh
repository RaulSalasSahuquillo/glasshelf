#!/usr/bin/env bash
# GlassDock uninstaller. Removes the installed binaries, desktop entries, icons and examples.
#
#   ./uninstall.sh                  remove from ~/.local
#   ./uninstall.sh --prefix /usr/local
#   ./uninstall.sh --purge          also delete your data: ~/.config/glassdock (settings,
#                                   pinned apps) and ~/.local/state/glassdock (usage history)
#
# It does not edit hyprland.conf: remove any `exec-once = ...glassdock-launch` line yourself.

set -euo pipefail

prefix="${HOME}/.local"
purge=0

while [ "$#" -gt 0 ]; do
    case "$1" in
        --prefix) [ "$#" -ge 2 ] || { echo "--prefix needs a directory" >&2; exit 1; }; prefix="$2"; shift 2 ;;
        --purge)  purge=1; shift ;;
        -h|--help) sed -n '2,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 1 ;;
    esac
done

if command -v glassdockctl >/dev/null 2>&1; then
    glassdockctl quit >/dev/null 2>&1 || true
fi

rm -f "$prefix/bin/glassdock" "$prefix/bin/glassdock-launch" "$prefix/bin/glassdockctl"
rm -rf "$prefix/share/glassdock"
rm -f "$prefix/share/applications/glassdock.desktop" "$prefix/share/applications/glassdock-settings.desktop"
rm -f "$prefix/share/icons/hicolor/scalable/apps/glassdock.svg"
for sz in 16 24 32 48 64 128 256 512; do
    rm -f "$prefix/share/icons/hicolor/${sz}x${sz}/apps/glassdock.png"
done

autostart_file="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/glassdock.desktop"
if [ -f "$autostart_file" ]; then
    rm -f "$autostart_file"
    echo "Removed autostart entry $autostart_file"
fi

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$prefix/share/icons/hicolor" >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true
fi

echo "Removed GlassDock from $prefix"

if [ "$purge" -eq 1 ]; then
    cfg="${XDG_CONFIG_HOME:-$HOME/.config}/glassdock"
    rm -rf "$cfg"
    echo "Deleted $cfg"
    state="${XDG_STATE_HOME:-$HOME/.local/state}/glassdock"
    rm -rf "$state"
    echo "Deleted $state"
fi

echo "If you added 'exec-once = ...glassdock-launch' to hyprland.conf (or installed the GNOME extension), remove it manually if no longer needed."
