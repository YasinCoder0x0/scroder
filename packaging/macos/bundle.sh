#!/bin/sh
# Builds dist/Scroder.app and dist/Scroder-<version>-macOS.dmg.
#
#   packaging/macos/bundle.sh                 # native architecture
#   packaging/macos/bundle.sh --universal     # Intel + Apple Silicon
#
# FFmpeg is built once by scripts/build-ffmpeg.sh into target/ffmpeg/ and
# shipped inside the app, so users do not need to install it.
#
# The app is ad-hoc signed. For distribution outside your own machines, sign
# it with a Developer ID and notarize it (see README).
set -eu

cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

if [ "${1:-}" = "--universal" ]; then
    rustup target add aarch64-apple-darwin x86_64-apple-darwin
    cargo build --release --target aarch64-apple-darwin
    cargo build --release --target x86_64-apple-darwin
    mkdir -p target/universal
    lipo -create -output target/universal/scroder \
        target/aarch64-apple-darwin/release/scroder \
        target/x86_64-apple-darwin/release/scroder
    binary=target/universal/scroder
    arch=universal
else
    cargo build --release
    binary=target/release/scroder
    arch=$(uname -m)
fi

# Bundled FFmpeg (cached in target/ffmpeg between builds).
build_ffmpeg() { # dir arch
    [ -x "$1/ffmpeg" ] && [ -x "$1/ffprobe" ] || sh scripts/build-ffmpeg.sh "$1" --arch "$2"
}
ffmpeg_dir=target/ffmpeg/macos-$arch
if [ "$arch" = universal ]; then
    build_ffmpeg target/ffmpeg/macos-arm64 arm64
    build_ffmpeg target/ffmpeg/macos-x86_64 x86_64
    mkdir -p "$ffmpeg_dir"
    for tool in ffmpeg ffprobe; do
        lipo -create -output "$ffmpeg_dir/$tool" \
            "target/ffmpeg/macos-arm64/$tool" "target/ffmpeg/macos-x86_64/$tool"
    done
    cp target/ffmpeg/macos-arm64/LICENSE.txt target/ffmpeg/macos-arm64/README.txt "$ffmpeg_dir/"
else
    build_ffmpeg "$ffmpeg_dir" "$arch"
fi

app=dist/Scroder.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/FFmpeg"
cp "$binary" "$app/Contents/MacOS/Scroder"
cp "$ffmpeg_dir/ffmpeg" "$ffmpeg_dir/ffprobe" "$app/Contents/MacOS/"
cp "$ffmpeg_dir/LICENSE.txt" "$ffmpeg_dir/README.txt" "$app/Contents/Resources/FFmpeg/"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
if [ -f THIRD-PARTY-LICENSES.txt ]; then
    cp THIRD-PARTY-LICENSES.txt "$app/Contents/Resources/"
else
    echo "THIRD-PARTY-LICENSES.txt is missing: run scripts/third-party-licenses.sh for release builds." >&2
fi
sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"

# Icon: the 1024 px master scaled into every .icns slot.
iconset=$(mktemp -d)/Scroder.iconset
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    double=$((size * 2))
    sips -z $size $size resources/icon_1024.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
    sips -z $double $double resources/icon_1024.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Scroder.icns"

# Helpers first, then the bundle that seals them.
codesign --force --sign - "$app/Contents/MacOS/ffmpeg" "$app/Contents/MacOS/ffprobe"
codesign --force --sign - "$app"

dmg="dist/Scroder-$version-macOS-$arch.dmg"
staging=$(mktemp -d)
cp -R "$app" "$staging/"
ln -s /Applications "$staging/Applications"
rm -f "$dmg"
hdiutil create -volname "Scroder" -srcfolder "$staging" -ov -format UDZO "$dmg" >/dev/null
echo "Built $app and $dmg"
