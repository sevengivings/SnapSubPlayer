# Third-Party Notices

SnapSubPlayer is licensed under the **GNU General Public License v3.0 or later** (see [LICENSE](LICENSE)).

This project integrates or downloads the following third-party software and models:

| Component | Source | License | Distribution |
| --- | --- | --- | --- |
| `tinyasr` Rust engine | https://github.com/dkaraush/tinyasr | GPL-3.0-or-later | Linked via Cargo |
| `TelegramMessenger/TinyASR` models (`*.tzf.gz`, `tinylid.bin.gz`) | https://huggingface.co/TelegramMessenger/TinyASR | GPL-3.0-or-later | Downloaded on demand |
| Silero VAD (`silero_vad.onnx.gz`) | https://github.com/snakers4/silero-vad | MIT | Downloaded on demand |
| `llama.cpp` (`llama-server`) | https://github.com/ggml-org/llama.cpp | MIT | Downloaded on demand by `snapsub setup` (CUDA 12.4 on Windows, Metal arm64 on macOS) |
| `tencent/Hy-MT3` GGUF models | https://huggingface.co/tencent/Hy-MT3-7B-GGUF | Tencent model license (check repo `LICENSE.txt`) | Downloaded on demand |
| `mpv` | https://github.com/shinchiro/mpv-winbuild-cmake | GPL-2.0+ / LGPL (build-dependent) | Downloaded on demand by `snapsub setup` |
| `ModernZ` OSC (`modernz.lua`, `modernz-icons.ttf`) | https://github.com/Samillion/ModernZ | LGPL-2.1 (Fluent System Icons: MIT) | Downloaded on demand into `runtime/mpv-config/` |
| `ffmpeg` | https://github.com/GyanD/codexffmpeg | GPL-3.0 / LGPL (build-dependent) | Downloaded on demand on Windows into `runtime/ffmpeg/` (or uses installed `ffmpeg`) |
| `Khronos OpenXR Loader for Android` | https://github.com/KhronosGroup/OpenXR-SDK-Source | Apache-2.0 | Linked via Gradle Prefab (Android/Quest) |
| `AndroidX Media3 (ExoPlayer)` | https://github.com/androidx/media | Apache-2.0 | Linked via Gradle (Android/Quest) |

Users are responsible for reviewing the license terms of each model and binary before redistributing bundles.
