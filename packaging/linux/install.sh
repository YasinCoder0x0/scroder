#!/bin/sh
# Installs Scroder on Linux from either a release tarball or a source checkout.
#   ./install.sh            install for the current user (~/.local)
#   sudo ./install.sh --system   install for all users (/usr/local)
set -eu

here=$(cd "$(dirname "$0")" && pwd)
if [ "${1:-}" = "--system" ]; then
    prefix=/usr/local
else
    prefix="${HOME}/.local"
fi

# Locate binary, icon, desktop entry and metainfo (tarball vs source repo).
if [ -f "$here/scroder" ]; then
    bin_src="$here/scroder"
    desktop_src="$here/scroder.desktop"
    icon_src="$here/scroder.png"
    meta_src="$here/scroder.metainfo.xml"
else
    root=$(cd "$here/../.." && pwd)
    bin_src="$root/target/release/scroder"
    if command -v cargo >/dev/null 2>&1; then
        (cd "$root" && cargo build --release)
    elif [ ! -x "$bin_src" ]; then
        echo "Release binary not found and cargo is unavailable." >&2
        exit 1
    fi
    desktop_src="$here/scroder.desktop"
    icon_src="$root/resources/icon_256.png"
    meta_src="$here/scroder.metainfo.xml"
fi

install -Dm755 "$bin_src" "$prefix/bin/scroder"
install -Dm644 "$icon_src" "$prefix/share/icons/hicolor/256x256/apps/scroder.png"
if [ -f "$meta_src" ]; then
    install -Dm644 "$meta_src" "$prefix/share/metainfo/scroder.metainfo.xml"
fi

# Ensure desktop launchers find ~/.local/bin/scroder even if ~/.local/bin was
# not in PATH when the desktop session started.
install -d "$prefix/share/applications"
if [ "$prefix" = "${HOME}/.local" ]; then
    sed "s|^Exec=scroder|Exec=$prefix/bin/scroder|" "$desktop_src" > "$prefix/share/applications/scroder.desktop"
    chmod 644 "$prefix/share/applications/scroder.desktop"
else
    install -Dm644 "$desktop_src" "$prefix/share/applications/scroder.desktop"
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$prefix/share/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$prefix/share/icons/hicolor" >/dev/null 2>&1 || true
elif command -v gtk4-update-icon-cache >/dev/null 2>&1; then
    gtk4-update-icon-cache -f -t "$prefix/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Scroder installed to $prefix/bin/scroder"
if [ "$prefix" = "${HOME}/.local" ]; then
    case ":${PATH:-}:" in
        *":$prefix/bin:"*) ;;
        *)
            echo "Note: add $prefix/bin to PATH (e.g. export PATH=\"\$HOME/.local/bin:\$PATH\") to run 'scroder' from a terminal."
            ;;
    esac
fi

if ! command -v ffmpeg >/dev/null 2>&1; then
    echo
    echo "Scroder needs FFmpeg. Install it with your package manager, e.g.:"
    echo "  sudo apt install ffmpeg        (Debian, Ubuntu, Mint)"
    echo "  sudo dnf install ffmpeg-free   (Fedora)"
    echo "  sudo pacman -S ffmpeg          (Arch)"
fi
case "${XDG_SESSION_TYPE:-}" in
    wayland)
        if ! command -v gst-launch-1.0 >/dev/null 2>&1; then
            echo
            echo "On Wayland Scroder also needs GStreamer with PipeWire support, e.g.:"
            echo "  sudo apt install gstreamer1.0-tools gstreamer1.0-pipewire gstreamer1.0-plugins-good"
        fi
        ;;
esac
