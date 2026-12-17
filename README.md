# Meeting Annotator

Meeting Annotator records or imports meeting audio, transcribes it by speaker, and generates editable notes from the transcript. The desktop app stores meetings on the computer. Voice detection and speaker separation run locally. Transcription can use local Whisper, OpenAI, OpenRouter, or a self-hosted server.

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

Copy [`.env.example`](.env.example) to `.env` in the repository root for development. An installed desktop app can load `.env` from its user data directory under `meeting-annotator/` if the file is absent from its working directory and parents. Provider and model selection are configured by the developer via `.env`, not exposed in user Settings.

| Variable | Use |
| --- | --- |
| `OPENAI_API_KEY` | Default cloud provider when set: uses OpenAI Whisper (`whisper-1`) for transcription and GPT Luna (`gpt-6-luna`) for notes and Ask meetings. |
| `ANNOTATOR_PROVIDER` | Optional developer switch: `openai`, `openrouter`, or `local`. When omitted, uses `ANNOTATOR_API_BASE_URL` if set, then `OPENAI_API_KEY`, then `OPENROUTER_API_KEY`, otherwise local Whisper. |
| `OPENROUTER_API_KEY` | Enables OpenRouter transcription (`openai/whisper-large-v3`) and notes (`deepseek/deepseek-v3.2`) when selected by the developer. |
| `ANNOTATOR_ASR_MODEL` / `ANNOTATOR_NOTES_MODEL` | Optional developer model overrides for the active provider. |
| `ANNOTATOR_API_BASE_URL` | Optional OpenAI-compatible server for self-hosted transcription and notes. |
| `ANNOTATOR_API_KEY` | Optional bearer token for a self-hosted server. |
| `ANNOTATOR_MODELS_DIR` | Overrides the local model directory, which defaults to `meeting-annotator/models` under the user data directory. |

Use desktop Settings to choose audio devices, transcription language, UU PDP privacy redaction, and audio retention. Notes and Ask meetings require `OPENAI_API_KEY` or `OPENROUTER_API_KEY` (or a configured server) in `.env`.

## Desktop app

```sh
cd app
npm run tauri dev
```

Download the required speech models when prompted. Online recording uses a Core Audio process tap on macOS 14.2 or later and WASAPI loopback on Windows. On macOS, system audio works with speakers, AirPods, Bluetooth headsets, and USB headsets. On Linux, use microphone recording or import an audio file.

Run `npm run tauri build` from `app/` on the target OS. Tauri is configured for `.app` and DMG on macOS, MSI and NSIS on Windows, and DEB, RPM, and AppImage on Linux.

## CLI

Run these examples from the repository root. Use `models list` to see the model keys and download the models needed by your chosen engine.

```sh
cargo run -p annotator-cli -- models list
cargo run -p annotator-cli -- models download MODEL_KEY
cargo run -p annotator-cli -- transcribe meeting.wav --out output
cargo run -p annotator-cli -- live meeting.wav
cargo run -p annotator-cli -- notes output/meeting.json --out output
```

`transcribe` and `live` default to local Whisper unless `--engine openai`, `--engine openrouter`, `--base-url`, or `ANNOTATOR_API_BASE_URL` selects an API endpoint. `notes` uses `--base-url` or `ANNOTATOR_API_BASE_URL` if set, then `ANNOTATOR_PROVIDER`, then OpenAI (`OPENAI_API_KEY`), then OpenRouter (`OPENROUTER_API_KEY`). Run any subcommand with `--help` for its options.

## Checks and evaluation

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
(cd app && npm test && npm run typecheck && npm run build)
(cd eval && uv run --locked pytest -q)
```

`npm run typecheck` checks the frontend and its Node test files. The production build runs the same checks before bundling.

From `eval/`, run `uv run --locked -m meeting_eval.run --help` for the benchmark commands.

- [Glossary](GLOSSARY.md)
- [Desktop usage](docs/usage.md)
- [Architecture decisions](docs/adr/)
- [Model evaluation results](eval/results/REPORT.md)
