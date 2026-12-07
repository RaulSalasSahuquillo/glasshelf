#!/usr/bin/env bash
# GlassDock installer (works both from a precompiled release .tar.gz and from the git repository).
#
# It never touches your desktop/compositor configuration unless you pass --autostart.
#
#   ./install.sh                         install from a release archive into ~/.local
#   ./scripts/install.sh                 build from source + install into ~/.local
#   ./install.sh --lang en|es            skip the language prompt and use English or Spanish
#   ./install.sh --autostart             configure autostart (XDG autostart or hyprland.conf)
#   ./install.sh --gnome-extension       also install the optional GNOME Wayland window bridge
#   ./install.sh --prefix /usr/local     (needs write access to the prefix)
#   ./scripts/install.sh --no-build      reuse an existing target/release/glassdock
#
# Installed files:
#   <prefix>/bin/glassdock                                      the dock & settings binary
#   <prefix>/bin/glassdock-launch                               supervisor (use this for autostart)
#   <prefix>/bin/glassdockctl                                   control tool
#   <prefix>/share/glassdock/                                   examples & optional GNOME extension
#   <prefix>/share/applications/glassdock.desktop               desktop entry (used for autostart)
#   <prefix>/share/applications/glassdock-settings.desktop      desktop app entry ("GlassDock Settings")
#   <prefix>/share/icons/hicolor/{scalable,*x*}/apps/glassdock.* app logo (SVG + PNG sizes)

set -euo pipefail

prefix="${HOME}/.local"
do_build=1
autostart=0
gnome_ext=0
install_lang=""
hypr_conf_explicit=0
hypr_conf="${XDG_CONFIG_HOME:-$HOME/.config}/hypr/hyprland.conf"

usage() { sed -n '2,21p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }
info()  { printf '\033[1;34m==>\033[0m %s\n' "$*"; }
warn()  { printf '\033[1;33mwarning:\033[0m %s\n' "$*" >&2; }
die()   { printf '\033[1;31merror:\033[0m %s\n' "$*" >&2; exit 1; }

normalize_lang_flag() {
    local v
    v="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"
    case "$v" in
        en|english) printf 'en' ;;
        es|español|espanol|spanish) printf 'es' ;;
        *) return 1 ;;
    esac
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --prefix)          [ "$#" -ge 2 ] || die "--prefix needs a directory"; prefix="$2"; shift 2 ;;
        --no-build)        do_build=0; shift ;;
        --autostart)       autostart=1; shift ;;
        --gnome-extension) gnome_ext=1; shift ;;
        --lang)            [ "$#" -ge 2 ] || die "--lang needs en or es"; install_lang="$(normalize_lang_flag "$2")" || die "invalid language: $2 (use en or es)"; shift 2 ;;
        --hypr-conf)       [ "$#" -ge 2 ] || die "--hypr-conf needs a file"; hypr_conf="$2"; hypr_conf_explicit=1; shift 2 ;;
        -h|--help)         usage; exit 0 ;;
        *)                 usage >&2; die "unknown option: $1" ;;
    esac
done

# Detect default language from environment for pre-selection / non-interactive fallback.
detect_default_lang() {
    local raw="${GLASSDOCK_LANG:-${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}}"
    case "$(printf '%s' "$raw" | tr '[:upper:]' '[:lower:]')" in
        es*) printf 'es' ;;
        *)   printf 'en' ;;
    esac
}

