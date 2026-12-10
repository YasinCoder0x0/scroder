# Changelog

All notable changes to Scroder are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `THIRD-PARTY-LICENSES.txt` with the license notices of every Rust library,
  font and icon set in Scroder, included in every package next to `LICENSE.txt`.
- The complete source code of the bundled FFmpeg programs is attached to each
  release as `Scroder-<version>-ffmpeg-sources.tar.gz`.
- Settings › About shows the copyright and links to the source code, and
  `scroder --version` prints the copyright and license.
- `CONTRIBUTING.md`, `SECURITY.md` and this changelog.
- A window chooser: in Window mode, Record and Screenshot show every open
  window full screen with a live picture, minimized ones included. Pick one
  with the mouse or the arrow keys and press Start Recording or Capture
  (double-click starts at once).
- Scroder can record and capture its own window, and stays open while it
  does.

### Changed

- New icons throughout (Phosphor): solid, bright shapes with bold line
  symbols, larger in the capture card, the recorder and the editor toolbars.
- Buttons, chips and badges share the same softly rounded corners instead
  of being fully round.
- The editor's Export button reads "Export".
- Clicking a clip on the timeline only selects it; the playhead moves when
  you click or drag the time ruler above the tracks, or drag the playhead.
  Trimming and moving clips no longer move it either.
- Sound clips show a waveform of rounded bars, and silent clips say
  "No sound".
- The window chooser shows each window's app icon, with a large one on
  minimized windows, and takes all the pictures at once so tiles fill in
  within a couple of seconds.
- A larger capture card with bigger mode tiles and buttons.
- Notices are amber instead of red, since they are not crashes.
- The capture card always opens, even when no window is selected yet.

### Fixed

- In Window mode, New Recording and Screenshot failed with "Select a display
  or window first" when no window was open (or every window was minimized)
  as Scroder started.
- Recording a minimized window failed with "Sink could not create valid
  output file because required headers were not provided to the sink
  (0xC00D4A45)", and a screenshot of one stayed on "Capturing Frame"
  forever. Scroder now restores the window first, stops waiting after a few
  seconds, and never leaves an empty video behind.
- The main window stopped updating during a countdown, a recording or while
  saving until the mouse moved over it, so it seemed stuck on "3" or on
  "Finalizing MP4" and "Capturing Frame".
- The preview showed a stretched sliver of a minimized window; it now says
  the window is minimized and will be restored.
- The record button's label no longer runs past its edges in a narrow
  window.
- The window chooser cut off the top edge of the first row.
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
