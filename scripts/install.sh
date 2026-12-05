#!/usr/bin/env bash
# GlassDock installer (works both from a precompiled release .tar.gz and from the git repository).
#
# It never touches your Hyprland configuration unless you pass --autostart.
#
#   ./install.sh                         install from a release archive into ~/.local
#   ./scripts/install.sh                 build from source + install into ~/.local
#   ./install.sh --autostart             ... and add `exec-once = glassdock-launch` to hyprland.conf
#   ./install.sh --prefix /usr/local     (needs write access to the prefix)
#   ./scripts/install.sh --no-build      reuse an existing target/release/glassdock
#
# Installed files:
#   <prefix>/bin/glassdock                                      the dock & settings binary
#   <prefix>/bin/glassdock-launch                               supervisor (use this in exec-once)
#   <prefix>/bin/glassdockctl                                   control tool
#   <prefix>/share/glassdock/                                   examples (Hyprland snippet, pinned.json)
#   <prefix>/share/applications/glassdock-settings.desktop      desktop app entry ("GlassDock Settings")
#   <prefix>/share/icons/hicolor/{scalable,*x*}/apps/glassdock.* app logo (SVG + PNG sizes)

set -euo pipefail

prefix="${HOME}/.local"
do_build=1
autostart=0
hypr_conf="${XDG_CONFIG_HOME:-$HOME/.config}/hypr/hyprland.conf"

usage() { sed -n '2,18p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }
info()  { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
warn()  { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die()   { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

while [ "$#" -gt 0 ]; do
    case "$1" in
        --prefix)      [ "$#" -ge 2 ] || die "--prefix needs a directory"; prefix="$2"; shift 2 ;;
        --no-build)    do_build=0; shift ;;
        --autostart)   autostart=1; shift ;;
        --hypr-conf)   [ "$#" -ge 2 ] || die "--hypr-conf needs a file"; hypr_conf="$2"; shift 2 ;;
        -h|--help)     usage; exit 0 ;;
        *)             usage >&2; die "unknown option: $1" ;;
    esac
done

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
if [ -f "$script_dir/Cargo.toml" ]; then
    repo="$script_dir"
elif [ -f "$script_dir/../Cargo.toml" ]; then
    repo="$(cd "$script_dir/.." && pwd)"
else
    repo="$script_dir"
