# Contributing to Scroder

Thanks for your interest in Scroder! Bug reports, ideas and pull requests are
all welcome.

## Reporting a bug

Open an [issue](https://github.com/YasinCoder0x0/scroder/issues) and include:

- your system (Windows, macOS or Linux, the version, and X11 or Wayland on
  Linux) and the Scroder version (Settings › About, or `scroder --version`),
- what you did, what you expected and what happened instead,
- screenshots or a short recording if the problem is visual.

Security problems should not be reported in public issues: see
[SECURITY.md](SECURITY.md).

## Suggesting a feature

Open an issue that describes the problem you want to solve, not only the
solution. That makes it easier to find the design that fits Scroder best.

## Working on the code

Scroder is written in Rust with [egui](https://github.com/emilk/egui). You need
Rust (stable) from <https://rustup.rs>, plus on Linux
`libxkbcommon-dev libwayland-dev libgl1-mesa-dev`.

```sh
cargo build
cargo test
cargo run                          # open the app
cargo run -- --edit video.mp4      # open a video in the editor
```

A development build uses the FFmpeg on your `PATH` (or set `SCRODER_FFMPEG`).

### Checking interface changes

Debug builds can save a screenshot of the window and quit, which makes layout
changes easy to compare:

```sh
SCRODER_UI_SNAPSHOT=recorder.png cargo run
SCRODER_UI_SNAPSHOT=editor.png SCRODER_UI_SNAPSHOT_EDITOR="select=1;playhead=2" cargo run -- --edit video.mp4
SCRODER_UI_SNAPSHOT=about.png SCRODER_UI_SNAPSHOT_SETTINGS=about cargo run
```

See `src/snapshot.rs` for all options. Please attach before and after
screenshots to pull requests that change the interface.

### Pull requests

1. Fork the repository and create a branch from `main`.
2. Keep each pull request to one change, and keep the code style of the
   surrounding code (`cargo fmt` formats Rust code).
3. Make sure `cargo build` and `cargo test` pass. Every pull request is also
   built and tested on Windows, macOS and Linux.
4. Describe what changed and why. Write commit messages as one sentence that
   says what the change does, like the existing history.

### Adding a dependency

Scroder ships the license notices of every Rust library it uses
(`THIRD-PARTY-LICENSES.txt`, written by `scripts/third-party-licenses.sh`). New
dependencies must use a license listed in `about.toml` (MIT, Apache 2.0, BSD,
zlib and similar). Copyleft libraries (GPL, LGPL, MPL) cannot be linked into
the app.

## License

Scroder is released under the [MIT License](LICENSE). By contributing, you
agree that your contributions are released under the same license.
