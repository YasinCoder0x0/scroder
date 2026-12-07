# Scroder

A fast screen recorder **and multi-track video editor** for **Windows, macOS and
Linux**. Every package is self-contained: install it and start recording.

## Recorder

- Record a display, a single window or a region (with aspect-ratio presets), with
  system audio, microphone, cursor and an optional webcam overlay.
- Countdown, pause/resume, auto-stop, screenshots and global shortcuts
  (**F9** record · **F10** pause · **F11** screenshot).
- A compact recording bar (timer, pause, stop) while Scroder is minimized. On
  Windows it is excluded from the capture, so it never shows up in your videos.
- Finished recordings open straight in the editor.

## Editor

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
[Releases](https://github.com/YasinCoder0x0/scroder/releases) page. Every
package is self-contained: FFmpeg ships inside it, so there is nothing else to
install.

### Windows 10 (1809+) / 11

Run `Scroder-Setup-<version>.exe`, or unzip the portable build and run
`Scroder.exe`. Recording is hardware accelerated.

### macOS 11+

1. Open `Scroder-<version>-macOS-universal.dmg` and drag **Scroder** to
   Applications. The build is not notarized, so the first time
   right-click the app → **Open**.
2. On first launch, allow Scroder under **System Settings › Privacy & Security ›
   Screen & System Audio Recording**, then reopen it.

macOS cannot record system audio directly. Install a free loopback driver such as
[BlackHole](https://github.com/ExistentialAudio/BlackHole) and Scroder will
detect it automatically.

### Linux (X11 and Wayland)

| Distribution | Install |
| --- | --- |
| Debian, Ubuntu, Mint, Pop!_OS | `sudo apt install ./scroder_<version>_amd64.deb` |
| Fedora, openSUSE | `sudo dnf install ./scroder-<version>.x86_64.rpm` |
| Any distribution | extract `scroder-<version>-linux-x86_64.tar.gz` and run `./install.sh` |

On **Wayland** Scroder records through the desktop's screen-sharing dialog and
the GStreamer PipeWire plugin that GNOME and KDE already include. Wayland does not
allow global shortcuts or picking a region; F9/F10/F11 work while Scroder is
focused.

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
  `sudo sh packaging/linux/install.sh --system`), or build `.deb` / `.rpm` with
  `cargo deb` / `cargo generate-rpm`.

Pushing a tag such as `v0.2.0` makes GitHub Actions build every package and
publish a release (`.github/workflows/release.yml`).

The app icon is generated by `python3 scripts/make_icons.py`. The bundled Inter
font is licensed under the SIL Open Font License (`resources/fonts/Inter-LICENSE.txt`).

## License

MIT