choose_install_language() {
    local default_lang en_on es_on err_file rc sel fallback_to_tty=0
    default_lang="$(detect_default_lang)"
    if [ "$default_lang" = "es" ]; then
        en_on="FALSE"; es_on="TRUE"
    else
        en_on="TRUE"; es_on="FALSE"
    fi

    # 1. Graphical language screen first (when running in a desktop session).
    if [ -z "${GLASSDOCK_INSTALL_NO_GUI:-}" ] && [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
        if command -v zenity >/dev/null 2>&1; then
            err_file="${TMPDIR:-/tmp}/glassdock-install-err.$$"
            rc=0
            sel="$(zenity --list --radiolist \
                --title="GlassDock — Language / Idioma" \
                --text="Choose the language for the installation and GlassDock:\nElige el idioma para la instalación y para GlassDock:" \
                --width=420 --height=220 \
                --column="" --column="Code" --column="Language / Idioma" \
                --hide-column=2 --print-column=2 --hide-header \
                "$en_on" "en" "English" \
                "$es_on" "es" "Español" \
                2>"$err_file")" || rc=$?
            local err_msg=""
            [ -f "$err_file" ] && err_msg="$(cat "$err_file" 2>/dev/null || true)"
            rm -f "$err_file"
            if [ "$rc" -eq 0 ]; then
                if install_lang="$(normalize_lang_flag "$sel")"; then
                    return 0
                fi
            fi
            case "$err_msg" in
                *"cannot open display"*|*"Unable to init server"*|*"Failed to connect"*|*"Can't open display"*)
                    fallback_to_tty=1
                    ;;
                *)
                    printf 'Installation cancelled. / Instalación cancelada.\n' >&2
                    exit 1
                    ;;
            esac
        elif command -v kdialog >/dev/null 2>&1; then
            local k_en="off" k_es="off"
            [ "$default_lang" = "es" ] && k_es="on" || k_en="on"
            err_file="${TMPDIR:-/tmp}/glassdock-install-err.$$"
            rc=0
            sel="$(kdialog --title "GlassDock — Language / Idioma" \
                --radiolist "Choose the language for the installation and GlassDock:\nElige el idioma para la instalación y para GlassDock:" \
                en "English" "$k_en" \
                es "Español" "$k_es" \
                2>"$err_file")" || rc=$?
            local err_msg=""
            [ -f "$err_file" ] && err_msg="$(cat "$err_file" 2>/dev/null || true)"
            rm -f "$err_file"
            if [ "$rc" -eq 0 ]; then
                if install_lang="$(normalize_lang_flag "$sel")"; then
                    return 0
                fi
            fi
            case "$err_msg" in
                *"cannot connect to X server"*|*"Cannot open X display"*|*"Could not connect to any X display"*|*"DISPLAY is not set"*)
                    fallback_to_tty=1
                    ;;
                *)
                    printf 'Installation cancelled. / Instalación cancelada.\n' >&2
                    exit 1
                    ;;
            esac
        else
            fallback_to_tty=1
        fi
    else
        fallback_to_tty=1
    fi

    # 2. Terminal screen (whiptail or framed CLI prompt) when interactive or forced for tests.
    if [ "$fallback_to_tty" -eq 1 ] && { [ -t 0 ] || [ -n "${GLASSDOCK_INSTALL_FORCE_PROMPT:-}" ]; }; then
        if [ -z "${GLASSDOCK_INSTALL_PLAIN:-}" ] && [ -t 0 ] && [ -t 1 ] && command -v whiptail >/dev/null 2>&1; then
            local w_en="OFF" w_es="OFF"
            [ "$default_lang" = "es" ] && w_es="ON" || w_en="ON"
            rc=0
            sel="$(whiptail --title "GlassDock — Language / Idioma" \
                --radiolist "Choose the language for the installation and GlassDock:\nElige el idioma para la instalación y para GlassDock:" \
                13 64 2 \
                "en" "English" "$w_en" \
                "es" "Español" "$w_es" \
                3>&1 1>&2 2>&3)" || rc=$?
            if [ "$rc" -eq 0 ] && install_lang="$(normalize_lang_flag "$sel")"; then
                return 0
            fi
            printf 'Installation cancelled. / Instalación cancelada.\n' >&2
            exit 1
        fi

        local def_num="1" reply=""
        [ "$default_lang" = "es" ] && def_num="2"
        printf '\n'
        printf '┌────────────────────────────────────────────────────────┐\n'
        printf '│             GlassDock — Language / Idioma              │\n'
        printf '├────────────────────────────────────────────────────────┤\n'
        printf '│  Choose the language for the installation and app:     │\n'
        printf '│  Elige el idioma para la instalación y la aplicación:  │\n'
        printf '│                                                        │\n'
        printf '│    [1] English                                         │\n'
        printf '│    [2] Español                                         │\n'
        printf '└────────────────────────────────────────────────────────┘\n'
        while true; do
            printf 'Selection / Selección [1/2] (default: %s): ' "$def_num"
            if ! IFS= read -r reply; then
                printf '\nInstallation cancelled. / Instalación cancelada.\n' >&2
                exit 1
            fi
            reply="$(printf '%s' "$reply" | tr '[:upper:]' '[:lower:]' | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')"
            case "$reply" in
                "")              install_lang="$default_lang"; return 0 ;;
                1|en|english)    install_lang="en"; return 0 ;;
                2|es|español|espanol|spanish) install_lang="es"; return 0 ;;
                *) printf 'Invalid choice / Opción no válida (enter 1 or 2).\n' ;;
            esac
        done
    fi

    # 3. Non-interactive headless fallback (no GUI display and no TTY).
    install_lang="$default_lang"
}

