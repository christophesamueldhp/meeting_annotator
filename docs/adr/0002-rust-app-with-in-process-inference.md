# The app is Rust and Tauri with inference in-process, and Python stays in eval/

The app is a Tauri 2 desktop app with a Rust core and a React webview. VAD, diarization and local ASR run inside the Rust process through sherpa-onnx and whisper.cpp, with no Python runtime and no sidecar binaries. We decided this on 2026-09-25 when the legacy Python/React app was rebuilt. The engines are C++ either way, so Python bought no speed. It made distribution hard. PyTorch adds 0.5 to 4 GB, macOS notarization is fragile, and the installers are poor for non-technical staff on mixed Mac and Windows laptops.

Python remains only in the offline evaluation code in `eval/`, which runs through `uv` and is never shipped to employees.
