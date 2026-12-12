# Meeting Annotator

Meeting Annotator records or imports meeting audio, transcribes it by speaker, and generates editable notes from the transcript. The desktop app stores meetings on the computer. Voice detection and speaker separation run locally. Transcription can use local Whisper, OpenRouter, or a self-hosted server.

## Repository layout

| Path | Contents |
| --- | --- |
| [core/annotator-core](core/annotator-core/) | Audio processing, transcription, speaker separation, notes, and model storage |
| [core/annotator-cli](core/annotator-cli/) | `annotator` command-line tool |
| [app](app/) | React frontend and Tauri desktop app |
| [eval](eval/) | Python tests and model benchmarks |
| [docs](docs/) | Usage guide and architecture decisions |

## Local setup

Install stable Rust with Clippy, a native C/C++ toolchain, CMake, the current Node.js 22 release with npm, and `uv` with Python 3.12 or later for evaluation. Install the [Tauri platform prerequisites](https://v2.tauri.app/start/prerequisites/) for desktop builds.

From the repository root, enable the pre-push hook and install the frontend dependencies.

```sh
git config core.hooksPath .githooks
(cd app && npm ci)
```

## Configuration

Copy [`.env.example`](.env.example) to `.env` in the repository root for development. An installed desktop app can load `.env` from its user data directory under `meeting-annotator/` if the file is absent from its working directory and parents.

| Variable | Use |
| --- | --- |
| `OPENROUTER_API_KEY` | Enables desktop transcription and notes at the default OpenRouter endpoint. Also used by CLI `notes` and `--engine openrouter` at that endpoint. |
| `ANNOTATOR_API_BASE_URL` | Selects an OpenAI-compatible server for transcription and notes. The desktop API base URL setting and CLI `--base-url` take precedence. |
| `ANNOTATOR_API_KEY` | Optional bearer token for a self-hosted server. |
| `ANNOTATOR_MODELS_DIR` | Overrides the local model directory, which defaults to `meeting-annotator/models` under the user data directory. |

Use desktop Settings to choose audio devices, audio retention, transcription language, glossary, and the local live draft. Set the API base URL and save an API key in Settings to change processing for new work without restarting. The desktop app stores OpenRouter and self-hosted keys separately in macOS Keychain, Windows Credential Manager, or a Linux Secret Service provider. A stored key takes precedence over the matching environment variable. CLI credentials come from the environment. Notes require OpenRouter or a self-hosted server.

## Desktop app

```sh
cd app
npm run tauri dev
```

Download the required speech models when prompted. Online recording uses a Core Audio process tap on macOS 14.2 or later and WASAPI loopback on Windows. On macOS, system audio works with speakers, AirPods, Bluetooth headsets, and USB headsets. On Linux, use microphone recording or import an audio file. Linux builds require the D-Bus development libraries for Secret Service support.

Run `npm run tauri build` from `app/` on the target OS. Tauri is configured for `.app` and DMG on macOS, MSI and NSIS on Windows, and DEB, RPM, and AppImage on Linux. CI runs the Rust workspace checks on macOS.

## CLI

Run these examples from the repository root. Use `models list` to see the model keys and download the models needed by your chosen engine.

```sh
cargo run -p annotator-cli -- models list
cargo run -p annotator-cli -- models download MODEL_KEY
cargo run -p annotator-cli -- transcribe meeting.wav --out output
cargo run -p annotator-cli -- live meeting.wav
cargo run -p annotator-cli -- notes output/meeting.json --out output
```

`transcribe` and `live` default to local Whisper unless an API base URL is configured. `notes` uses the configured server or OpenRouter. Run any subcommand with `--help` for its options.

## Checks and evaluation

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
(cd app && npm test && npm run typecheck && npm run build)
(cd eval && uv run --locked pytest -q)
```

From `eval/`, run `uv run --locked -m meeting_eval.run --help` for the benchmark commands.

- [Glossary](GLOSSARY.md)
- [Desktop usage](docs/usage.md)
- [Architecture decisions](docs/adr/)
- [Model evaluation results](eval/results/REPORT.md)
