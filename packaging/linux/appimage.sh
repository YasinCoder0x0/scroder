#!/bin/sh
# Builds dist/Scroder-<version>-x86_64.AppImage: one file that runs on any
# x86_64 Linux distribution (glibc 2.35 or newer) without installing
# anything. Download it, allow it to run as a program, and double-click it.
#
#   sh packaging/linux/appimage.sh
#
# Expects the release binary (cargo build --release) and the FFmpeg built by
# `sh scripts/build-ffmpeg.sh target/ffmpeg/linux`. appimagetool is
# downloaded once into target/ and checked against a pinned SHA-256. Its
# runtime is static, so the AppImage does not need libfuse2 on the user's
# system.
set -eu

cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

tool_version=1.9.1
tool_sha256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
tool=target/appimagetool-$tool_version-x86_64.AppImage

binary=target/release/scroder
ffmpeg_dir=target/ffmpeg/linux
for file in "$binary" "$ffmpeg_dir/ffmpeg" "$ffmpeg_dir/ffprobe"; do
    if [ ! -x "$file" ]; then
        echo "Missing $file: run cargo build --release and scripts/build-ffmpeg.sh first." >&2
        exit 1
    fi
done

if [ ! -f "$tool" ]; then
    mkdir -p target
    curl -fsSL -o "$tool.part" \
        "https://github.com/AppImage/appimagetool/releases/download/$tool_version/appimagetool-x86_64.AppImage"
    echo "$tool_sha256  $tool.part" | sha256sum -c -
    chmod +x "$tool.part"
    mv "$tool.part" "$tool"
fi

appdir=target/Scroder.AppDir
rm -rf "$appdir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/lib/scroder" \
    "$appdir/usr/share/applications" "$appdir/usr/share/metainfo" \
    "$appdir/usr/share/icons/hicolor/256x256/apps" "$appdir/usr/share/doc/scroder/ffmpeg"

# Scroder looks for FFmpeg in ../lib/scroder next to its executable.
install -m 755 "$binary" "$appdir/usr/bin/scroder"
install -m 755 "$ffmpeg_dir/ffmpeg" "$ffmpeg_dir/ffprobe" "$appdir/usr/lib/scroder/"
install -m 644 "$ffmpeg_dir/LICENSE.txt" "$ffmpeg_dir/README.txt" "$appdir/usr/share/doc/scroder/ffmpeg/"
install -m 644 LICENSE "$appdir/usr/share/doc/scroder/LICENSE"
if [ -f THIRD-PARTY-LICENSES.txt ]; then
    install -m 644 THIRD-PARTY-LICENSES.txt "$appdir/usr/share/doc/scroder/"
else
    echo "THIRD-PARTY-LICENSES.txt is missing: run scripts/third-party-licenses.sh for release builds." >&2
fi
install -m 644 packaging/linux/scroder.desktop "$appdir/usr/share/applications/scroder.desktop"
install -m 644 packaging/linux/scroder.metainfo.xml "$appdir/usr/share/metainfo/scroder.metainfo.xml"
install -m 644 resources/icon_256.png "$appdir/usr/share/icons/hicolor/256x256/apps/scroder.png"

# The AppImage format wants the desktop entry and icon at the top level too.
cp packaging/linux/scroder.desktop "$appdir/scroder.desktop"
cp resources/icon_256.png "$appdir/scroder.png"
cp resources/icon_256.png "$appdir/.DirIcon"

cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
exec "$here/usr/bin/scroder" "$@"
EOF
chmod 755 "$appdir/AppRun"

mkdir -p dist
out="dist/Scroder-$version-x86_64.AppImage"
rm -f "$out"
# Extract-and-run lets appimagetool work on machines (and CI runners)
# without FUSE.
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$tool" --no-appstream "$appdir" "$out"
chmod 755 "$out"
echo "Built $out"