if [ -z "$install_lang" ]; then
    choose_install_language
fi

t() {
    if [ "$install_lang" = "es" ]; then
        printf '%s' "$2"
    else
        printf '%s' "$1"
    fi
}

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
    command -v cargo >/dev/null 2>&1 || die "$(t "cargo not found. Install Rust: https://rustup.rs" "No se encontró cargo. Instala Rust: https://rustup.rs")"
fi

ld_cache="$( (ldconfig -p 2>/dev/null || /sbin/ldconfig -p 2>/dev/null) || true)"
has_lib() {
    case "$ld_cache" in
        *"$1"*) return 0 ;;
        *) return 1 ;;
    esac
}
has_lib libEGL.so.1 || warn "$(t "runtime library libEGL.so.1 not found (install your distribution's libegl / mesa packages)" "no se encontró la librería de ejecución libEGL.so.1 (instala los paquetes libegl / mesa de tu distro)")"
if ! has_lib libwayland-egl.so.1 && ! has_lib libX11.so.6; then
    warn "$(t "neither libwayland-egl.so.1 nor libX11.so.6 found in ldconfig cache" "no se encontró libwayland-egl.so.1 ni libX11.so.6 en la caché de ldconfig")"
fi

have_picker=0
for p in rofi wofi fuzzel zenity kdialog dmenu; do
    if command -v "$p" >/dev/null 2>&1; then
        have_picker=1
        break
    fi
done
[ "$have_picker" -eq 1 ] || warn "$(t "no app picker found (install rofi, wofi, fuzzel, zenity, kdialog, or dmenu for the '+' button)" "no se encontró selector de apps (instala rofi, wofi, fuzzel, zenity, kdialog o dmenu para el botón '+')")"
command -v gio >/dev/null 2>&1 || warn "$(t "gio not found (libglib2.0-bin / glib2): some .desktop entries may fall back to direct Exec" "no se encontró gio (libglib2.0-bin / glib2): algunas entradas .desktop usarán Exec directo")"

# locate or build binaries
if [ "$prebuilt" -eq 1 ]; then
    bin="$repo/bin/glassdock"
    launch_src="$repo/bin/glassdock-launch"
    ctl_src="$repo/bin/glassdockctl"
else
    if [ "$do_build" -eq 1 ]; then
        info "$(t "Building (release)..." "Compilando (release)...")"
        cargo build --release --locked
    fi
    bin="${CARGO_TARGET_DIR:-$repo/target}/release/glassdock"
    launch_src="$repo/scripts/glassdock-launch"
    ctl_src="$repo/scripts/glassdockctl"
fi
[ -x "$bin" ] || die "$(t "binary not found at $bin (build failed, or use a different CARGO_TARGET_DIR)" "no se encontró el binario en $bin (falló la compilación o usa otro CARGO_TARGET_DIR)")"

# install
info "$(t "Installing into $prefix" "Instalando en $prefix")"
install -d "$prefix/bin" "$prefix/share/glassdock"
install -m 755 "$bin"                       "$prefix/bin/glassdock.new"
mv -f "$prefix/bin/glassdock.new"           "$prefix/bin/glassdock"
install -m 755 "$launch_src"                "$prefix/bin/glassdock-launch"
install -m 755 "$ctl_src"                   "$prefix/bin/glassdockctl"
install -m 644 config/hyprland.conf.example "$prefix/share/glassdock/hyprland.conf.example"
install -m 644 config/pinned.example.json   "$prefix/share/glassdock/pinned.example.json"

ext_src="share/gnome-shell/extensions/glassdock-bridge@glassdock.local"
if [ -d "$ext_src" ]; then
    install -d "$prefix/share/glassdock/gnome-shell/glassdock-bridge@glassdock.local"
    install -m 644 "$ext_src/metadata.json" "$prefix/share/glassdock/gnome-shell/glassdock-bridge@glassdock.local/metadata.json"
    install -m 644 "$ext_src/extension.js"  "$prefix/share/glassdock/gnome-shell/glassdock-bridge@glassdock.local/extension.js"
fi

# Desktop entries and icons
install -d "$prefix/share/applications" "$prefix/share/icons/hicolor/scalable/apps"
# Exec= needs quoting rules of the Desktop Entry spec: `%` is doubled, a path with spaces or shell
# characters is double-quoted, and characters that cannot be expressed safely are refused.
escape_desktop_bin() {
    local p="$1"
    case "$p" in
        *[\"\`\$\\]*) die "the prefix may not contain a double quote, a backtick, \$ or a backslash" ;;
    esac
    p="${p//%/%%}"
    case "$p" in
        *[[:space:]\'\<\>\~\|\&\;\*\?\#\(\)]*) p="\"$p\"" ;;
    esac
    printf '%s' "$p"
}
render_desktop() {
    local src="$1" dst="$2" placeholder="$3" val="$4"
    while IFS= read -r line || [ -n "$line" ]; do
        if [[ "$line" == *"$placeholder"* ]]; then
            line="${line%%"$placeholder"*}${val}${line#*"$placeholder"}"
        fi
        printf '%s\n' "$line"
    done < "$src" > "$dst"
    chmod 644 "$dst"
}

exec_bin="$(escape_desktop_bin "$prefix/bin/glassdock")"
exec_launch="$(escape_desktop_bin "$prefix/bin/glassdock-launch")"
render_desktop "share/applications/glassdock-settings.desktop" "$prefix/share/applications/glassdock-settings.desktop" "@BIN@" "$exec_bin"
if [ -f "share/applications/glassdock.desktop" ]; then
    render_desktop "share/applications/glassdock.desktop" "$prefix/share/applications/glassdock.desktop" "@LAUNCH@" "$exec_launch"
fi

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
    *) warn "$(t "$prefix/share is not in XDG_DATA_DIRS: launchers will not list \"GlassDock Settings\" (run \`glassdock settings\` instead)" "$prefix/share no está en XDG_DATA_DIRS: el lanzador no mostrará «Ajustes de GlassDock» (ejecuta \`glassdock settings\`)")" ;;
esac

case ":$PATH:" in
    *":$prefix/bin:"*) ;;
    *) warn "$(t "$prefix/bin is not in your PATH; use absolute paths or add it to PATH" "$prefix/bin no está en tu PATH; usa rutas absolutas o añádelo al PATH")" ;;
