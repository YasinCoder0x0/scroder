# Releasing Scroder

Releases are built and published by GitHub Actions. Pushing a tag `vX.Y.Z` runs
[`.github/workflows/release.yml`](.github/workflows/release.yml), which:

1. checks that the tag matches `version` in `Cargo.toml`,
2. builds on Windows, Linux (Ubuntu 22.04, for broad glibc compatibility) and macOS,
3. packages everything with FFmpeg included:

   | Platform | Files |
   | --- | --- |
   | Windows x64 | `Scroder-X.Y.Z-windows-x64-setup.exe` (Inno Setup), `Scroder-X.Y.Z-windows-x64-portable.zip` |
   | macOS (universal: Apple Silicon + Intel) | `Scroder-X.Y.Z-macos-universal.dmg` |
   | Linux x86_64 | `scroder_X.Y.Z-1_amd64.deb`, `scroder-X.Y.Z-1.x86_64.rpm`, `Scroder-X.Y.Z-linux-x86_64.AppImage`, `scroder-X.Y.Z-linux-x86_64.tar.gz` |

4. adds `THIRD-PARTY-LICENSES.txt` to every package and attaches the FFmpeg
   source code (`Scroder-X.Y.Z-ffmpeg-sources.tar.gz`),
5. writes `SHA256SUMS.txt` and publishes the release with
   [`.github/release-notes.md`](.github/release-notes.md) followed by the
   automatic changelog. Tags with a hyphen (`v0.2.0-beta.1`) become pre-releases.

Every push and pull request is also built and tested on all three systems by
[`.github/workflows/ci.yml`](.github/workflows/ci.yml).

## 1. Test the builds locally (optional)

The workflow builds each platform on its own runner, so you only need the
system you are on. To test the real packages without publishing anything, open
**Actions → Release → Run workflow** and download them from the run's
**Artifacts**.

Packages include `THIRD-PARTY-LICENSES.txt`; write it first on any system:

```sh
cargo install --locked --features cli cargo-about@0.9.3
sh scripts/third-party-licenses.sh
```

**Linux**

```sh
sudo apt install build-essential git nasm pkg-config zlib1g-dev libxcb1-dev \
  libxcb-shm0-dev libxcb-xfixes0-dev libxcb-shape0-dev libpulse-dev \
  libxkbcommon-dev libwayland-dev libgl1-mesa-dev
cargo test --locked
sh scripts/build-ffmpeg.sh target/ffmpeg/linux     # once; cached in target/
cargo build --release --locked
cargo install --locked cargo-deb@3.8.0 cargo-generate-rpm@0.21.1
cargo deb --no-build --output dist/ && cargo generate-rpm --output dist/
sh packaging/linux/appimage.sh                     # dist/Scroder-X.Y.Z-x86_64.AppImage
sh packaging/linux/install.sh                      # or install for your user
```

**macOS** (Xcode command line tools)

```sh
sh packaging/macos/bundle.sh --universal           # dist/Scroder-X.Y.Z-macOS-universal.dmg
```

**Windows** (Rust, Visual Studio C++ build tools, optionally Inno Setup 6)

```bat
package.bat
```

## 2. Release

```sh
# 1. Set the version (Cargo.toml), add the release date in
#    packaging/linux/scroder.metainfo.xml, move the "Unreleased" notes in
#    CHANGELOG.md under the new version, then refresh Cargo.lock:
cargo update -p scroder --offline

# 2. Commit the release setup / version bump
git add -A
git commit -m "Release v0.1.0"
git push origin main

# 3. Tag and push the tag: this starts the release workflow
git tag -a v0.1.0 -m "Scroder 0.1.0"
git push origin v0.1.0
```

Follow the run under **Actions → Release**. When it finishes, the release
appears at <https://github.com/YasinCoder0x0/scroder/releases> with all
packages and `SHA256SUMS.txt`. The first run builds FFmpeg from source on Linux
and macOS (about 15–25 minutes); later runs reuse the cached build.

If a run fails, fix the problem, then move the tag and push it again:

```sh
git tag -d v0.1.0 && git push origin :refs/tags/v0.1.0
git tag -a v0.1.0 -m "Scroder 0.1.0" && git push origin v0.1.0
```

Delete the draft or partial release on GitHub first if one was created.

## 3. Unsigned builds

The packages are not code-signed yet. Users see one extra prompt the first time:

- **Windows SmartScreen:** "Windows protected your PC" → **More info → Run
  anyway**. Warnings fade as a release gains downloads (reputation).
- **macOS Gatekeeper:** the app is ad-hoc signed but not notarized. On macOS 15+
  users open **System Settings › Privacy & Security** and click **Open Anyway**
  after the first attempt, or run
  `xattr -dr com.apple.quarantine /Applications/Scroder.app`.
- **Linux:** no prompt. Users can verify downloads with
  `sha256sum -c SHA256SUMS.txt --ignore-missing`.

## 4. Adding code signing later

Store certificates and passwords as GitHub **Actions secrets** (Settings →
Secrets and variables → Actions); never commit them.

**Windows**

- Get a code-signing certificate: [Azure Trusted Signing](https://learn.microsoft.com/azure/trusted-signing/)
  (low monthly cost, works in CI) or an OV/EV certificate from a certificate
  authority.
- In the Windows job, sign `dist\Scroder\Scroder.exe` before it is zipped and
  the installer after Inno Setup builds it, for example with
  `signtool sign /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 …` or
  Azure's `trusted-signing-action`. Inno Setup can also sign its uninstaller
  through the `SignTool` setting in `installer/scroder.iss`.

**macOS**

1. Join the Apple Developer Program and create a **Developer ID Application**
   certificate. Export it as a `.p12`.
2. Add secrets: the base64 of the `.p12`, its password, and a notarization
   credential (an App Store Connect API key, or Apple ID + app-specific
   password + team ID).
3. In the macOS job, import the certificate into a temporary keychain, then in
   `packaging/macos/bundle.sh` replace the ad-hoc `codesign --sign -` calls with
   `codesign --force --options runtime --timestamp --sign "Developer ID Application: …"`
   (helpers first, then the app; the hardened runtime needs entitlements for
   `com.apple.security.device.audio-input` and `com.apple.security.device.camera`),
   sign the `.dmg`, then run
   `xcrun notarytool submit dist/*.dmg --wait …` and `xcrun stapler staple dist/*.dmg`.

**Linux**

Packages do not need signing. To let users verify the checksums themselves,
sign `SHA256SUMS.txt` with GPG in the publish job and attach
`SHA256SUMS.txt.asc`.
