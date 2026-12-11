# Scroder

A fast screen recorder **and multi-track video editor** for **Windows, macOS and
Linux**. Every package is self-contained: install it and start recording.

## Start screen

Scroder opens on a start screen: **New Recording**, **New Screenshot**, **New
Project** and **Open Project**, your recent projects, and your recordings and
screenshots.

## Recorder

- **New Recording** opens the recorder: a small card of its own, with its own
  taskbar button, that you can close without closing Scroder.
- Record a display, a single window or a region (with aspect-ratio presets), with
  system audio, microphone, cursor and an optional webcam overlay.
- Countdown, pause/resume, restart, auto-stop and global shortcuts
  (**F9** record · **F10** pause · **F11** screenshot).
- On Windows the card is excluded from the capture, so it never shows up in your
  videos.
- Finished recordings open straight in the editor.

## Screenshots

- **New Screenshot** opens the screenshot window, also with its own taskbar
  button: capture a display, a window or an area, after a delay of 3, 5 or 10
  seconds if you like, and copy it to the clipboard as well as saving it.
- Scroder's windows step aside while it captures, and the last screenshot stays
  in the window to open, copy or show in its folder.

## Editor

Scroder's editor knows how a recording was made. While you record, Scroder
notes where the cursor goes, what you click, the shortcuts you press and which
program is in front (typing is kept only as moments, never as the keys), so
the editor can:

- **Zoom in by itself** where you click and type, with a smooth camera that
  follows the cursor. Zooms show as green blocks on the timeline; drag them,
  stretch them, or click the preview to point one at a spot.
- **Redraw the cursor:** bigger, smoother, hidden when still, highlighted,
  with a ripple on each click (turn on Settings › Editable cursor).
- **Frame the recording** on a gradient or color with padding, rounded
  corners and a shadow.
- **Show shortcuts** as keycaps at the bottom of the picture.
- **Cut the pauses** out of a clip, and **add chapters** wherever you moved
  to another program.
- **Export one edit in every shape:** 16:9, 9:16 and 1:1, with tall and
  square versions framed around the cursor instead of letterboxed.

The editor opens in **Simple** mode: the preview, a short timeline and one
panel with all of the above and Export. **Full** shows every panel and tool:

- **Timeline:** unlimited video and audio tracks with lock, hide, mute and solo;
  snapping; razor, track-select and ripple tools; ripple delete, close gaps, Q/W
  ripple trims, copy/paste, In/Out points, markers with names and colors, and full
  undo/redo.
- **Media:** video, stills and audio files (MP3, WAV, M4A, FLAC, OGG, …), plus
  titles and color mattes created in the project.
- **Motion & keyframes:** position, scale, rotation and opacity with keyframes and
  easing, crop, flip, fades and speed changes from 5 % to 2000 %.
- **Transitions:** 28 transitions (dissolves, dips, wipes, pushes, irises, zooms…)
  between clips or from and to black, using media handles.
- **Color:** exposure, contrast, highlights, shadows, whites, blacks, temperature,
  tint, saturation and vibrance, creative looks, 3D LUTs (`.cube`), and luma
  waveform, vectorscope and RGB histogram scopes.
- **Effects:** blur, sharpen, vignette, glow, chroma key (green screen), pixelate,
  film grain, denoise and more, from a searchable Effects panel with drag and drop.
- **Audio:** volume keyframes, pan, fades, EQ, noise removal, compressor, loudness
  normalization (−16 LUFS), pitch, channel repair and a one-click *Enhance Voice*.
- **Titles & captions:** title templates (lower third, subtitle, callout, end
  card); caption tracks imported from and exported to SRT and WebVTT, burned into
  the picture.
- **Export:** MP4 (H.264 / HEVC), MOV (ProRes 422 HQ), WebM (VP9), GIF, MP3, WAV
  and M4A, with platform presets (YouTube, 4K, Shorts/Reels/TikTok, square),
  In-to-Out ranges, single-frame PNG export, CMX 3600 EDLs and YouTube chapters
  from markers.
