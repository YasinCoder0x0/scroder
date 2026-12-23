# Changelog

All notable changes to Scroder are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.3] - 2026-12-23

### Fixed

- Recordings did not start on Linux and macOS: the FFmpeg included in the
  packages refused an option Scroder gave it, with "Option thread_queue_size
  … cannot be applied to input url". Builds using an older FFmpeg installed
  on the system were not affected.

## [0.2.2] - 2026-12-23

### Added

- The Source tab shows the waveform of a sound file, and says "No preview"
  for a file that could not be read instead of loading forever.

### Changed

- With Region chosen, the recorder card reads "Area · chosen when you start".
- The caption dialogs open in the project's folder, or else the projects or
  recordings folder.
- Copying a clip on the timeline also puts its name on the clipboard.
- Screenshots in the recordings list have a purple icon instead of a green
  one.

### Fixed

- The cursor, clicks and shortcuts recorded beside a video ran behind the
  picture by the time FFmpeg took to start, so zooms, click ripples and the
  editable cursor came late, and the first moments of a recording were
  missing from them.
- A recording could open on Scroder's main window still leaving the screen.
- F9, F10 and F11, Scroder's own shortcuts for record, pause and screenshot,
  showed up among the shortcuts on screen.
- On Linux with X11 and no compositor, the window chooser's tiles showed the
  chooser itself instead of each window.
- On Linux with X11, Scroder did not recognize its own windows, so it hid
  itself when one was chosen for a recording or screenshot.
- While picking an area, the size tag could sit under the hint at the top of
  the screen.
- After a capture, the screenshot window came back behind the main window
  and in another place.
- Videos filmed upright on a phone were stretched or squeezed.
- Unsaved edits were backed up for recovery only while the editor was being
  redrawn, so the last edits before leaving it alone could be lost in a
  crash.
- Changing the sequence's shape, framing, size or frame rate did not redraw
  the Program monitor or mark the project as changed, and an opened project
  showed no picture once its media had been read.
- Clicking an effect in the Effects tab did not apply it to the selected
  clip; only dragging did.
- When one caption was hidden behind another, the captions after it came on
  late.
- Blur, Pixelate and other effects measured in pixels looked different in the
  Program monitor than in the export.
- Ripple edits (Shift+Delete, Q, W and speed changes) on a clip without
  sound, such as a title, also moved the later clips with sound on its audio
  track, and likewise for a clip without a picture.
- A clip or zoom block being moved or trimmed lagged a few pixels behind the
  pointer.
- Ctrl+V did not paste a copied clip when the clipboard held an image, such
  as after a screenshot, or nothing at all.

## [0.2.1] - 2026-12-11

### Added

- Record and screenshot buttons in the editor's title bar, next to Settings.
- Scroder's own main window can be recorded and captured on every system, and
  turning off **Hide while capturing** (formerly Hide while recording) keeps
  Scroder on screen for screenshots of an area or display too.

### Changed

- The logos have rounded corners.
- A trim stops at the next clip on the same track instead of running over it.
- Dragging the playhead, a clip or a trim handle past either end of the
  timeline scrolls it, and during playback the timeline turns the page when
  the playhead leaves the view.

### Fixed

- On Windows, Scroder opened with a terminal window, and closing the terminal
  closed Scroder.
- Clips that started before the part of the timeline in view were drawn over
  the track headers and took their clicks, and ruler marks spilled into the
  corner above them.

## [0.2.0] - 2026-12-11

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
- Recordings remember the pointer and keyboard: Scroder records where the
  cursor was, its shape, the clicks, the shortcuts pressed and which program
  was in front, in a `.events.json` file beside the video. Typing is kept
  only as moments, never as the keys. On Windows, X11 and macOS (with Input
  Monitoring allowed); not on Wayland.
- An editable cursor: with Settings › Editable cursor on, the cursor is left
  out of the recording and drawn by the editor, so its size, smoothing,
  hiding when still, highlight and click ripples can be changed afterwards.
- Automatic zooms: clicks and typing that stay in one place become smooth
  zooms that follow the cursor. They show as green blocks under the clip on
  the timeline, where they can be moved and stretched, and in a new Screen
  tab of Effect Controls, where they can be added, removed, made stronger or
  pointed at a spot by clicking the Program monitor.
- Backgrounds: a screen recording can sit on a gradient or color with
  padding, rounded corners and a shadow.
- Shortcuts on screen: the keyboard shortcuts pressed appear as keycaps at
  the bottom of the picture.
- Remove Pauses, in the Timeline menu and a clip's menu, cuts silences
  longer than 0.7 s out of a clip and closes the gaps, in one undo step.
- Timeline › Chapters from Programs adds a chapter marker wherever the
  recording moved to another program, named after it.
- Exporting a screen recording in another shape (9:16, 1:1) frames the
  picture around the cursor instead of letterboxing it.
- Simple mode, where the editor opens: the preview, a short timeline and
  one panel with the video's shape, the zooms, cursor and background,
  pause removal, chapters and Export. **Full** in the title bar shows every
  panel and tool.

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
- A new look for the editor: graphite panels with a green cast on a near
  black window, a deep purple (#7000D3) with white text for the accent and
  the panel in use, light purple timecodes, an amber playhead, teal, rose and
  slate clips, 12 px text, 4 px corners on controls and 6 px on panels.
- New logos in the accent's purple: a play button for Scroder, a record
  light for the recorder window and a lens for the screenshot window, each in
  a glass shape. The recorder and screenshot windows show theirs in the
  taskbar.
- New icons: Lucide for general actions, and Scroder's own drawings for the
  editing tools, the transport and the track headers, all with a 2 px
  stroke and centred in their buttons.
- The title bar has Simple and Full after Home, the menus after them, the
  project's name in the middle, and a purple Export button on the right.
- The Program monitor shows the time with the framing beside it, the
  quality and the length on the right, a scrub bar with In, Out and the
  markers, and the transport as plain glyphs.
- The timeline has a Timeline menu for tracks, editing and zoom, the time
  and its switches above the track headers, purple V1 and A1 labels for the
  targeted tracks, M and S switches that light green and yellow, clips in
  their label colors, and a zoom bar with a grip at each end.
- The Media panel lists the project's media with a search field and Name,
  Frame Rate and Duration columns, and the Inspector has Effect Controls,
  Source, Scopes and Sequence tabs with its values in light purple.

- Larger icons in the capture card, the recorder and the editor toolbars.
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
- A new recorder card, laid out like a toolbar: the source (Screen,
  Window, Region) as one segmented control, system audio, microphone and
  camera as switches whose icons show when they are off, and a red Record
  button with its shortcut. While recording it shows the time with Restart,
  Pause and Stop, and afterwards Show in Folder, Close and Open in Editor,
  all in the same style.
- The start screen's actions have square icon badges, and New Recording a
  record symbol (a ring around a dot).
- Notices are amber instead of red, since they are not crashes.
- The capture card always opens, even when no window is selected yet.

### Fixed

- Icons sat off centre in their buttons, by up to 4 px for the selection
  tool: the icon font gave every icon a left side bearing of 0. Filled
  icons with an outline, such as the selection tool, also drew hollow.
- The note beside Settings' Done button touched the button.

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

[Unreleased]: https://github.com/YasinCoder0x0/scroder/compare/v0.2.3...HEAD
[0.2.3]: https://github.com/YasinCoder0x0/scroder/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/YasinCoder0x0/scroder/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/YasinCoder0x0/scroder/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/YasinCoder0x0/scroder/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/YasinCoder0x0/scroder/releases/tag/v0.1.0
