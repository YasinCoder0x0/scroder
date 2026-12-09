#!/bin/sh
# Builds the FFmpeg that ships inside the Linux and macOS packages, so Scroder
# works without the user installing anything else.
#
#   scripts/build-ffmpeg.sh <output-dir>                 native build
#   scripts/build-ffmpeg.sh <output-dir> --arch x86_64   macOS: cross-build for Intel
#   scripts/build-ffmpeg.sh <output-dir> --arch arm64    macOS: cross-build for Apple Silicon
#
# <output-dir> receives `ffmpeg`, `ffprobe` and the license notices.
#
# Linux: H.264 (x264), VP9 (libvpx), Opus, MP3 (LAME), X11 capture (XCB) and
# PulseAudio / PipeWire audio. The codec libraries are linked statically; XCB
# and libpulse are system libraries present on every Linux desktop.
# Build dependencies (Debian/Ubuntu):
#   build-essential git nasm pkg-config zlib1g-dev libxcb1-dev libxcb-shm0-dev
#   libxcb-xfixes0-dev libxcb-shape0-dev libpulse-dev
#
# macOS: FFmpeg's built-in codecs plus VideoToolbox / AudioToolbox hardware
# encoding and AVFoundation capture. Needs the Xcode command line tools.
#
# Every download is pinned and verified, so a given script version always
# produces the same FFmpeg.
set -eu

FFMPEG_VERSION=9.1
FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433
X264_COMMIT=b35605ace3ddf7c1a5d67a2eb553f034aef41d55
LIBVPX_VERSION=1.17.0
LIBVPX_SHA256=1020f184046187baa2985dbde38e0691f49c44088bca7a1842b0236c6081dc0a
OPUS_VERSION=1.6.1
OPUS_SHA256=6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1
LAME_VERSION=3.100
LAME_SHA256=ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e

usage() {
    echo "usage: $0 <output-dir> [--arch x86_64|arm64]" >&2
    echo "       $0 --sources <output-dir>" >&2
    exit 2
}

[ $# -ge 1 ] || usage
sources_only=
if [ "$1" = --sources ]; then
    [ $# -eq 2 ] || usage
    sources_only=1
    shift
fi
out=$1
shift
arch=
while [ $# -gt 0 ]; do
    case "$1" in
        --arch) [ $# -ge 2 ] || usage; arch=$2; shift 2 ;;
        *) usage ;;
    esac
done

os=$(uname -s)
case "$os" in
    Linux) jobs=$(nproc) ;;
    Darwin) jobs=$(sysctl -n hw.ncpu) ;;
    *) echo "unsupported system: $os" >&2; exit 1 ;;
esac
if [ -n "$arch" ] && [ "$os" != Darwin ]; then
    echo "--arch is only supported on macOS" >&2
    exit 2
fi

mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/scroder-ffmpeg.XXXXXX")
trap 'rm -rf "$work"' EXIT
prefix="$work/prefix"
mkdir -p "$prefix/lib/pkgconfig" "$prefix/include"

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

fetch() { # url sha256 file
    echo "Downloading $1"
    curl -fsSL --retry 3 --retry-delay 5 -o "$work/$3" "$1"
    actual=$(sha256 "$work/$3")
    if [ "$actual" != "$2" ]; then
        echo "checksum mismatch for $3: expected $2, got $actual" >&2
        exit 1
    fi
}

