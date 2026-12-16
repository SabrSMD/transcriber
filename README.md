# Transcriber

A fully local desktop app that transcribes speech from video and audio files, splits the
transcript by speaker, and exports it as a spreadsheet, subtitles, a Word document and more.
Russian is the focus: it uses a dedicated Russian model (GigaAM v3). English and 24 other
European languages use NVIDIA's Parakeet v3.

Everything runs on your computer. The network is used only to download the speech models the
first time you use a language, and, if you choose, to fetch the audio of a web link.

## Features

- **Transcription** of video and audio files, batch queue with progress and cancel.
- **Languages:** Russian (GigaAM v3), English and 24 other European languages (Parakeet v3).
- **Speakers:** automatic speaker separation with a speaker-count picker; fix a few lines by
  hand and "Re-label from my corrections" applies them to the rest.
- **Review tools:** words the recognizer was unsure of are highlighted, and invented one-word
  lines on non-speech sounds are dropped. An optional list of names and terms makes the Russian
  engine favour those spellings.
- **Editing:** per-line text edits, notes, merge, split, speaker rename and reassignment,
  playback synced to the transcript.
- **Export:** Excel cue sheet (.xlsx), Word (.docx), web page (.html, prints to PDF), plain text
  (.txt), subtitles (.srt, .vtt), spreadsheet data (.csv) and data (.json).
- **Get audio from a link** (via yt-dlp, downloaded on first use) and **record** a microphone or
  system audio.

There is no telemetry, analytics, crash reporting, or automatic update check. See [Privacy](#privacy)
for the network connections made when you explicitly use downloads or link import.

## Stack

| Layer | Tech |
|---|---|
| Frontend | React + TypeScript + Vite |
| Desktop shell | Tauri v2 (Rust) |
| Speech engine | Rust + ONNX Runtime (`crates/asr-core`), compiled into the app |
| Media | static ffmpeg, bundled as a Tauri sidecar named `transcriber-ffmpeg` |

There is no Python and no separate engine process. The engine decodes audio through ffmpeg,
finds speech with Silero VAD, recognizes it with GigaAM v3 (Russian) or Parakeet v3 (other
languages), and separates speakers with WeSpeaker voiceprints.

## Models and disk space

Models are downloaded the first time a language is used, with progress, resume after an
interruption and a SHA-256 check of every file. They are stored in the app's data folder.

| Use | Download |
|---|---|
| Russian, standard (int8) | about 253 MB (includes the speaker model) |
| Russian, maximum accuracy (fp32) | about 920 MB |
| English and other European languages | about 700 MB |

The installer itself is small, since no models or Python runtime are inside it.

## Installing

Download the installer for your platform from the
[Releases page](https://github.com/SabrSMD/transcriber/releases/latest). The builds are not
code-signed yet, so each platform needs one extra step on first install.

**Windows** - before running the downloaded `.msi` or `.exe`, right-click it, choose
**Properties**, tick **Unblock** and press OK. On Windows 11 with **Smart App Control** turned
on, an unsigned program can be blocked outright; signing the builds is planned. If a freshly
installed or built copy is refused once, starting it again normally works.

**macOS** (Apple Silicon, macOS 13.4 or newer) - open the `.dmg` and drag `Transcriber.app` into
`Applications`. The app is signed ad hoc, not notarized, so macOS will not open it with a
double-click the first time:
- macOS 14 and earlier: right-click (Control-click) the app, choose **Open**, then **Open** again.
- macOS 15 and later: try to open it once, then go to **System Settings > Privacy & Security**,
  scroll down and press **Open Anyway** next to Transcriber.
- If macOS still says the app is damaged, run `xattr -cr /Applications/Transcriber.app` in
  Terminal and open it again.

Microphone and system-audio recording ask for permission the first time you press Record.
Recording system audio requires macOS 14.6 or newer.

**Linux** (x86_64) - install the `.deb` with `sudo dpkg -i Transcriber_*.deb`, then
`sudo apt --fix-broken install` if it reports missing dependencies. The speech engine's bundled
ONNX Runtime requires glibc 2.38 or newer, so use Ubuntu 24.04, Debian 13, or another distribution
with glibc 2.38+.

## Building from source

Requirements: Node.js (LTS), Rust (via rustup), and the native toolchain for your OS (MSVC
build tools on Windows, Xcode command line tools on macOS, and on Linux the Tauri packages plus
`libasound2-dev`; the exact list is in `.github/workflows/build.yml`). Linux release builds need
glibc 2.38+ because of the bundled ONNX Runtime.

The app needs a static ffmpeg binary under `src-tauri/binaries/`, named for your platform:

| Platform | File name |
|---|---|
| Windows (x64) | `transcriber-ffmpeg-x86_64-pc-windows-msvc.exe` |
| macOS (Apple Silicon) | `transcriber-ffmpeg-aarch64-apple-darwin` |
| Linux (x64) | `transcriber-ffmpeg-x86_64-unknown-linux-gnu` |

The release workflow downloads a pinned build and verifies its checksum; for local work you can
copy any ffmpeg binary there. In development the app also falls back to `ffmpeg` on your PATH.

```bash
npm install
npm run tauri dev      # run in development
npm run tauri build    # packaged installer
```

Installers land under `src-tauri/target/release/bundle/` (`msi/` and `nsis/` on Windows, `dmg/`
on macOS, `deb/` on Linux). Releases are built by `.github/workflows/build.yml` on every `v*`
tag, and the workflow can also be started by hand from the Actions tab to test a build.

Each platform's release artifacts include a `SHA256SUMS-<platform>.txt` file beside the installers.
Verify the checksum for your download before installing it; on Linux/macOS use
`shasum -a 256 -c SHA256SUMS-<platform>.txt` from the directory containing the artifact, and on
Windows use `Get-FileHash` in PowerShell.

A command-line tool for trying the engine without the app lives in
`crates/asr-core/examples/transcribe.rs`.

## Code signing

Windows builds are not signed yet; free signing through the SignPath Foundation is being
prepared. The policy, the team roles and the setup steps are in
[docs/CODE_SIGNING.md](docs/CODE_SIGNING.md).

## Privacy

Transcription, speaker separation and everything else happen on your machine; the audio never
leaves it. Downloads go to Hugging Face (speech models), GitHub (the ffmpeg build used by
releases, and the link downloader) and the sites whose links you paste.

The app does not collect analytics, telemetry, crash reports, or usage information, and it does
not check for updates automatically. Network access occurs only when you download speech models,
use link import, or run a release build workflow on GitHub.

## Licenses

The app is MIT licensed. Third-party models, libraries and tools, including the licenses that
require attribution, are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
