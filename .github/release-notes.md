## Download

| System | File |
| --- | --- |
| Windows 10 (1809+) / 11 | `Scroder-<version>-windows-x64-setup.exe` (installer) or `…-portable.zip` |
| macOS 11+ (Apple Silicon and Intel) | `Scroder-<version>-macos-universal.dmg` |
| Ubuntu, Debian, Mint, Pop!_OS | `scroder_<version>-1_amd64.deb` (double-click to install) |
| Fedora, openSUSE | `scroder-<version>-1.x86_64.rpm` (double-click to install) |
| Any Linux distribution | `Scroder-<version>-linux-x86_64.AppImage` (runs without installing) |

Every package includes FFmpeg and everything else Scroder needs, so there is nothing else to
install. See [CHANGELOG.md](https://github.com/YasinCoder0x0/scroder/blob/main/CHANGELOG.md) for
what changed. Scroder is MIT licensed; the source code of the bundled FFmpeg is attached below as
`Scroder-<version>-ffmpeg-sources.tar.gz`. The `scroder-<version>-linux-x86_64.tar.gz` archive is also available for installing
from a terminal with `./install.sh`.

### First launch

- **Windows:** if SmartScreen says "Windows protected your PC", click **More info → Run anyway**.
- **Linux AppImage:** right-click the file, open **Properties → Permissions** and allow it to run
  as a program (or run `chmod +x Scroder-*.AppImage`), then double-click it.
- **macOS:** open the disk image and drag Scroder to Applications. If macOS says the app
  "cannot be opened" or "is damaged", open **System Settings → Privacy & Security**, scroll down
  and click **Open Anyway**, or run `xattr -dr com.apple.quarantine /Applications/Scroder.app`.
  Then allow **Screen & System Audio Recording** for Scroder when asked.

### Verify your download

`SHA256SUMS.txt` lists a checksum for every file:

```sh
sha256sum -c SHA256SUMS.txt --ignore-missing        # Linux
shasum -a 256 -c SHA256SUMS.txt --ignore-missing    # macOS
```

On Windows (PowerShell): `Get-FileHash .\Scroder-<version>-windows-x64-setup.exe`, then compare with
the matching line.