esac

# Persist the selected language for the dock and settings UI.
info "$(t "Configuring GlassDock language: English" "Configurando el idioma de GlassDock: Español")"
"$prefix/bin/glassdock" set-lang "$install_lang"

# optional GNOME Shell Wayland bridge extension
if [ "$gnome_ext" -eq 1 ]; then
    gnome_dst="${XDG_DATA_HOME:-$HOME/.local/share}/gnome-shell/extensions/glassdock-bridge@glassdock.local"
    install -d "$gnome_dst"
    install -m 644 "$prefix/share/glassdock/gnome-shell/glassdock-bridge@glassdock.local/metadata.json" "$gnome_dst/metadata.json"
    install -m 644 "$prefix/share/glassdock/gnome-shell/glassdock-bridge@glassdock.local/extension.js"  "$gnome_dst/extension.js"
    info "$(t "Installed GNOME Shell bridge extension into $gnome_dst" "Extensión puente de GNOME Shell instalada en $gnome_dst")"
    if command -v gnome-extensions >/dev/null 2>&1; then
        gnome-extensions enable glassdock-bridge@glassdock.local >/dev/null 2>&1 || \
            warn "$(t "run 'gnome-extensions enable glassdock-bridge@glassdock.local' after restarting GNOME Shell" "ejecuta 'gnome-extensions enable glassdock-bridge@glassdock.local' tras reiniciar GNOME Shell")"
    fi
