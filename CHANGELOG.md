# Changelog

All notable changes to Scroder are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `THIRD-PARTY-LICENSES.txt` with the license notices of every Rust library
  and font in Scroder, included in every package next to `LICENSE.txt`.
- The complete source code of the bundled FFmpeg programs is attached to each
  release as `Scroder-<version>-ffmpeg-sources.tar.gz`.
- Settings › About shows the copyright and links to the source code, and
  `scroder --version` prints the copyright and license.
- `CONTRIBUTING.md`, `SECURITY.md` and this changelog.

### Fixed

- The Windows executable reported version 0.2.0 in its file properties; the
  version now always comes from `Cargo.toml`.
- The Windows installer, portable zip and macOS app now include Scroder's
  `LICENSE.txt`.

## [0.1.0] - 2026-12-09

The first release.

### Recorder

- Record a display, a window or a region (with aspect-ratio presets), with
  system audio, microphone, cursor and an optional webcam overlay.
- Countdown, pause and resume, automatic stop, screenshots and global
  shortcuts (F9 record, F10 pause, F11 screenshot).
- A floating capture card and a compact recording bar that stays out of the
  recording on Windows.

### Editor

- Multi-track timeline with lock, hide, mute and solo, snapping, razor,
  ripple and track-select tools, markers, In/Out points and full undo.
- Keyframed position, scale, rotation and opacity, crop, speed changes and
  28 transitions.
- Color correction with LUTs and scopes, visual effects including chroma key,
  and audio effects including noise removal, loudness normalization and
  Enhance Voice.
- Titles, SRT and WebVTT captions, and export to MP4, MOV, WebM, GIF and audio
  formats with platform presets.
- Atomic project saves with crash recovery.

### Packages

- Windows installer and portable zip, a universal macOS disk image, and Linux
  `.deb`, `.rpm`, AppImage and tarball. Every package includes FFmpeg.

[Unreleased]: https://github.com/YasinCoder0x0/scroder/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/YasinCoder0x0/scroder/releases/tag/v0.1.0
