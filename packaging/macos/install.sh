#!/bin/sh
# Builds and installs Scroder.app on macOS.
#   sh packaging/macos/install.sh            install into /Applications (or ~/Applications if not writable)
#   sh packaging/macos/install.sh --user     install into ~/Applications
#   sh packaging/macos/install.sh --universal
set -eu

cd "$(dirname "$0")/../.."

user_only=0
bundle_flag=""
for arg in "$@"; do
    case "$arg" in
        --user) user_only=1 ;;
        --universal) bundle_flag="--universal" ;;
    esac
done

sh packaging/macos/bundle.sh $bundle_flag

if [ "$user_only" -eq 1 ] || [ ! -w /Applications ]; then
    dest_dir="${HOME}/Applications"
else
    dest_dir="/Applications"
fi

mkdir -p "$dest_dir"
rm -rf "$dest_dir/Scroder.app"
cp -R "dist/Scroder.app" "$dest_dir/Scroder.app"
echo "Scroder installed to $dest_dir/Scroder.app"

if ! command -v ffmpeg >/dev/null 2>&1 && [ ! -x /opt/homebrew/bin/ffmpeg ] && [ ! -x /usr/local/bin/ffmpeg ]; then
    echo
    echo "Scroder needs FFmpeg on macOS. Install it with Homebrew:"
    echo "  brew install ffmpeg"
fi
echo "On first launch, allow Scroder under System Settings > Privacy & Security > Screen & System Audio Recording."