fi
case "$prefix" in /*) ;; *) prefix="$PWD/$prefix" ;; esac   # absolute, before we change directory
cd "$repo"

prebuilt=0
if [ -x "$repo/bin/glassdock" ] && [ ! -f "$repo/Cargo.toml" ]; then
    prebuilt=1
fi

# sanity checks
if [ "$prebuilt" -eq 0 ] && [ "$do_build" -eq 1 ]; then
    command -v cargo >/dev/null 2>&1 || die "cargo not found. Install Rust: https://rustup.rs"
fi

ld_cache="$( (ldconfig -p 2>/dev/null || /sbin/ldconfig -p 2>/dev/null) || true)"
check_lib() {
    # Not `ldconfig -p | grep -q`: grep exits early, and with pipefail that reads as a failure.
    case "$ld_cache" in
        *"$1"*) ;;
        *) warn "runtime library $1 not found ($2)" ;;
    esac
}
check_lib libEGL.so.1         "install your distribution's libegl / mesa packages"
check_lib libwayland-egl.so.1 "install libwayland-egl1 (Debian/Ubuntu) or wayland (Arch)"
command -v rofi    >/dev/null 2>&1 || warn "rofi not found: the '+' button (add an app) will not work"
command -v gio     >/dev/null 2>&1 || warn "gio not found (libglib2.0-bin / glib2): apps cannot be launched from the dock"
command -v hyprctl >/dev/null 2>&1 || warn "hyprctl not found: GlassDock needs Hyprland to know about your windows"

# locate or build binaries
if [ "$prebuilt" -eq 1 ]; then
    bin="$repo/bin/glassdock"
    launch_src="$repo/bin/glassdock-launch"
    ctl_src="$repo/bin/glassdockctl"
else
    if [ "$do_build" -eq 1 ]; then
        info "Building (release)..."
        cargo build --release --locked
    fi
    bin="${CARGO_TARGET_DIR:-$repo/target}/release/glassdock"
    launch_src="$repo/scripts/glassdock-launch"
    ctl_src="$repo/scripts/glassdockctl"
fi
[ -x "$bin" ] || die "binary not found at $bin (build failed, or use a different CARGO_TARGET_DIR)"

# install
info "Installing into $prefix"
install -d "$prefix/bin" "$prefix/share/glassdock"
install -m 755 "$bin"                       "$prefix/bin/glassdock.new"
mv -f "$prefix/bin/glassdock.new"           "$prefix/bin/glassdock"
install -m 755 "$launch_src"                "$prefix/bin/glassdock-launch"
install -m 755 "$ctl_src"                   "$prefix/bin/glassdockctl"
install -m 644 config/hyprland.conf.example "$prefix/share/glassdock/hyprland.conf.example"
install -m 644 config/pinned.example.json   "$prefix/share/glassdock/pinned.example.json"

# The settings app: a launcher entry (so it shows up in rofi, app menus, the dock's "+" picker, ...) and its icons.
install -d "$prefix/share/applications" "$prefix/share/icons/hicolor/scalable/apps"
# Exec= needs quoting rules of the Desktop Entry spec: `%` is doubled, a path with spaces or shell
# characters is double-quoted, and characters that cannot be expressed safely are refused.
exec_bin="$prefix/bin/glassdock"
case "$exec_bin" in
    *[\"\`\$\\]*) die "the prefix may not contain a double quote, a backtick, \$ or a backslash" ;;
esac
exec_bin="${exec_bin//%/%%}"
case "$exec_bin" in
    *[[:space:]\'\<\>\~\|\&\;\*\?\#\(\)]*) exec_bin="\"$exec_bin\"" ;;
esac
# Plain string surgery (no sed/${//}) so `&` and `\` in the path are never special.
while IFS= read -r line || [ -n "$line" ]; do
    if [[ "$line" == *@BIN@* ]]; then
        line="${line%%@BIN@*}${exec_bin}${line#*@BIN@}"
    fi
    printf '%s\n' "$line"
done < share/applications/glassdock-settings.desktop > "$prefix/share/applications/glassdock-settings.desktop"
chmod 644 "$prefix/share/applications/glassdock-settings.desktop"

install -m 644 share/icons/hicolor/scalable/apps/glassdock.svg "$prefix/share/icons/hicolor/scalable/apps/glassdock.svg"
for sz in 16 24 32 48 64 128 256 512; do
    png_src="share/icons/hicolor/${sz}x${sz}/apps/glassdock.png"
    if [ -f "$png_src" ]; then
        install -d "$prefix/share/icons/hicolor/${sz}x${sz}/apps"
        install -m 644 "$png_src" "$prefix/share/icons/hicolor/${sz}x${sz}/apps/glassdock.png"
    fi
done

# Refresh desktop and icon caches so "GlassDock Settings" appears with its logo immediately.
if [ ! -f "$prefix/share/icons/hicolor/index.theme" ] && [ -f /usr/share/icons/hicolor/index.theme ]; then
    install -m 644 /usr/share/icons/hicolor/index.theme "$prefix/share/icons/hicolor/index.theme"
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$prefix/share/icons/hicolor" >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true
fi
touch "$prefix/share/applications" "$prefix/share/icons/hicolor" 2>/dev/null || true

case ":${XDG_DATA_DIRS:-/usr/local/share:/usr/share}:${XDG_DATA_HOME:-$HOME/.local/share}:" in
    *":$prefix/share:"*) ;;
    *) warn "$prefix/share is not in XDG_DATA_DIRS: launchers will not list \"GlassDock Settings\" (run \`glassdock settings\` instead)" ;;
esac

case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) warn "$prefix/bin is not in your PATH; use absolute paths in hyprland.conf or add it to PATH" ;;
esac

# optional autostart
launch="$prefix/bin/glassdock-launch"
line="exec-once = $launch"
if [ "$autostart" -eq 1 ]; then
    [ -f "$hypr_conf" ] || die "Hyprland config not found: $hypr_conf (use --hypr-conf)"
    if grep -qE '^[[:space:]]*exec-once[[:space:]]*=.*glassdock-launch' "$hypr_conf"; then
        info "Autostart is already configured in $hypr_conf"
    else
        backup="$hypr_conf.glassdock-backup-$(date +%Y%m%d-%H%M%S)"
        cp -p "$hypr_conf" "$backup"
        printf '\n# GlassDock (added by install.sh)\n%s\n' "$line" >> "$hypr_conf"
        info "Added autostart to $hypr_conf (backup: $backup)"
    fi
fi

cat <<EOF

Done.

Start it now (from inside your Hyprland session):
    $launch &

Start it with Hyprland - add this line to your hyprland.conf (or re-run with --autostart):
    $line

Settings: open "GlassDock Settings" from your app launcher, right-click the "+" button of the dock, or run
    $prefix/bin/glassdock settings

More options (monitor layout, minimize keybinds, ...): $prefix/share/glassdock/hyprland.conf.example
EOF
