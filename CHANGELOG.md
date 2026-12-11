# Changelog

All notable changes to Scroder are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- A start screen, where Scroder opens: New Recording, New Screenshot, New
  Project and Open Project, the recent projects, and the recordings and
  screenshots. The editor's Home button and File › Start Screen return to it.
- The recorder and the screenshot window are separate windows with taskbar
  buttons of their own (Windows and Linux), so each can be closed on its own,
  and hovering Scroder's taskbar button shows only the main window.
- A screenshot window: capture a display, a window or an area after an
  optional 3, 5 or 10 second delay, copy screenshots to the clipboard, choose
  where they are saved, and open, copy or show the last one.
- File › New Project (Ctrl+N), New Recording and New Screenshot in the
  editor.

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

- The Recorder tab is gone: recording starts from the start screen or the
  editor's File menu, and the recorder card is smaller, without screenshot
  buttons. Choosing Screen again on the card switches to the next display.
- Screenshots hide Scroder's main window while they are taken.
- The editor takes the look of the FilmCraft editor: grey panels on a black
  window with a blue outline on the panel in use, a blue accent, 12 px text,
  and FilmCraft's icons (Lucide, with its own drawings for the razor, mark
  in and out, go to in and out, markers and track headers).
- The title bar has Import, Edit and Export tabs after Home, the menus after
  them and the project's name in the middle; Export moves from a button to
  its tab.
- The Program monitor shows the time in blue with the framing beside it, the
  quality and the length on the right, a scrub bar with In, Out and the
  markers, and the transport as plain glyphs.
- The timeline has a Timeline menu for tracks, editing and zoom, the time
  and its switches above the track headers, blue V1 and A1 labels for the
  targeted tracks, M and S switches that light green and yellow, clips in
  their label colors, and a zoom bar with a grip at each end.
- The Media panel lists the project's media with a search field and Name,
  Frame Rate and Duration columns, and the Inspector has Effect Controls,
  Source, Scopes and Sequence tabs with its values in blue.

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

- Opening a project with Ctrl+O replaced the timeline without asking to save
  unsaved changes.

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
