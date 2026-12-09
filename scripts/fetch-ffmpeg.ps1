# Downloads the FFmpeg build that ships inside the Windows packages, so the
# editor works without the user installing anything else.
#
#   powershell -ExecutionPolicy Bypass -File scripts\fetch-ffmpeg.ps1 -Destination dist\Scroder\ffmpeg
#
# The archive is pinned by version and SHA-256. Set SCRODER_FFMPEG_ZIP to a
# local copy of the archive to build offline.
param(
    [Parameter(Mandatory = $true)][string]$Destination
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$Version = '9.1'
$Sha256 = 'b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd'
$Url = "https://github.com/GyanD/codexffmpeg/releases/download/$Version/ffmpeg-$Version-essentials_build.zip"

$work = Join-Path ([System.IO.Path]::GetTempPath()) ("scroder-ffmpeg-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $zip = Join-Path $work 'ffmpeg.zip'
    if ($env:SCRODER_FFMPEG_ZIP) {
        Copy-Item $env:SCRODER_FFMPEG_ZIP $zip
    } else {
        Write-Host "Downloading FFmpeg $Version"
        Invoke-WebRequest -Uri $Url -OutFile $zip -UseBasicParsing
    }
    $actual = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
    if ($actual -ne $Sha256) {
        throw "FFmpeg checksum mismatch: expected $Sha256, got $actual"
    }

    Expand-Archive -Path $zip -DestinationPath $work
    $root = Join-Path $work "ffmpeg-$Version-essentials_build"
    New-Item -ItemType Directory -Force -Path $Destination | Out-Null
    foreach ($exe in 'ffmpeg.exe', 'ffprobe.exe') {
        Copy-Item (Join-Path $root "bin\$exe") $Destination -Force
    }
    Copy-Item (Join-Path $root 'LICENSE') (Join-Path $Destination 'LICENSE.txt') -Force
    @"
FFmpeg $Version bundled with Scroder (GPL-3.0-or-later)

Scroder runs these programs as separate processes to read, preview and
export media. They are distributed under the license in LICENSE.txt.

Build: https://www.gyan.dev/ffmpeg/builds/ (essentials build $Version)
Corresponding source code: https://ffmpeg.org/releases/ffmpeg-$Version.tar.xz
and the library sources listed at https://www.gyan.dev/ffmpeg/builds/

The FFmpeg source code is also attached to every Scroder release as
Scroder-<version>-ffmpeg-sources.tar.gz:
https://github.com/YasinCoder0x0/scroder/releases
"@ | Set-Content -Encoding UTF8 (Join-Path $Destination 'README.txt')
    Write-Host "FFmpeg $Version installed to $Destination"
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