if [ -n "$sources_only" ]; then
    # The exact sources of every FFmpeg that ships with Scroder, for the
    # source archive attached to each release (GPL/LGPL corresponding source).
    fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256" \
        "ffmpeg-$FFMPEG_VERSION.tar.xz"
    fetch "https://github.com/webmproject/libvpx/archive/refs/tags/v$LIBVPX_VERSION.tar.gz" \
        "$LIBVPX_SHA256" "libvpx-$LIBVPX_VERSION.tar.gz"
    fetch "https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz" \
        "$OPUS_SHA256" "opus-$OPUS_VERSION.tar.gz"
    fetch "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz" \
        "$LAME_SHA256" "lame-$LAME_VERSION.tar.gz"
    git -c advice.detachedHead=false clone --quiet --branch stable --single-branch \
        https://code.videolan.org/videolan/x264.git "$work/x264"
    git -C "$work/x264" archive --format=tar.gz --prefix="x264-$X264_COMMIT/" \
        -o "$work/x264-$X264_COMMIT.tar.gz" "$X264_COMMIT"
    cp "$work"/*.tar.* "$out/"
    cp "$0" "$out/build-ffmpeg.sh"
    {
        echo "Source code of the FFmpeg programs bundled with Scroder"
        echo
        echo "macOS: FFmpeg $FFMPEG_VERSION (LGPL-2.1-or-later), built by build-ffmpeg.sh."
        echo "Linux: FFmpeg $FFMPEG_VERSION with x264, libvpx $LIBVPX_VERSION, Opus $OPUS_VERSION and"
        echo "       LAME $LAME_VERSION (GPL-2.0-or-later), built by build-ffmpeg.sh."
        echo "Windows: the FFmpeg $FFMPEG_VERSION \"essentials\" build by Gyan Doshi"
        echo "       (GPL-3.0-or-later). FFmpeg's source is ffmpeg-$FFMPEG_VERSION.tar.xz here; the"
        echo "       other libraries in that build and their versions are listed at"
        echo "       https://www.gyan.dev/ffmpeg/builds/"
    } >"$out/README.txt"
    echo "FFmpeg sources written to $out"
    exit 0
fi

fetch "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" "$FFMPEG_SHA256" ffmpeg.tar.xz
tar -xJf "$work/ffmpeg.tar.xz" -C "$work"

export PKG_CONFIG_PATH="$prefix/lib/pkgconfig"

if [ "$os" = Linux ]; then
    # x264 has no release tarballs; the commit hash pins the exact sources.
    echo "Building x264 ($X264_COMMIT)"
    git -c advice.detachedHead=false clone --quiet --branch stable --single-branch \
        https://code.videolan.org/videolan/x264.git "$work/x264"
    git -C "$work/x264" checkout --quiet "$X264_COMMIT"
    (cd "$work/x264" &&
        ./configure --prefix="$prefix" --enable-static --enable-pic --disable-cli \
            --disable-lavf --disable-swscale --disable-ffms --disable-gpac &&
        make -j"$jobs" && make install) >"$work/x264.log" 2>&1 ||
        { tail -40 "$work/x264.log"; exit 1; }

    fetch "https://github.com/webmproject/libvpx/archive/refs/tags/v$LIBVPX_VERSION.tar.gz" \
        "$LIBVPX_SHA256" libvpx.tar.gz
    tar -xzf "$work/libvpx.tar.gz" -C "$work"
    echo "Building libvpx $LIBVPX_VERSION"
    (cd "$work/libvpx-$LIBVPX_VERSION" &&
        ./configure --prefix="$prefix" --enable-static --disable-shared --enable-pic \
            --disable-examples --disable-tools --disable-docs --disable-unit-tests \
            --enable-vp9-highbitdepth &&
        make -j"$jobs" && make install) >"$work/libvpx.log" 2>&1 ||
        { tail -40 "$work/libvpx.log"; exit 1; }

    fetch "https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz" \
        "$OPUS_SHA256" opus.tar.gz
    tar -xzf "$work/opus.tar.gz" -C "$work"
    echo "Building Opus $OPUS_VERSION"
    (cd "$work/opus-$OPUS_VERSION" &&
        ./configure --prefix="$prefix" --enable-static --disable-shared --with-pic \
            --disable-doc --disable-extra-programs &&
        make -j"$jobs" && make install) >"$work/opus.log" 2>&1 ||
        { tail -40 "$work/opus.log"; exit 1; }

    fetch "https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz" \
        "$LAME_SHA256" lame.tar.gz
    tar -xzf "$work/lame.tar.gz" -C "$work"
    echo "Building LAME $LAME_VERSION"
    (cd "$work/lame-$LAME_VERSION" &&
        ./configure --prefix="$prefix" --enable-static --disable-shared --with-pic \
            --disable-frontend --disable-decoder --enable-nasm &&
        make -j"$jobs" && make install) >"$work/lame.log" 2>&1 ||
        { tail -40 "$work/lame.log"; exit 1; }
fi

set -- \
    --prefix="$prefix" \
    --disable-shared --enable-static \
    --disable-doc --disable-ffplay --disable-debug \
    --disable-autodetect \
    --extra-cflags="-I$prefix/include" \
    --extra-ldflags="-L$prefix/lib"

if [ "$os" = Linux ]; then
    license="GPL-2.0-or-later"
    set -- "$@" \
        --enable-gpl \
        --pkg-config-flags=--static \
        --extra-libs="-lpthread -lm" \
        --enable-libx264 --enable-libvpx --enable-libopus --enable-libmp3lame \
        --enable-libxcb --enable-libxcb-shm --enable-libxcb-xfixes --enable-libxcb-shape \
        --enable-libpulse \
        --enable-zlib --enable-iconv --enable-pthreads
else
    license="LGPL-2.1-or-later"
    set -- "$@" \
        --enable-videotoolbox --enable-audiotoolbox --enable-avfoundation \
        --enable-coreimage --enable-securetransport --enable-pthreads \
        --enable-zlib --enable-bzlib --enable-iconv \
        --extra-libs=-liconv
    # With --disable-autodetect, configure expects iconv in the C library and
    # never adds -liconv. On macOS iconv lives in the system's libiconv.
    if [ -n "$arch" ]; then
        flags="-arch $arch -mmacosx-version-min=11.0"
        set -- "$@" --enable-cross-compile --target-os=darwin --arch="$arch" \
            --cc="clang $flags" --cxx="clang++ $flags" --ld="clang $flags"
        [ "$arch" = x86_64 ] && set -- "$@" --disable-x86asm
    else
        set -- "$@" --extra-cflags="-mmacosx-version-min=11.0" \
            --extra-ldflags="-mmacosx-version-min=11.0"
    fi
fi

echo "Building FFmpeg $FFMPEG_VERSION ($license)"
cd "$work/ffmpeg-$FFMPEG_VERSION"
./configure "$@" >"$work/ffmpeg-configure.log" 2>&1 ||
    { tail -60 "$work/ffmpeg-configure.log"; tail -60 ffbuild/config.log 2>/dev/null; exit 1; }
make -j"$jobs" >"$work/ffmpeg-build.log" 2>&1 || { tail -60 "$work/ffmpeg-build.log"; exit 1; }

install -m 755 ffmpeg ffprobe "$out/"
strip "$out/ffmpeg" "$out/ffprobe" 2>/dev/null || true
if [ "$license" = "GPL-2.0-or-later" ]; then
    cp COPYING.GPLv2 "$out/LICENSE.txt"
else
    cp COPYING.LGPLv2.1 "$out/LICENSE.txt"
fi

{
    echo "FFmpeg $FFMPEG_VERSION bundled with Scroder ($license)"
    echo
    echo "Scroder runs these programs as separate processes to read, preview and"
    echo "export media. They are distributed under the license in LICENSE.txt."
    echo
    echo "Corresponding source code:"
    echo "  FFmpeg $FFMPEG_VERSION   https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz"
    if [ "$os" = Linux ]; then
        echo "  x264 $X264_COMMIT   https://code.videolan.org/videolan/x264"
        echo "  libvpx $LIBVPX_VERSION   https://github.com/webmproject/libvpx/archive/refs/tags/v$LIBVPX_VERSION.tar.gz"
        echo "  Opus $OPUS_VERSION   https://downloads.xiph.org/releases/opus/opus-$OPUS_VERSION.tar.gz"
        echo "  LAME $LAME_VERSION   https://downloads.sourceforge.net/project/lame/lame/$LAME_VERSION/lame-$LAME_VERSION.tar.gz"
    fi
    echo
    echo "Build script: scripts/build-ffmpeg.sh in the Scroder source repository."
    echo
    echo "All of these sources are also attached to every Scroder release as"
    echo "Scroder-<version>-ffmpeg-sources.tar.gz:"
    echo "  https://github.com/YasinCoder0x0/scroder/releases"
    echo
    echo "Configuration:"
    ./ffmpeg -hide_banner -buildconf 2>/dev/null | sed -n 's/^ *--/  --/p' || true
} >"$out/README.txt"

echo "FFmpeg $FFMPEG_VERSION installed to $out"
