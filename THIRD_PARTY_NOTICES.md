# Third-party notices

Transcriber is MIT licensed. It uses the following models, libraries and tools. This list is
kept by hand; each project's own page is the authority for its license terms.

## Speech and speaker models (downloaded on first use, not part of the installer)

| Model | Author | License | Where from |
|---|---|---|---|
| GigaAM v3 (end-to-end RNN-T), Russian | SberDevices | MIT | ONNX conversion by Ilya Stupakov: huggingface.co/istupakov/gigaam-v3-onnx |
| Parakeet-TDT-0.6B-v3, English and 24 European languages | NVIDIA | CC BY 4.0 | ONNX conversion by Ilya Stupakov: huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx |
| WeSpeaker ResNet34-LM speaker embeddings | WeSpeaker authors | CC BY 4.0 (see the model page) | ONNX build: huggingface.co/onnx-community/wespeaker-voxceleb-resnet34-LM |
| Silero VAD | Silero Team | MIT | included in the app |

Attribution required by CC BY 4.0:

- *Parakeet-TDT-0.6B-v3* is (c) NVIDIA, licensed under
  [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The copy used here is an ONNX
  conversion, quantized to 8-bit integers for the standard download. The app does not imply
  endorsement by NVIDIA.
- *WeSpeaker ResNet34-LM* is licensed under CC BY 4.0 by its authors; the copy used here is an
  ONNX build of the published weights.

The models are fetched at pinned revisions and every file is checked against a pinned SHA-256
before use (see `crates/asr-core/src/models.rs`).

## Code and data included in the app

- **onnx-asr** (Ilya Stupakov, MIT): the small ONNX feature-extraction graphs in
  `crates/asr-core/assets/` (`gigaam_v3.onnx`, `nemo128.onnx`, `wespeaker_fbank.onnx`) come from
  this project, and the decoding code in `crates/asr-core` follows its reference implementation.
- **ONNX Runtime** (Microsoft, MIT), through the **ort** crate (pykeio, MIT or Apache-2.0).
- **Silero VAD** model `silero_vad.onnx` (Silero Team, MIT).
- **Tauri** (MIT or Apache-2.0), **React** (MIT), **cpal** and **hound** (Apache-2.0),
  **ExcelJS** and **docx** (MIT), **lucide** icons (ISC), and the other Rust and npm
  dependencies listed in `src-tauri/Cargo.lock` and `package-lock.json`.

## ffmpeg

The installers bundle a static build of [FFmpeg](https://ffmpeg.org), prepared by the
[ffmpeg-static](https://github.com/eugeneware/ffmpeg-static) project (release `b6.1.1`). These
builds are licensed under the GNU GPL. FFmpeg runs as a separate program; the app only starts
it to decode audio. FFmpeg's source code is available from ffmpeg.org, and the build's own
license and notes are published with the release linked above.

## Downloaded at runtime, not distributed

- **yt-dlp** (Unlicense) is downloaded from its official GitHub releases the first time you use
  "Get audio from a link", and checked against the checksum the release publishes.
