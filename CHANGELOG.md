# Changelog

## [0.2.0] - 2026-12-16

### Added

- Native Rust speech recognition with GigaAM v3 for Russian and Parakeet v3 for English and
  other supported European languages.
- Speaker voice library for recognising named speakers in later recordings.
- Microphone and system-audio recording.
- URL audio import through a verified, downloaded copy of yt-dlp.
- Word-level timing and confidence review, vocabulary hints, transcript history, and exports to
  Excel, Word, HTML, text, CSV, JSON, SRT, and VTT.
- Cross-platform release builds for Windows x64, macOS Apple Silicon, and Linux x64.

### Changed

- Removed the retired Python engine and separate engine process.
- Model downloads are resumable and verify pinned SHA-256 checksums before use.
- Release documentation now covers privacy, third-party notices, and the planned Windows signing
  process.

### Release verification

Release installers are accompanied by a platform-specific `SHA256SUMS-<platform>.txt` file. Verify
a downloaded artifact with the SHA-256 tool available on your operating system before installing it.