- **Never lose work:** projects (`.srproj`) save atomically, and unsaved edits are
  backed up every 30 seconds and offered for recovery after a crash.
- The Program monitor renders exactly what will be exported, at full, half or
  quarter resolution.

## Install

Download the package for your system from the
[latest release](https://github.com/YasinCoder0x0/scroder/releases/latest). Every
package is self-contained: FFmpeg ships inside it, so there is nothing else to
install. `SHA256SUMS.txt` in each release lets you verify your download.

| System | Download |
| --- | --- |
| Windows 10 (1809+) / 11 | `Scroder-<version>-windows-x64-setup.exe` or `…-windows-x64-portable.zip` |
| macOS 11+ (Apple Silicon and Intel) | `Scroder-<version>-macos-universal.dmg` |
| Debian, Ubuntu, Mint, Pop!_OS | `scroder_<version>-1_amd64.deb` |
| Fedora, openSUSE | `scroder-<version>-1.x86_64.rpm` |
| Any Linux distribution | `Scroder-<version>-linux-x86_64.AppImage` or `scroder-<version>-linux-x86_64.tar.gz` |

### Windows

Run the setup program (no administrator rights needed), or unzip the portable
build and run `Scroder.exe`. The builds are not code-signed yet, so SmartScreen
may say "Windows protected your PC": click **More info → Run anyway**.

### macOS

1. Open the disk image and drag **Scroder** to Applications.
2. The app is not notarized yet. If macOS says it cannot be opened, open
   **System Settings › Privacy & Security**, scroll down and click **Open
   Anyway** (or run `xattr -dr com.apple.quarantine /Applications/Scroder.app`).
3. Allow Scroder under **System Settings › Privacy & Security › Screen & System
   Audio Recording**, then reopen it. To have clicks and shortcuts recorded
   for automatic zooms, also allow it under **Input Monitoring**.

macOS cannot record system audio directly. Install a free loopback driver such as
[BlackHole](https://github.com/ExistentialAudio/BlackHole) and Scroder will
detect it automatically.

### Linux (X11 and Wayland)

Double-click the `.deb` or `.rpm` to install it with your software center. On
any other distribution, download the AppImage, allow it to run as a program
(**Properties → Permissions**, or `chmod +x Scroder-*.AppImage`) and
double-click it: it runs without installing anything. Or use a terminal:

| Distribution | Install |
| --- | --- |
| Debian, Ubuntu, Mint, Pop!_OS | `sudo apt install ./scroder_<version>-1_amd64.deb` |
| Fedora, openSUSE | `sudo dnf install ./scroder-<version>-1.x86_64.rpm` |
| Any distribution | run the AppImage, or extract the `.tar.gz` and run `./install.sh` (no root needed) |

On **Wayland** Scroder records through the desktop's screen-sharing dialog and
the GStreamer PipeWire plugin that GNOME and KDE already include. Wayland does not
allow global shortcuts; F9/F10/F11 work while Scroder is focused. It also does
not let apps see the pointer or keyboard, so recordings made there have no
automatic zooms or editable cursor; zooms can still be added by hand.

## Command line

```text
scroder                       open the app
scroder --edit video.mp4      open a video (or audio file) in the editor
scroder project.srproj        open a saved editor project
scroder --list                list displays, windows and cameras
scroder --seconds 10 --out clip.mp4 --monitor 1 --mic
scroder --help                all options
```

## How it works

| | Windows | macOS | Linux X11 | Linux Wayland |
| --- | --- | --- | --- | --- |
| Video | Windows Graphics Capture | AVFoundation (FFmpeg) | x11grab (FFmpeg) | Portal + PipeWire → FFmpeg |
| Encoder | Media Foundation (GPU) | VideoToolbox (GPU) | x264 | x264 |
| Audio | WASAPI | AVFoundation | PulseAudio / PipeWire | PulseAudio / PipeWire |
| Editor | FFmpeg (bundled) | FFmpeg (bundled) | FFmpeg (bundled) | FFmpeg (bundled) |

Settings and history are stored in `%APPDATA%\Scroder`,
`~/Library/Application Support/Scroder` or `~/.config/scroder`.

## Build from source

Requires Rust (stable) from <https://rustup.rs>.

```sh
cargo build --release
cargo test
```

A development build uses the FFmpeg on your `PATH` (or `SCRODER_FFMPEG`). The
packages bundle FFmpeg 9.1: `scripts/build-ffmpeg.sh` builds it from pinned,
checksummed sources on Linux and macOS, and `scripts/fetch-ffmpeg.ps1` downloads
a pinned build on Windows.

- **Windows:** `package.bat` builds the portable zip and, if
  [Inno Setup 6](https://jrsoftware.org/isinfo.php) is installed, the installer.
- **macOS:** `sh packaging/macos/bundle.sh --universal` creates the `.app` and `.dmg`, or `sh packaging/macos/install.sh` builds and installs `Scroder.app` to Applications.
- **Linux:** install `libxkbcommon-dev libwayland-dev libgl1-mesa-dev`, run
  `sh scripts/build-ffmpeg.sh target/ffmpeg/linux` once, then
  `sh packaging/linux/install.sh` to build and install for your user (or
  `sudo sh packaging/linux/install.sh --system`), build `.deb` / `.rpm` with
  `cargo deb` / `cargo generate-rpm`, or build the AppImage with
  `sh packaging/linux/appimage.sh`.

Every push is built and tested on Windows, macOS and Linux
(`.github/workflows/ci.yml`). Pushing a version tag such as `v0.1.0` builds every
package and publishes a GitHub release with checksums
(`.github/workflows/release.yml`); see [RELEASING.md](RELEASING.md).

The app, recorder and screenshot icons are drawn from the logos in
`resources/logos` by `python3 scripts/make_icons.py` (needs Chrome, Chromium
or Edge), and the icon
font by `python3 scripts/make_icon_font.py` (needs `pip install fonttools
picosvg`). Packages ship
`THIRD-PARTY-LICENSES.txt`: install
[cargo-about](https://github.com/EmbarkStudios/cargo-about) with
`cargo install --locked --features cli cargo-about@0.9.3` and run
`sh scripts/third-party-licenses.sh` before building them.

## Contributing

Bug reports, ideas and pull requests are welcome: see
[CONTRIBUTING.md](CONTRIBUTING.md). Please report security problems privately
as described in [SECURITY.md](SECURITY.md). Changes between versions are listed
in [CHANGELOG.md](CHANGELOG.md).

## License

Copyright (c) 2026 Yasin Abdulwahab Musa (Yasin Coder).

Scroder is free software released under the [MIT License](LICENSE).

It includes open source components that keep their own licenses:

- **FFmpeg** (the `ffmpeg` and `ffprobe` programs in every package) is licensed
  under the GNU LGPL 2.1+ on macOS and the GNU GPL on Windows and Linux.
  Scroder runs it as a separate program. Its license comes with every package,
  and the complete source code is attached to every
  [release](https://github.com/YasinCoder0x0/scroder/releases) as
  `Scroder-<version>-ffmpeg-sources.tar.gz`.
- The **Inter** font is licensed under the SIL Open Font License 1.1
  (`resources/fonts/Inter-LICENSE.txt`). `Inter-Medium-Tabular.ttf` is a
  modified copy, renamed Inter Tabular, with Inter's same-width digits made
  the default.
- The general **icons** are [Lucide](https://lucide.dev) icons under the ISC
  License; the editing tool, transport and track icons are drawn for Scroder
  (`resources/icons`).
- The **Rust libraries** compiled into Scroder are licensed under MIT, Apache
  2.0 and similar licenses. Their notices ship with every package as
  `THIRD-PARTY-LICENSES.txt`, written by `scripts/third-party-licenses.sh`.