fi

# optional autostart
launch="$prefix/bin/glassdock-launch"
line="exec-once = $launch"
autostart_file="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/glassdock.desktop"
if [ "$autostart" -eq 1 ]; then
    if [ "$hypr_conf_explicit" -eq 1 ] || { [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] && [ -f "$hypr_conf" ]; }; then
        [ -f "$hypr_conf" ] || die "$(t "Hyprland config not found: $hypr_conf (use --hypr-conf)" "No se encontró la configuración de Hyprland: $hypr_conf (usa --hypr-conf)")"
        if grep -qE '^[[:space:]]*exec-once[[:space:]]*=.*glassdock-launch' "$hypr_conf"; then
            info "$(t "Autostart is already configured in $hypr_conf" "El inicio automático ya estaba configurado en $hypr_conf")"
        else
            backup="$hypr_conf.glassdock-backup-$(date +%Y%m%d-%H%M%S)"
            cp -p "$hypr_conf" "$backup"
            printf '\n# GlassDock (added by install.sh)\n%s\n' "$line" >> "$hypr_conf"
            info "$(t "Added autostart to $hypr_conf (backup: $backup)" "Inicio automático añadido en $hypr_conf (copia: $backup)")"
        fi
    else
        install -d "$(dirname "$autostart_file")"
        cat > "$autostart_file" <<AUTOSTART
[Desktop Entry]
Type=Application
Version=1.0
Name=GlassDock
Comment=A liquid-glass dock for Linux
Comment[es]=Un dock de cristal líquido para Linux
Exec=$exec_launch
Icon=glassdock
Terminal=false
X-GNOME-Autostart-enabled=true
X-KDE-Wayland-Interfaces=org_kde_plasma_window_management
X-GlassDock-Autostart=true
AUTOSTART
        chmod 644 "$autostart_file"
        info "$(t "Added XDG autostart entry at $autostart_file" "Entrada de inicio automático XDG creada en $autostart_file")"
    fi
fi

if [ "$install_lang" = "es" ]; then
    cat <<EOF

Listo.

Inícialo ahora (desde tu sesión Wayland o X11):
    $launch &

Inicio automático:
    - GNOME, KDE Plasma, Cinnamon, MATE, XFCE, LXQt: vuelve a ejecutar con --autostart (crea $autostart_file)
    - Hyprland / Sway: añade \`$line\` a tu configuración (o usa --autostart en Hyprland)

Ajustes: abre «Ajustes de GlassDock» desde tu lanzador de apps, haz clic derecho en el botón «+» del dock, o ejecuta
    $prefix/bin/glassdock settings
EOF
else
    cat <<EOF

Done.

Start it now (from inside your Wayland or X11 session):
    $launch &

Autostart:
    - GNOME, KDE Plasma, Cinnamon, MATE, XFCE, LXQt: re-run with --autostart (creates $autostart_file)
    - Hyprland / Sway: add \`$line\` to your config (or re-run with --autostart on Hyprland)

Settings: open "GlassDock Settings" from your app launcher, right-click the "+" button of the dock, or run
    $prefix/bin/glassdock settings
EOF
fi
