#!/usr/bin/env bash
# Build a self-contained precompiled release archive (.tar.gz + .sha256) in dist/.
#
#   ./scripts/package-release.sh
#
# Output:
#   dist/glassdock-<version>-linux-<arch>.tar.gz
#   dist/glassdock-<version>-linux-<arch>.tar.gz.sha256

set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo"

version="$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)"
[ -n "$version" ] || { echo "could not read version from Cargo.toml" >&2; exit 1; }
arch="$(uname -m)"
pkg="glassdock-${version}-linux-${arch}"
out_dir="$repo/dist"
stage="$out_dir/$pkg"

printf '\033[1;34m==>\033[0m Building GlassDock %s (%s)...\n' "$version" "$arch"
cargo build --release --locked

rm -rf "$stage"
install -d \
    "$stage/bin" \
    "$stage/config" \
    "$stage/share/applications" \
    "$stage/share/gnome-shell/extensions/glassdock-bridge@glassdock.local" \
    "$stage/share/icons/hicolor/scalable/apps"

install -m 755 target/release/glassdock       "$stage/bin/glassdock"
install -m 755 scripts/glassdock-launch       "$stage/bin/glassdock-launch"
install -m 755 scripts/glassdockctl           "$stage/bin/glassdockctl"
install -m 755 scripts/install.sh             "$stage/install.sh"
install -m 755 scripts/uninstall.sh           "$stage/uninstall.sh"
install -m 644 config/hyprland.conf.example   "$stage/config/hyprland.conf.example"
install -m 644 config/pinned.example.json     "$stage/config/pinned.example.json"
install -m 644 share/applications/glassdock.desktop          "$stage/share/applications/glassdock.desktop"
install -m 644 share/applications/glassdock-settings.desktop "$stage/share/applications/glassdock-settings.desktop"
install -m 644 share/gnome-shell/extensions/glassdock-bridge@glassdock.local/metadata.json "$stage/share/gnome-shell/extensions/glassdock-bridge@glassdock.local/metadata.json"
install -m 644 share/gnome-shell/extensions/glassdock-bridge@glassdock.local/extension.js  "$stage/share/gnome-shell/extensions/glassdock-bridge@glassdock.local/extension.js"
install -m 644 share/icons/hicolor/scalable/apps/glassdock.svg "$stage/share/icons/hicolor/scalable/apps/glassdock.svg"

for sz in 16 24 32 48 64 128 256 512; do
    png_src="share/icons/hicolor/${sz}x${sz}/apps/glassdock.png"
    if [ -f "$png_src" ]; then
        install -d "$stage/share/icons/hicolor/${sz}x${sz}/apps"
        install -m 644 "$png_src" "$stage/share/icons/hicolor/${sz}x${sz}/apps/glassdock.png"
    fi
done

for doc in README.md CHANGELOG.md LICENSE; do
    [ -f "$doc" ] && install -m 644 "$doc" "$stage/$doc"
done

tarball="$out_dir/${pkg}.tar.gz"
rm -f "$tarball" "${tarball}.sha256"
tar -C "$out_dir" -czf "$tarball" "$pkg"
(cd "$out_dir" && sha256sum "${pkg}.tar.gz" > "${pkg}.tar.gz.sha256")
rm -rf "$stage"

printf '\033[1;32m==>\033[0m Packaged: %s\n' "$tarball"
cat "${tarball}.sha256"
