# Desktop app (sub-project 2a) implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A macOS Tauri 2 app that records the microphone (or imports a file), runs the local final pass from `annotator-core`, and lets the user rename speakers, move segments, edit text, play audio and export Markdown/JSON/DOCX.

**Architecture:** The Cargo workspace moves to the repo root so the new crate `app/src-tauri` (`annotator-app`) shares the build with `annotator-core`. The app crate is a library of window-independent modules (`library`, `recorder`, `jobs`, `setup`, `export`) plus a thin Tauri layer (`commands`, `lib.rs`). The React + TypeScript UI in `app/src` talks to it through Tauri commands and events.

**Tech stack:** Rust 2024, Tauri 2, cpal, hound, docx-rs, annotator-core (whisper-rs, sherpa-onnx, rubato); React 19, TypeScript, Vite.

**Spec:** `docs/superpowers/specs/2026-09-27-desktop-app-design.md`

---

## Conventions for every task

- Shell setup: every command needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`; run cargo from the repo root `/Users/christophesamueldhp/Desktop/Project/meeting_annotator`.
- Never read, print or commit `.env`.
- Branch: `feat/desktop-app`. **Implementers stage only (`git add <paths>`); the controller commits** with the message given in the task, using a pathspec, and ends it with the session's attribution lines.
- Artifacts (code, comments, commit messages) are English.
- Minimal code: nothing beyond the task. Comments only where the reason isn't obvious.
- Tests first; run them and see them fail before implementing.

## File map

| Path | Responsibility |
|---|---|
| `Cargo.toml` (moved from `core/`) | Workspace: `core/annotator-core`, `core/annotator-cli`, `app/src-tauri` |
| `core/annotator-core/src/audio.rs` | + `StreamResampler` (chunked 16 kHz resampling for capture) |
| `core/annotator-core/src/models.rs` | + `ModelStore::is_ready`, `ModelStore::ensure_with_progress` |
| `app/package.json`, `app/vite.config.ts`, `app/tsconfig.json`, `app/index.html` | Frontend build |
| `app/src-tauri/Cargo.toml`, `build.rs`, `tauri.conf.json`, `Info.plist`, `capabilities/default.json`, `icons/` | Tauri crate config |
| `app/src-tauri/src/main.rs` | Calls `annotator_app::run()` |
| `app/src-tauri/src/lib.rs` | Tauri builder, state, startup recovery, window events |
| `app/src-tauri/src/library.rs` | Meeting folders, meta/transcript IO, speaker names, edits |
| `app/src-tauri/src/export.rs` | Markdown, JSON, DOCX export |
| `app/src-tauri/src/recorder.rs` | WAV sink, header recovery, cpal capture |
| `app/src-tauri/src/setup.rs` | Required models, missing check, download with throttled progress |
| `app/src-tauri/src/jobs.rs` | Final-pass queue worker |
| `app/src-tauri/src/commands.rs` | Tauri commands and event names |
| `app/src/main.tsx`, `App.tsx` | Entry, setup gate, layout A |
| `app/src/api.ts` | Typed wrappers for commands and events |
| `app/src/strings.ts` | All UI text |
| `app/src/styles.css` | Styles |
| `app/src/components/*.tsx` | Sidebar, SetupScreen, RecordingPane, ProgressPane, StatusPane, TranscriptPane, Confirm, Toast |

---

### Task 1: Move the Cargo workspace to the repo root

**Files:**
- Move: `core/Cargo.toml` to `Cargo.toml`, `core/Cargo.lock` to `Cargo.lock`
- Modify: `.gitignore`, `eval/meeting_eval/parity.py:3`

- [ ] **Step 1: Move the manifest and lockfile**

```bash
git mv core/Cargo.toml Cargo.toml
git mv core/Cargo.lock Cargo.lock
mv core/target target   # untracked build cache; reuses what it can
```

- [ ] **Step 2: Point the workspace members at `core/`**

`Cargo.toml` becomes:

```toml
[workspace]
members = ["core/annotator-core", "core/annotator-cli"]
resolver = "3"

[workspace.package]
version = "0.1.0"
edition = "2024"
```

- [ ] **Step 3: Update ignore rules and the parity usage line**

In `.gitignore` replace the line `core/target/` with `/target/`.

In `eval/meeting_eval/parity.py` line 3 replace `--cli ../core/target/release/annotator` with `--cli ../target/release/annotator`.

- [ ] **Step 4: Verify the workspace builds and tests pass from the root**

Run: `cargo test --workspace`
Expected: all annotator-core and annotator-cli tests pass (68 unit tests), 7 ignored.

Run: `cargo build --release -p annotator-cli && ls target/release/annotator`
Expected: the binary exists.

Run: `cargo clippy --workspace --all-targets -- -D warnings`
Expected: no warnings.

- [ ] **Step 5: Stage**

```bash
git add Cargo.toml Cargo.lock core/Cargo.toml core/Cargo.lock .gitignore eval/meeting_eval/parity.py
```
Commit message: `build: move the Cargo workspace to the repository root`

---

### Task 2: `StreamResampler` in annotator-core

Microphone callbacks deliver small chunks at the device rate (44.1/48 kHz). `audio::resample` works on a whole buffer only; resampling each chunk separately would restart the filter at every chunk boundary. `StreamResampler` keeps the filter state between chunks and must produce exactly what `resample` produces for the concatenated input. (Sub-project 2b's live draft will reuse it.)

**Files:**
- Modify: `core/annotator-core/src/audio.rs`

- [ ] **Step 1: Write the failing tests** (append inside `mod tests` in `audio.rs`)

```rust
    #[test]
    fn stream_resampler_matches_one_shot_resample() {
        for from in [44_100u32, 48_000] {
            let input = sine(from, 1.3);
            let expected = resample(&input, from, SAMPLE_RATE).unwrap();
            let mut r = StreamResampler::new(from).unwrap();
            let mut out = Vec::new();
            // uneven chunk sizes, like audio callbacks
            for chunk in input.chunks(333) {
                out.extend(r.push(chunk).unwrap());
            }
            out.extend(r.finish().unwrap());
            assert_eq!(out.len(), expected.len(), "{from} Hz");
            let max = out
                .iter()
                .zip(&expected)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(max < 1e-6, "{from} Hz: max diff {max}");
        }
    }

    #[test]
    fn stream_resampler_passes_16k_through_and_handles_empty_input() {
        let input = sine(SAMPLE_RATE, 0.1);
        let mut r = StreamResampler::new(SAMPLE_RATE).unwrap();
        let mut out = r.push(&input).unwrap();
        out.extend(r.finish().unwrap());
        assert_eq!(out, input);
        assert!(StreamResampler::new(48_000).unwrap().finish().unwrap().is_empty());
    }

    #[test]
    fn stream_resampler_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<StreamResampler>();
    }
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p annotator-core --lib audio::tests::stream_resampler`
Expected: compile error `cannot find type StreamResampler`.

- [ ] **Step 3: Implement** (add after `resample` in `audio.rs`)

```rust
/// Resamples audio that arrives in chunks (e.g. microphone callbacks) to 16 kHz.
/// The concatenated output equals [`resample`] over the concatenated input.
pub struct StreamResampler {
    resampler: Option<Fft<f32>>,
    from: u32,
    pending: Vec<f32>,
    received: u64,
    /// Output frames still to drop for the filter's startup delay.
    skip: usize,
    emitted: u64,
}

impl StreamResampler {
    pub fn new(from: u32) -> Result<Self> {
        let resampler = if from == SAMPLE_RATE {
            None
        } else {
            Some(
                Fft::<f32>::new(from as usize, SAMPLE_RATE as usize, 1024, 1, FixedSync::Input)
                    .map_err(|e| resample_err(from, &e))?,
            )
        };
        let skip = resampler.as_ref().map_or(0, |r| r.output_delay());
        Ok(Self {
            resampler,
            from,
            pending: Vec::new(),
            received: 0,
            skip,
            emitted: 0,
        })
    }

    pub fn push(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        self.received += input.len() as u64;
        let Some(resampler) = self.resampler.as_mut() else {
            return Ok(input.to_vec());
        };
        self.pending.extend_from_slice(input);
        let mut raw = Vec::new();
        let mut used = 0;
        while self.pending.len() - used >= resampler.input_frames_next() {
            let n = resampler.input_frames_next();
            raw.extend(process_chunk(resampler, &self.pending[used..used + n], None, self.from)?);
            used += n;
        }
        self.pending.drain(..used);
        Ok(self.take(raw))
    }

    /// Flushes the filter; call once after the last `push`.
    pub fn finish(mut self) -> Result<Vec<f32>> {
        let Some(mut resampler) = self.resampler.take() else {
            return Ok(Vec::new());
        };
        let expected = (self.received * SAMPLE_RATE as u64).div_ceil(self.from as u64);
        let mut rest = std::mem::take(&mut self.pending);
        let mut out = Vec::new();
        while self.emitted < expected {
            // A short final chunk is zero-padded; after it, zeros flush the filter.
            let raw = process_chunk(&mut resampler, &rest, Some(rest.len()), self.from)?;
            rest.clear();
            out.extend(self.take(raw));
        }
        let extra = (self.emitted - expected) as usize;
        out.truncate(out.len() - extra);
        Ok(out)
    }

    fn take(&mut self, mut raw: Vec<f32>) -> Vec<f32> {
        let drop = self.skip.min(raw.len());
        raw.drain(..drop);
        self.skip -= drop;
        self.emitted += raw.len() as u64;
        raw
    }
}

fn resample_err(from: u32, e: &dyn std::fmt::Display) -> Error {
    Error::Audio(format!("resample {from}->{SAMPLE_RATE} Hz: {e}"))
}

fn process_chunk(
    resampler: &mut Fft<f32>,
    chunk: &[f32],
    partial: Option<usize>,
    from: u32,
) -> Result<Vec<f32>> {
    let input = InterleavedSlice::new(chunk, 1, chunk.len()).map_err(|e| resample_err(from, &e))?;
    let mut buf = vec![0.0f32; resampler.output_frames_max()];
    let len = buf.len();
    let mut output =
        InterleavedSlice::new_mut(&mut buf, 1, len).map_err(|e| resample_err(from, &e))?;
    let mut indexing = Indexing::default();
    indexing.partial_len = partial;
    let (_, n_out) = resampler
        .process_into_buffer(&input, &mut output, Some(&indexing))
        .map_err(|e| resample_err(from, &e))?;
    buf.truncate(n_out);
    Ok(buf)
}
```

If rubato rejects a zero-length `InterleavedSlice` for the flush chunks, pass a zero-filled slice of `resampler.input_frames_next()` frames with `partial = Some(0)` instead; the equality test decides.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p annotator-core --lib audio::tests`
Expected: all audio tests pass, including the three new ones.

- [ ] **Step 5: Stage**

```bash
git add core/annotator-core/src/audio.rs
```
Commit message: `feat(core): add StreamResampler for chunked 16 kHz capture`

---

### Task 3: Model download progress and readiness check

**Files:**
- Modify: `core/annotator-core/src/models.rs`

- [ ] **Step 1: Write the failing test** (append inside `mod tests` in `models.rs`)

```rust
    #[test]
    fn progress_reports_bytes_up_to_file_size_including_resume() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/m.bin").header("range", "bytes=3-");
            then.status(206).body("lo world");
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("m.bin.part"), b"hel").unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let mf = file(&server, sha(b"hello world"));
        assert!(!store.is_ready(&mf));
        let seen = Mutex::new(Vec::new());
        store
            .ensure_with_progress(&mf, &|done, total| seen.lock().unwrap().push((done, total)))
            .unwrap();
        let seen = seen.into_inner().unwrap();
        assert_eq!(seen.first(), Some(&(3, Some(11))));
        assert_eq!(seen.last(), Some(&(11, Some(11))));
        assert!(seen.windows(2).all(|w| w[0].0 <= w[1].0));
        assert!(store.is_ready(&mf));
    }
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p annotator-core --lib models::tests::progress`
Expected: compile error, no method `is_ready` / `ensure_with_progress`.

- [ ] **Step 3: Implement**

Add above `pub struct ModelStore`:

```rust
/// Download progress: bytes of the file on disk so far, and its full size when known.
pub type Progress<'a> = &'a dyn Fn(u64, Option<u64>);
```

Replace `ensure`, `download` and `download_once` with:

```rust
    /// True when the file is downloaded and its checksum was verified.
    pub fn is_ready(&self, m: &ModelFile) -> bool {
        let marker = self.dir.join(format!("{}.verified", m.file));
        self.dir.join(m.file).exists()
            && fs::read_to_string(marker).ok().as_deref() == Some(m.sha256)
    }

    pub fn ensure(&self, m: &ModelFile) -> Result<PathBuf> {
        self.ensure_with_progress(m, &|_, _| {})
    }

    pub fn ensure_with_progress(&self, m: &ModelFile, progress: Progress) -> Result<PathBuf> {
        // Serializes concurrent downloads of the same file (parallel callers share a `.part`).
        static ENSURE_LOCK: Mutex<()> = Mutex::new(());
        let _guard = ENSURE_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let dest = self.dir.join(m.file);
        if self.is_ready(m) {
            return Ok(dest);
        }
        fs::create_dir_all(&self.dir)?;
        if !dest.exists() {
            eprintln!("downloading {} ...", m.file);
            self.download(m.url, &dest, progress)?;
        }
        let digest = sha256_file(&dest)?;
        if digest != m.sha256 {
            fs::remove_file(&dest)?;
            return Err(Error::Model(format!(
                "{}: sha256 {digest} does not match pinned {}",
                m.file, m.sha256
            )));
        }
        fs::write(self.dir.join(format!("{}.verified", m.file)), m.sha256)?;
        Ok(dest)
    }

    fn download(&self, url: &str, dest: &Path, progress: Progress) -> Result<()> {
        let part = dest.with_file_name(format!(
            "{}.part",
            dest.file_name().and_then(|n| n.to_str()).unwrap_or("model")
        ));
        let mut last = String::new();
        for attempt in 1..=self.attempts {
            match self.download_once(url, &part, progress) {
                Ok(()) => {
                    fs::rename(&part, dest)?;
                    return Ok(());
                }
                Err(e) => {
                    last = e.to_string();
                    eprintln!(
                        "download attempt {attempt}/{} failed: {last}",
                        self.attempts
                    );
                }
            }
        }
        Err(Error::Model(format!(
            "download failed after {} attempts: {url}: {last}",
            self.attempts
        )))
    }

    /// Resumes from an existing `.part` file with an HTTP Range request.
    fn download_once(&self, url: &str, part: &Path, progress: Progress) -> Result<()> {
        let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        let mut request = self.client.get(url);
        if have > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let mut response = request.send().map_err(|e| Error::Model(e.to_string()))?;
        let status = response.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(()); // the .part file is already complete; the checksum decides
        }
        if !status.is_success() {
            return Err(Error::Model(format!("HTTP {status}")));
        }
        let resumed = status == StatusCode::PARTIAL_CONTENT;
        let mut file = if resumed {
            OpenOptions::new().append(true).open(part)?
        } else {
            File::create(part)?
        };
        let mut done = if resumed { have } else { 0 };
        let total = response.content_length().map(|n| n + done);
        progress(done, total);
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = response.read(&mut buf)?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])?;
            done += n as u64;
            progress(done, total);
        }
        file.flush()?;
        Ok(())
    }
```

- [ ] **Step 4: Run the model tests**

Run: `cargo test -p annotator-core --lib models::tests`
Expected: all 6 model tests pass.

- [ ] **Step 5: Stage**

```bash
git add core/annotator-core/src/models.rs
```
Commit message: `feat(core): report model download progress and readiness`

---

### Task 4: Scaffold the Tauri app

Versions below were verified in a throwaway spike (Tauri 2.12, cpal 0.18.2, hound 3.5.1, docx-rs 0.4.22, React 19.3, Vite 8.3, TypeScript 7.0).

**Files:**
- Create: `app/package.json`, `app/vite.config.ts`, `app/tsconfig.json`, `app/index.html`, `app/src/main.tsx`, `app/src/App.tsx`
- Create: `app/src-tauri/Cargo.toml`, `app/src-tauri/build.rs`, `app/src-tauri/tauri.conf.json`, `app/src-tauri/Info.plist`, `app/src-tauri/capabilities/default.json`, `app/src-tauri/src/main.rs`, `app/src-tauri/src/lib.rs`, `app/src-tauri/icons/*`
- Modify: `Cargo.toml` (add member), `.gitignore`

- [ ] **Step 1: Frontend files**

`app/package.json`:

```json
{
  "name": "meeting-annotator",
  "private": true,
  "version": "0.1.0",
  "type": "module",
  "scripts": {
    "dev": "vite",
    "build": "tsc && vite build",
    "typecheck": "tsc",
    "tauri": "tauri"
  },
  "dependencies": {
    "@tauri-apps/api": "^2.12.0",
    "@tauri-apps/plugin-dialog": "^2.8.0",
    "react": "^19.3.0",
    "react-dom": "^19.3.0"
  },
  "devDependencies": {
    "@tauri-apps/cli": "^2.12.0",
    "@types/react": "^19.3.0",
    "@types/react-dom": "^19.3.0",
    "@vitejs/plugin-react": "^6.1.1",
    "typescript": "^7.0.2",
    "vite": "^8.3.1"
  }
}
```

`app/vite.config.ts`:

```ts
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Tauri expects a fixed port and fails if it is taken.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
});
```

`app/tsconfig.json`:

```json
{
  "compilerOptions": {
    "target": "ES2022",
    "useDefineForClassFields": true,
    "lib": ["ES2023", "DOM", "DOM.Iterable"],
    "module": "ESNext",
    "skipLibCheck": true,
    "moduleResolution": "bundler",
    "allowImportingTsExtensions": true,
    "isolatedModules": true,
    "moduleDetection": "force",
    "noEmit": true,
    "jsx": "react-jsx",
    "strict": true,
    "noUnusedLocals": true,
    "noUnusedParameters": true
  },
  "include": ["src"]
}
```

`app/index.html`:

```html
<!doctype html>
<html lang="en">
  <head>
    <meta charset="UTF-8" />
    <title>Meeting Annotator</title>
  </head>
  <body>
    <div id="root"></div>
    <script type="module" src="/src/main.tsx"></script>
  </body>
</html>
```

`app/src/main.tsx`:

```tsx
import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
```

`app/src/App.tsx` (placeholder until Task 13):

```tsx
export default function App() {
  return <p>Meeting Annotator</p>;
}
```

- [ ] **Step 2: Tauri crate files**

`app/src-tauri/Cargo.toml`:

```toml
[package]
name = "annotator-app"
version.workspace = true
edition.workspace = true

[build-dependencies]
tauri-build = { version = "2.7", features = ["codegen"] }

[dependencies]
annotator-core = { path = "../../core/annotator-core" }
anyhow = "1"
cpal = "0.18"
dirs = "6"
docx-rs = "0.4"
hound = "3.5"
serde = { version = "1", features = ["derive"] }
serde_json = "1"
tauri = { version = "2.12", features = ["protocol-asset"] }
tauri-plugin-dialog = "2.8"

[dev-dependencies]
tempfile = "3"
zip = "8"
```

`app/src-tauri/build.rs`:

```rust
fn main() {
    tauri_build::build()
}
```

`app/src-tauri/tauri.conf.json` (the asset scope uses `$DATA`, which is `~/Library/Application Support`; `$APPDATA` would be the identifier folder instead):

```json
{
  "$schema": "https://schema.tauri.app/config/2",
  "productName": "Meeting Annotator",
  "version": "0.1.0",
  "identifier": "com.meetingannotator.desktop",
  "build": {
    "beforeDevCommand": "npm run dev",
    "beforeBuildCommand": "npm run build",
    "devUrl": "http://localhost:1420",
    "frontendDist": "../dist"
  },
  "app": {
    "windows": [
      {
        "label": "main",
        "title": "Meeting Annotator",
        "width": 1100,
        "height": 720,
        "minWidth": 800,
        "minHeight": 500
      }
    ],
    "security": {
      "csp": "default-src 'self' ipc: http://ipc.localhost; media-src 'self' asset: http://asset.localhost; style-src 'self' 'unsafe-inline'",
      "devCsp": null,
      "assetProtocol": {
        "enable": true,
        "scope": ["$DATA/meeting-annotator/meetings/**"]
      }
    }
  },
  "bundle": {
    "active": true,
    "targets": ["app"],
    "icon": ["icons/32x32.png", "icons/128x128.png", "icons/128x128@2x.png", "icons/icon.icns", "icons/icon.ico"]
  }
}
```

`app/src-tauri/Info.plist` (Tauri merges it into the bundle's Info.plist):

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>NSMicrophoneUsageDescription</key>
    <string>Meeting Annotator records meeting audio from your microphone to transcribe it on this Mac.</string>
</dict>
</plist>
```

`app/src-tauri/capabilities/default.json`:

```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "description": "Main window",
  "windows": ["main"],
  "permissions": ["core:default", "dialog:allow-open", "dialog:allow-save"]
}
```

`app/src-tauri/src/main.rs`:

```rust
fn main() {
    annotator_app::run()
}
```

`app/src-tauri/src/lib.rs` (placeholder until Task 12):

```rust
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .run(tauri::generate_context!())
        .expect("error while running the app");
}
```

- [ ] **Step 3: Icons** (`generate_context!` fails to compile without them)

Write `/Users/christophesamueldhp/.claude/jobs/f751aa70/tmp/make_icon.py`:

```python
"""Writes a 1024x1024 PNG (red disc on transparent) as the placeholder app icon."""
import struct
import sys
import zlib

N = 1024
rows = []
for y in range(N):
    row = bytearray([0])
    for x in range(N):
        inside = (x - N / 2) ** 2 + (y - N / 2) ** 2 <= (N * 0.4) ** 2
        row += bytes((210, 58, 58, 255) if inside else (0, 0, 0, 0))
    rows.append(bytes(row))


def chunk(kind: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


png = (
    b"\x89PNG\r\n\x1a\n"
    + chunk(b"IHDR", struct.pack(">IIBBBBB", N, N, 8, 6, 0, 0, 0))
    + chunk(b"IDAT", zlib.compress(b"".join(rows), 9))
    + chunk(b"IEND", b"")
)
open(sys.argv[1], "wb").write(png)
```

Run:

```bash
uv run --no-project python /Users/christophesamueldhp/.claude/jobs/f751aa70/tmp/make_icon.py /Users/christophesamueldhp/.claude/jobs/f751aa70/tmp/icon.png
cd app && npm install && npx tauri icon /Users/christophesamueldhp/.claude/jobs/f751aa70/tmp/icon.png
rm -rf src-tauri/icons/android src-tauri/icons/ios src-tauri/icons/Square*.png src-tauri/icons/StoreLogo.png src-tauri/icons/64x64.png
```

Keep `32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.icns`, `icon.ico`, `icon.png`.

- [ ] **Step 4: Workspace and ignore rules**

Root `Cargo.toml` members become `["core/annotator-core", "core/annotator-cli", "app/src-tauri"]`.

Append to `.gitignore`:

```
app/dist/
app/src-tauri/gen/
```

- [ ] **Step 5: Verify the build**

```bash
cd app && npm run build && cd ..
cargo build -p annotator-app
cargo clippy --workspace --all-targets -- -D warnings
cd app && npx tauri build --debug --bundles app && cd ..
/usr/libexec/PlistBuddy -c "Print :NSMicrophoneUsageDescription" "target/debug/bundle/macos/Meeting Annotator.app/Contents/Info.plist"
```

Expected: every command succeeds and the last one prints the microphone description. `target/` is at the repo root.

- [ ] **Step 6: Stage**

```bash
git add Cargo.toml Cargo.lock .gitignore app/package.json app/package-lock.json app/vite.config.ts app/tsconfig.json app/index.html app/src app/src-tauri/Cargo.toml app/src-tauri/build.rs app/src-tauri/tauri.conf.json app/src-tauri/Info.plist app/src-tauri/capabilities app/src-tauri/src app/src-tauri/icons
```
Commit message: `feat(app): scaffold the Tauri desktop app`

---

### Task 5: `library`, meeting folders and metadata

**Files:**
- Create: `app/src-tauri/src/library.rs`
- Modify: `app/src-tauri/src/lib.rs` (add `pub mod library;`)

- [ ] **Step 1: Write the failing tests** (bottom of the new `library.rs`; write the file with only the `use` lines and this test module first)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use annotator_core::transcript::{AudioInfo, EngineInfo, Segment};

    pub(crate) fn transcript(labels: &[&str]) -> Transcript {
        Transcript {
            version: 1,
            audio: AudioInfo { inputs: vec!["audio.wav".into()], duration_s: 9.0 },
            engine: EngineInfo { asr: "fake".into(), diarizer: "fake".into() },
            segments: labels
                .iter()
                .enumerate()
                .map(|(i, l)| Segment {
                    speaker: l.to_string(),
                    start: i as f64,
                    end: i as f64 + 1.0,
                    text: format!("text {i}"),
                })
                .collect(),
        }
    }

    fn lib() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        (dir, lib)
    }

    #[test]
    fn create_list_load_delete() {
        let (_d, lib) = lib();
        let a = lib.create("First", Source::Recorded, "wav", None, Status::Recording).unwrap();
        let b = lib.create("Second", Source::Imported, "m4a", Some("call.m4a".into()), Status::Queued).unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(b.audio_file, "audio.m4a");
        assert_eq!(lib.audio_path(&b), lib.root().join(&b.id).join("audio.m4a"));
        let ids: Vec<_> = lib.list().unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, vec![b.id.clone(), a.id.clone()]); // newest first
        assert_eq!(lib.load(&a.id).unwrap(), a);
        lib.delete(&a.id).unwrap();
        assert!(!lib.root().join(&a.id).exists());
        assert_eq!(lib.list().unwrap().len(), 1);
    }

    #[test]
    fn rejects_ids_that_are_not_meeting_folders() {
        let (_d, lib) = lib();
        for bad in ["", "..", "../x", "12/34", "abc"] {
            assert!(lib.load(bad).is_err(), "{bad:?}");
            assert!(lib.delete(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn saves_atomically_and_ignores_leftover_temp_files() {
        let (_d, lib) = lib();
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Recording).unwrap();
        std::fs::write(lib.root().join(&m.id).join("meta.json.tmp"), "{broken").unwrap();
        let m2 = lib.update(&m.id, |m| m.title = "Renamed".into()).unwrap();
        assert_eq!(lib.load(&m.id).unwrap(), m2);
        assert!(!lib.root().join(&m.id).join("meta.json.tmp").exists());
        std::fs::create_dir(lib.root().join("not-a-meeting")).unwrap();
        assert_eq!(lib.list().unwrap().len(), 1);
    }

    #[test]
    fn transcript_roundtrip() {
        let (_d, lib) = lib();
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Ready).unwrap();
        assert!(lib.load_transcript(&m.id).unwrap().is_none());
        let t = transcript(&["spk0", "spk1"]);
        lib.save_transcript(&m.id, &t).unwrap();
        assert_eq!(lib.load_transcript(&m.id).unwrap(), Some(t));
    }

    #[test]
    fn speakers_use_names_then_default_labels() {
        let (_d, lib) = lib();
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Ready).unwrap();
        let m = lib.rename_speaker(&m.id, "spk1", "  Budi ").unwrap();
        let t = transcript(&["spk1", "spk0", "spk1"]);
        let speakers = speakers(&m, &t);
        assert_eq!(
            speakers,
            vec![
                Speaker { label: "spk1".into(), name: "Budi".into() },
                Speaker { label: "spk0".into(), name: "Speaker 1".into() },
            ]
        );
        let named = named(&m, &t);
        assert_eq!(named.segments[0].speaker, "Budi");
        assert_eq!(named.segments[1].speaker, "Speaker 1");
        // an empty name restores the default
        let m = lib.rename_speaker(&m.id, "spk1", " ").unwrap();
        assert!(m.speaker_names.is_empty());
        assert_eq!(display_name(&m, "Saya"), "Saya");
    }

    #[test]
    fn crash_recovery_fixes_unfinished_states() {
        let (_d, lib) = lib();
        let rec = lib.create("R", Source::Recorded, "wav", None, Status::Recording).unwrap();
        let bad = lib.create("B", Source::Recorded, "wav", None, Status::Recording).unwrap();
        let job = lib.create("J", Source::Recorded, "wav", None, Status::Transcribing).unwrap();
        let queued = lib.create("Q", Source::Imported, "mp3", None, Status::Queued).unwrap();
        let done = lib.create("D", Source::Recorded, "wav", None, Status::Ready).unwrap();
        let bad_path = lib.audio_path(&bad);
        lib.recover_after_crash(|p| {
            if p == bad_path { anyhow::bail!("no audio") } else { Ok(12.5) }
        })
        .unwrap();
        let rec = lib.load(&rec.id).unwrap();
        assert_eq!((rec.status, rec.duration_s), (Status::Recovered, 12.5));
        let bad = lib.load(&bad.id).unwrap();
        assert_eq!(bad.status, Status::Failed);
        assert!(bad.error.unwrap().contains("no audio"));
        for id in [&job.id, &queued.id] {
            let m = lib.load(id).unwrap();
            assert_eq!((m.status, m.error.as_deref()), (Status::Failed, Some("Interrupted")));
        }
        assert_eq!(lib.load(&done.id).unwrap().status, Status::Ready);
    }
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p annotator-app library`
Expected: compile errors (`Library`, `Source`, `Status` … not found).

- [ ] **Step 3: Implement** (above the test module)

```rust
//! Meeting folders on disk: `meta.json`, the audio file and `transcript.json`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use annotator_core::transcript::Transcript;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

const META: &str = "meta.json";
const TRANSCRIPT: &str = "transcript.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Recording,
    Recovered,
    Queued,
    Transcribing,
    Ready,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Recorded,
    Imported,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub version: u32,
    pub id: String,
    pub title: String,
    pub created_at: u64,
    pub duration_s: f64,
    pub source: Source,
    pub original_name: Option<String>,
    pub audio_file: String,
    pub status: Status,
    pub error: Option<String>,
    pub num_speakers: Option<usize>,
    pub speaker_names: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Speaker {
    pub label: String,
    pub name: String,
}

#[derive(Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `<data dir>/meeting-annotator/meetings`, next to the models directory.
    pub fn default_root() -> PathBuf {
        dirs::data_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("meeting-annotator")
            .join("meetings")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn audio_path(&self, meta: &Meta) -> PathBuf {
        self.root.join(&meta.id).join(&meta.audio_file)
    }

    /// Meeting ids are creation times in milliseconds, so only digits are valid.
    fn dir(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            bail!("invalid meeting id {id:?}");
        }
        Ok(self.root.join(id))
    }

    /// Creates the folder and `meta.json`; the caller writes the audio file.
    pub fn create(
        &self,
        title: &str,
        source: Source,
        audio_ext: &str,
        original_name: Option<String>,
        status: Status,
    ) -> Result<Meta> {
        fs::create_dir_all(&self.root)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
        let mut millis = now.as_millis() as u64;
        let id = loop {
            let id = millis.to_string();
            match fs::create_dir(self.root.join(&id)) {
                Ok(()) => break id,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => millis += 1,
                Err(e) => return Err(e.into()),
            }
        };
        let meta = Meta {
            version: 1,
            id,
            title: title.to_string(),
            created_at: now.as_secs(),
            duration_s: 0.0,
            source,
            original_name,
            audio_file: format!("audio.{audio_ext}"),
            status,
            error: None,
            num_speakers: None,
            speaker_names: BTreeMap::new(),
        };
        self.save(&meta)?;
        Ok(meta)
    }

    /// All meetings, newest first; folders without a readable `meta.json` are skipped.
    pub fn list(&self) -> Result<Vec<Meta>> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Ok(Vec::new());
        };
        let mut out: Vec<Meta> = entries
            .flatten()
            .filter_map(|e| self.load(&e.file_name().to_string_lossy()).ok())
            .collect();
        out.sort_by_key(|m| std::cmp::Reverse(m.id.parse::<u64>().unwrap_or(0)));
        Ok(out)
    }

    pub fn load(&self, id: &str) -> Result<Meta> {
        let path = self.dir(id)?.join(META);
        let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))
    }

    pub fn save(&self, meta: &Meta) -> Result<()> {
        write_atomic(&self.dir(&meta.id)?.join(META), serde_json::to_string_pretty(meta)?.as_bytes())
    }

    pub fn update(&self, id: &str, f: impl FnOnce(&mut Meta)) -> Result<Meta> {
        let mut meta = self.load(id)?;
        f(&mut meta);
        self.save(&meta)?;
        Ok(meta)
    }

    pub fn load_transcript(&self, id: &str) -> Result<Option<Transcript>> {
        let path = self.dir(id)?.join(TRANSCRIPT);
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path)?;
        Ok(Some(serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?))
    }

    pub fn save_transcript(&self, id: &str, t: &Transcript) -> Result<()> {
        write_atomic(&self.dir(id)?.join(TRANSCRIPT), t.to_json().as_bytes())
    }

    /// Removes the meeting folder with its audio and all derived data.
    pub fn delete(&self, id: &str) -> Result<()> {
        fs::remove_dir_all(self.dir(id)?)?;
        Ok(())
    }

    /// An empty name removes the custom name, so the default label shows again.
    pub fn rename_speaker(&self, id: &str, label: &str, name: &str) -> Result<Meta> {
        let name = name.trim();
        self.update(id, |m| {
            if name.is_empty() {
                m.speaker_names.remove(label);
            } else {
                m.speaker_names.insert(label.to_string(), name.to_string());
            }
        })
    }

    /// Repairs state left by a crash: unfinished recordings become `recovered`
    /// (or `failed` if the audio can't be repaired); interrupted jobs become `failed`.
    pub fn recover_after_crash(&self, repair_wav: impl Fn(&Path) -> Result<f64>) -> Result<()> {
        for meta in self.list()? {
            match meta.status {
                Status::Recording => {
                    let repaired = repair_wav(&self.audio_path(&meta));
                    self.update(&meta.id, |m| match repaired {
                        Ok(duration) => {
                            m.status = Status::Recovered;
                            m.duration_s = duration;
                        }
                        Err(e) => {
                            m.status = Status::Failed;
                            m.error = Some(format!("Recording could not be recovered: {e}"));
                        }
                    })?;
                }
                Status::Queued | Status::Transcribing => {
                    self.update(&meta.id, |m| {
                        m.status = Status::Failed;
                        m.error = Some("Interrupted".into());
                    })?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// The user's name for a pipeline label, else "Speaker N" for `spk{N-1}`, else the label.
pub fn display_name(meta: &Meta, label: &str) -> String {
    if let Some(name) = meta.speaker_names.get(label) {
        return name.clone();
    }
    match label.strip_prefix("spk").and_then(|n| n.parse::<usize>().ok()) {
        Some(n) => format!("Speaker {}", n + 1),
        None => label.to_string(),
    }
}

/// Speakers in order of first appearance, with display names.
pub fn speakers(meta: &Meta, t: &Transcript) -> Vec<Speaker> {
    let mut out: Vec<Speaker> = Vec::new();
    for seg in &t.segments {
        if !out.iter().any(|s| s.label == seg.speaker) {
            out.push(Speaker { label: seg.speaker.clone(), name: display_name(meta, &seg.speaker) });
        }
    }
    out
}

/// Copy of the transcript with display names in place of labels, for export.
pub fn named(meta: &Meta, t: &Transcript) -> Transcript {
    let mut t = t.clone();
    for seg in &mut t.segments {
        seg.speaker = display_name(meta, &seg.speaker);
    }
    t
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p annotator-app library`
Expected: 6 tests pass.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/library.rs app/src-tauri/src/lib.rs
```
Commit message: `feat(app): add meeting library with atomic JSON storage`

---

### Task 6: Transcript edits

**Files:**
- Modify: `app/src-tauri/src/library.rs`

- [ ] **Step 1: Write the failing tests** (append inside `mod tests`)

```rust
    #[test]
    fn move_segment_and_edit_text_persist() {
        let (_d, lib) = lib();
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Ready).unwrap();
        lib.save_transcript(&m.id, &transcript(&["spk0", "spk1", "spk0"])).unwrap();
        lib.edit_transcript(&m.id, |t| move_segment(t, 1, Some("spk0"))).unwrap();
        let t = lib.edit_transcript(&m.id, |t| set_text(t, 2, "  diperbaiki ")).unwrap();
        assert_eq!(lib.load_transcript(&m.id).unwrap().unwrap(), t);
        assert_eq!(t.segments[1].speaker, "spk0");
        assert_eq!(t.segments[2].text, "diperbaiki");
    }

    #[test]
    fn move_to_new_speaker_uses_next_free_label() {
        let mut t = transcript(&["spk0", "spk3", "Saya"]);
        move_segment(&mut t, 0, None).unwrap();
        assert_eq!(t.segments[0].speaker, "spk4");
        assert!(move_segment(&mut t, 9, Some("spk0")).is_err());
        assert!(set_text(&mut t, 9, "x").is_err());
    }

    #[test]
    fn edit_without_transcript_is_an_error() {
        let (_d, lib) = lib();
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Failed).unwrap();
        assert!(lib.edit_transcript(&m.id, |t| set_text(t, 0, "x")).is_err());
    }
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p annotator-app library`
Expected: compile errors (`edit_transcript`, `move_segment`, `set_text` not found).

- [ ] **Step 3: Implement**

Add to `impl Library`:

```rust
    pub fn edit_transcript(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Transcript) -> Result<()>,
    ) -> Result<Transcript> {
        let mut t = self.load_transcript(id)?.context("this meeting has no transcript yet")?;
        edit(&mut t)?;
        self.save_transcript(id, &t)?;
        Ok(t)
    }
```

Add as free functions:

```rust
/// Assigns a segment to `label`, or to a new speaker when `label` is `None`.
pub fn move_segment(t: &mut Transcript, index: usize, label: Option<&str>) -> Result<()> {
    let label = label.map_or_else(|| next_label(t), str::to_string);
    let seg = t.segments.get_mut(index).context("segment not found")?;
    seg.speaker = label;
    Ok(())
}

pub fn set_text(t: &mut Transcript, index: usize, text: &str) -> Result<()> {
    let seg = t.segments.get_mut(index).context("segment not found")?;
    seg.text = text.trim().to_string();
    Ok(())
}

fn next_label(t: &Transcript) -> String {
    let max = t
        .segments
        .iter()
        .filter_map(|s| s.speaker.strip_prefix("spk")?.parse::<usize>().ok())
        .max();
    format!("spk{}", max.map_or(0, |n| n + 1))
}
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p annotator-app library`
Expected: 9 tests pass.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/library.rs
```
Commit message: `feat(app): add segment move and text edit`

---

### Task 7: `export`: Markdown, JSON, DOCX

**Files:**
- Create: `app/src-tauri/src/export.rs`
- Modify: `app/src-tauri/src/lib.rs` (add `pub mod export;`)

- [ ] **Step 1: Write the failing tests** (bottom of `export.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    use crate::library::tests::transcript;
    use crate::library::{Library, Source, Status};

    fn setup() -> (tempfile::TempDir, Meta, Transcript) {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib.create("Weekly sync", Source::Recorded, "wav", None, Status::Ready).unwrap();
        let m = lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();
        (dir, m, transcript(&["spk0", "spk0", "spk1"]))
    }

    #[test]
    fn markdown_has_title_and_names() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.md");
        export(&m, &t, Format::Markdown, &path).unwrap();
        let md = std::fs::read_to_string(path).unwrap();
        assert!(md.starts_with("# Weekly sync\n\n**Budi** [00:00]\n\ntext 0 text 1"), "{md}");
        assert!(md.contains("**Speaker 2** [00:02]"), "{md}");
    }

    #[test]
    fn json_uses_names() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.json");
        export(&m, &t, Format::Json, &path).unwrap();
        let back: Transcript = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let names: Vec<_> = back.segments.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(names, ["Budi", "Budi", "Speaker 2"]);
    }

    #[test]
    fn docx_contains_title_names_and_text() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.docx");
        export(&m, &t, Format::Docx, &path).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        zip.by_name("word/document.xml").unwrap().read_to_string(&mut xml).unwrap();
        for needle in ["Weekly sync", "Budi [00:00]", "text 0 text 1", "Speaker 2 [00:02]", "text 2"] {
            assert!(xml.contains(needle), "missing {needle:?}");
        }
    }
}
```

Also make the library test helper reachable: in `library.rs` change `mod tests` to `pub(crate) mod tests`.

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p annotator-app export`
Expected: compile errors (`export`, `Format` not found).

- [ ] **Step 3: Implement** (above the test module)

```rust
//! Transcript export with the user's speaker names: Markdown, JSON and Word.

use std::fs::{self, File};
use std::path::Path;

use annotator_core::transcript::{Transcript, format_timestamp};
use anyhow::{Result, anyhow};
use docx_rs::{Docx, Paragraph, Run};
use serde::Deserialize;

use crate::library::{Meta, named};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Markdown,
    Json,
    Docx,
}

pub fn export(meta: &Meta, t: &Transcript, format: Format, path: &Path) -> Result<()> {
    let t = named(meta, t);
    match format {
        Format::Markdown => fs::write(path, format!("# {}\n\n{}", meta.title, t.to_markdown()))?,
        Format::Json => fs::write(path, t.to_json())?,
        Format::Docx => docx(&meta.title, &t)
            .build()
            .pack(File::create(path)?)
            .map_err(|e| anyhow!("write {}: {e}", path.display()))?,
    }
    Ok(())
}

/// Same grouping as `Transcript::to_markdown`: consecutive segments of one speaker share a paragraph.
fn docx(title: &str, t: &Transcript) -> Docx {
    let mut doc = Docx::new()
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text(title).bold().size(32)));
    let mut i = 0;
    while i < t.segments.len() {
        let first = &t.segments[i];
        let mut texts = Vec::new();
        while i < t.segments.len() && t.segments[i].speaker == first.speaker {
            texts.push(t.segments[i].text.trim());
            i += 1;
        }
        doc = doc.add_paragraph(
            Paragraph::new()
                .add_run(Run::new().add_text(format!("{} [{}]", first.speaker, format_timestamp(first.start))).bold())
                .add_run(Run::new().add_text(format!(" {}", texts.join(" ")))),
        );
    }
    doc
}
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p annotator-app export`
Expected: 3 tests pass.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/export.rs app/src-tauri/src/library.rs app/src-tauri/src/lib.rs
```
Commit message: `feat(app): export transcripts to Markdown, JSON and Word`

---

### Task 8: `recorder`, WAV sink and crash recovery

`WavSink` turns mono input at the device rate into a 16 kHz 16-bit mono WAV and flushes about once a second. The spike verified that hound's `flush()` also rewrites the RIFF and data sizes, so after a crash the file is readable up to the last flush. `recover()` adds whatever was written after it. A data-chunk size of 0 makes hound report 0 samples without an error, so recovery must rewrite it.

**Files:**
- Create: `app/src-tauri/src/recorder.rs`
- Modify: `app/src-tauri/src/lib.rs` (add `pub mod recorder;`)

- [ ] **Step 1: Write the failing tests** (bottom of `recorder.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, seconds: f64, channels: usize) -> Vec<f32> {
        let n = (rate as f64 * seconds) as usize;
        (0..n)
            .flat_map(|i| {
                let v = (0.5 * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / rate as f64).sin()) as f32;
                std::iter::repeat_n(v, channels)
            })
            .collect()
    }

    fn samples(path: &Path) -> usize {
        hound::WavReader::open(path).unwrap().len() as usize
    }

    #[test]
    fn downmix_averages_channels() {
        assert_eq!(downmix(&[1.0, 3.0, 2.0, 4.0], 2), vec![2.0, 3.0]);
        assert_eq!(downmix(&[0.5, 0.25], 1), vec![0.5, 0.25]);
    }

    #[test]
    fn rms_of_constant_signal() {
        assert!((rms(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6);
        assert_eq!(rms(&[]), 0.0);
    }

    #[test]
    fn sink_writes_16k_mono_from_48k_stereo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut sink = WavSink::create(&path, 48_000).unwrap();
        for chunk in sine(48_000, 1.0, 2).chunks(960) {
            sink.write(&downmix(chunk, 2)).unwrap();
        }
        let duration = sink.finish().unwrap();
        assert!((duration - 1.0).abs() < 1e-3, "{duration}");
        let spec = hound::WavReader::open(&path).unwrap().spec();
        assert_eq!((spec.sample_rate, spec.channels, spec.bits_per_sample), (16_000, 1, 16));
        assert_eq!(samples(&path), 16_000);
    }

    #[test]
    fn sink_flushes_about_every_second() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut sink = WavSink::create(&path, 16_000).unwrap();
        sink.write(&sine(16_000, 1.2, 1)).unwrap();
        assert!(samples(&path) >= 16_000, "readable before finish: {}", samples(&path));
        sink.finish().unwrap();
    }

    #[test]
    fn recover_rewrites_zeroed_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut sink = WavSink::create(&path, 16_000).unwrap();
        sink.write(&sine(16_000, 0.5, 1)).unwrap();
        sink.finish().unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[4..8].fill(0);
        bytes[40..44].fill(0);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(samples(&path), 0);
        let duration = recover(&path).unwrap();
        assert!((duration - 0.5).abs() < 1e-6);
        assert_eq!(samples(&path), 8_000);
    }

    #[test]
    fn recover_includes_audio_after_the_last_flush_and_drops_a_torn_sample() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut sink = WavSink::create(&path, 16_000).unwrap();
        sink.write(&sine(16_000, 1.0, 1)).unwrap();
        sink.finish().unwrap();
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&vec![0u8; 3_201]).unwrap(); // 1600 samples + half a sample
        drop(f);
        let duration = recover(&path).unwrap();
        assert!((duration - 1.1).abs() < 1e-6, "{duration}");
        assert_eq!(samples(&path), 17_600);
    }

    #[test]
    fn recover_rejects_non_wav() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        std::fs::write(&path, b"not audio").unwrap();
        assert!(recover(&path).is_err());
    }
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p annotator-app recorder`
Expected: compile errors (`WavSink`, `recover`, `downmix`, `rms` not found).

- [ ] **Step 3: Implement** (above the test module)

```rust
//! Microphone recording to a crash-safe 16 kHz mono WAV.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

use annotator_core::audio::{SAMPLE_RATE, StreamResampler};
use anyhow::{Result, bail};
use hound::{SampleFormat, WavSpec, WavWriter};

pub struct WavSink {
    writer: WavWriter<BufWriter<File>>,
    resampler: StreamResampler,
    unflushed: usize,
    written: u64,
}

impl WavSink {
    pub fn create(path: &Path, input_rate: u32) -> Result<Self> {
        let spec = WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        Ok(Self {
            writer: WavWriter::create(path, spec)?,
            resampler: StreamResampler::new(input_rate)?,
            unflushed: 0,
            written: 0,
        })
    }

    /// Mono samples at the input rate.
    pub fn write(&mut self, mono: &[f32]) -> Result<()> {
        let pcm = self.resampler.push(mono)?;
        for &s in &pcm {
            self.writer.write_sample(to_i16(s))?;
        }
        self.written += pcm.len() as u64;
        self.unflushed += pcm.len();
        // hound's flush also rewrites the header sizes, so a crash loses at most ~1 s
        if self.unflushed >= SAMPLE_RATE as usize {
            self.writer.flush()?;
            self.unflushed = 0;
        }
        Ok(())
    }

    /// Flushes the resampler, finalizes the file and returns its duration in seconds.
    pub fn finish(self) -> Result<f64> {
        let Self { mut writer, resampler, mut written, .. } = self;
        let tail = resampler.finish()?;
        for &s in &tail {
            writer.write_sample(to_i16(s))?;
        }
        written += tail.len() as u64;
        writer.finalize()?;
        Ok(written as f64 / SAMPLE_RATE as f64)
    }
}

fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0) as i16
}

/// Repairs a recording written by `WavSink` after a crash: the RIFF and data sizes are
/// rewritten from the file length. Returns the duration in seconds.
pub fn recover(path: &Path) -> Result<f64> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut head = vec![0u8; 4096];
    let n = file.read(&mut head)?;
    head.truncate(n);
    if n < 12 || &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        bail!("{} is not a WAV file", path.display());
    }
    let mut pos = 12;
    let data_start = loop {
        if pos + 8 > head.len() {
            bail!("{} has no audio data", path.display());
        }
        let size = u32::from_le_bytes(head[pos + 4..pos + 8].try_into()?) as usize;
        if &head[pos..pos + 4] == b"data" {
            break (pos + 8) as u64;
        }
        pos += 8 + size + (size & 1);
    };
    let data_len = (file.metadata()?.len() - data_start) & !1; // whole 16-bit samples only
    file.set_len(data_start + data_len)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&((data_start + data_len - 8) as u32).to_le_bytes())?;
    file.seek(SeekFrom::Start(data_start - 4))?;
    file.write_all(&(data_len as u32).to_le_bytes())?;
    file.sync_all()?;
    Ok(data_len as f64 / 2.0 / SAMPLE_RATE as f64)
}

/// Interleaved frames to mono by averaging the channels.
pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

pub fn rms(pcm: &[f32]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt()
}
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p annotator-app recorder`
Expected: 7 tests pass.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/recorder.rs app/src-tauri/src/lib.rs
```
Commit message: `feat(app): add crash-safe WAV sink and recovery`

---

### Task 9: `recorder`, microphone capture

The cpal callback only copies samples into a channel. A writer thread downmixes, writes through `WavSink`, reports the level about 10 times a second and reports errors. Stopping drops the stream, which closes the channel and lets the writer finish the file. `cpal::Stream` is `Send` on macOS (asserted inside cpal 0.18), so `Recorder` can live in Tauri state.

cpal 0.18 API notes (verified): `Device::name()` is gone, use `device.description()?.name()`; `build_input_stream` takes `StreamConfig` by value plus a trailing `Option<Duration>` timeout; errors are `cpal::Error` with `.kind()` returning `cpal::ErrorKind` (has `PermissionDenied`).

**Files:**
- Modify: `app/src-tauri/src/recorder.rs`

- [ ] **Step 1: Write the failing test** for the writer loop (append inside `mod tests`)

```rust
    #[test]
    fn write_loop_writes_audio_reports_level_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 48_000).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        for chunk in sine(48_000, 1.0, 2).chunks(9_600) {
            tx.send(Msg::Audio(chunk.to_vec())).unwrap();
        }
        tx.send(Msg::Error("Microphone error: unplugged".into())).unwrap();
        drop(tx);
        let levels = std::sync::Mutex::new(Vec::new());
        let errors = std::sync::Mutex::new(Vec::new());
        let duration = write_loop(
            rx,
            sink,
            2,
            &|l| levels.lock().unwrap().push(l),
            &|e| errors.lock().unwrap().push(e),
        )
        .unwrap();
        assert!((duration - 1.0).abs() < 1e-3);
        assert_eq!(samples(&path), 16_000);
        let levels = levels.into_inner().unwrap();
        assert!(!levels.is_empty() && levels[0] > 0.3, "{levels:?}");
        assert_eq!(errors.into_inner().unwrap(), vec!["Microphone error: unplugged".to_string()]);
    }
```

- [ ] **Step 2: Run to verify it fails**

Run: `cargo test -p annotator-app recorder::tests::write_loop`
Expected: compile errors (`Msg`, `write_loop` not found).

- [ ] **Step 3: Implement** (add to `recorder.rs`; extend the `use` lines as needed)

```rust
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::Sample;

/// Error text the UI recognizes to offer opening the macOS privacy settings.
pub const PERMISSION_DENIED: &str = "microphone-permission-denied";
const LEVEL_INTERVAL: Duration = Duration::from_millis(100);

enum Msg {
    Audio(Vec<f32>),
    Error(String),
}

pub struct Recorder {
    stream: cpal::Stream,
    writer: JoinHandle<Result<f64>>,
    path: PathBuf,
    pub device: String,
}

impl Recorder {
    /// Starts recording the default input device into `path`.
    pub fn start(
        path: &Path,
        on_level: impl Fn(f32) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("No microphone found. Connect one and try again.")?;
        let name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "Microphone".into());
        let config = device.default_input_config().map_err(mic_err)?;
        let channels = config.channels() as usize;
        let sink = WavSink::create(path, config.sample_rate())?;
        let (tx, rx) = mpsc::channel();
        let err_tx = tx.clone();
        let on_stream_error = move |e: cpal::Error| {
            let _ = err_tx.send(Msg::Error(format!("Microphone error: {e}")));
        };
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config.config(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    let _ = tx.send(Msg::Audio(data.to_vec()));
                },
                on_stream_error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                config.config(),
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    let _ = tx.send(Msg::Audio(data.iter().map(|s| s.to_sample::<f32>()).collect()));
                },
                on_stream_error,
                None,
            ),
            other => bail!("Unsupported microphone sample format {other:?}"),
        }
        .map_err(mic_err)?;
        let writer = thread::spawn(move || write_loop(rx, sink, channels, &on_level, &on_error));
        stream.play().map_err(mic_err)?;
        Ok(Self { stream, writer, path: path.to_path_buf(), device: name })
    }

    /// Stops capture and returns the duration; falls back to header recovery if the
    /// writer failed, so the audio already on disk is kept.
    pub fn stop(self) -> Result<f64> {
        drop(self.stream); // ends the callbacks, which closes the channel
        match self.writer.join() {
            Ok(Ok(duration)) => Ok(duration),
            _ => recover(&self.path),
        }
    }
}

fn mic_err(e: cpal::Error) -> anyhow::Error {
    if e.kind() == cpal::ErrorKind::PermissionDenied {
        anyhow!(PERMISSION_DENIED)
    } else {
        anyhow!("Microphone error: {e}")
    }
}

fn write_loop(
    rx: Receiver<Msg>,
    mut sink: WavSink,
    channels: usize,
    on_level: &dyn Fn(f32),
    on_error: &dyn Fn(String),
) -> Result<f64> {
    let mut last_level: Option<Instant> = None;
    let mut failed = false;
    for msg in rx {
        match msg {
            Msg::Audio(data) => {
                let mono = downmix(&data, channels);
                if last_level.is_none_or(|t| t.elapsed() >= LEVEL_INTERVAL) {
                    on_level(rms(&mono));
                    last_level = Some(Instant::now());
                }
                if !failed && let Err(e) = sink.write(&mono) {
                    failed = true;
                    on_error(format!("Recording stopped: could not write audio ({e})"));
                }
            }
            Msg::Error(e) => on_error(e),
        }
    }
    sink.finish()
}
```

- [ ] **Step 4: Run the tests and lint**

Run: `cargo test -p annotator-app recorder && cargo clippy -p annotator-app --all-targets -- -D warnings`
Expected: 8 tests pass, no warnings. (The Task 18 smoke test checks real capture. Don't start a capture from tests, because it triggers the microphone permission prompt.)

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/recorder.rs
```
Commit message: `feat(app): capture the default microphone with cpal`

---

### Task 10: `jobs`, final-pass queue

One worker thread runs final passes in FIFO order. The worker loads the engines on the first job and keeps them. If loading fails, the job fails and the next job tries again.

**Files:**
- Create: `app/src-tauri/src/jobs.rs`
- Modify: `app/src-tauri/src/lib.rs` (add `pub mod jobs;`)

- [ ] **Step 1: Write the failing tests** (bottom of `jobs.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use annotator_core::diarize::Turn;
    use annotator_core::asr::AsrOptions;
    use annotator_core::vad::Speech;

    use crate::library::Source;

    struct FakeVad;
    impl VoiceDetector for FakeVad {
        fn regions(&self, _pcm: &[f32]) -> annotator_core::Result<Vec<Speech>> {
            Ok(vec![Speech { start: 0.0, end: 2.0 }])
        }
    }

    /// Blocks in `diarize` until the test sends on the gate (when one is set).
    struct FakeDiarizer {
        gate: Option<Mutex<mpsc::Receiver<()>>>,
        fail: bool,
    }
    impl Diarizer for FakeDiarizer {
        fn diarize(&self, _pcm: &[f32], _n: Option<usize>) -> annotator_core::Result<Vec<Turn>> {
            if let Some(gate) = &self.gate {
                gate.lock().unwrap().recv().unwrap();
            }
            if self.fail {
                return Err(annotator_core::Error::Diarization("boom".into()));
            }
            Ok(vec![Turn { speaker: 0, start: 0.0, end: 2.0 }])
        }
        fn name(&self) -> String {
            "fake".into()
        }
    }

    struct FakeAsr(Arc<AtomicUsize>);
    impl AsrEngine for FakeAsr {
        fn transcribe(&self, _clip: &[f32], _o: &AsrOptions) -> annotator_core::Result<String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("rapat dimulai".into())
        }
        fn name(&self) -> String {
            "fake".into()
        }
    }

    struct Setup {
        _dir: tempfile::TempDir,
        lib: Library,
        jobs: Jobs,
        events: Arc<Mutex<Vec<JobEvent>>>,
        asr_calls: Arc<AtomicUsize>,
    }

    /// `gate`: diarize waits for a message per job; `fail`: diarize errors; `load_fails`: first load errors.
    fn setup(gate: Option<mpsc::Receiver<()>>, fail: bool, load_fails: bool) -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let events = Arc::new(Mutex::new(Vec::new()));
        let asr_calls = Arc::new(AtomicUsize::new(0));
        let gate = Mutex::new(gate);
        let loads = AtomicUsize::new(0);
        let calls = asr_calls.clone();
        let loader: Loader = Box::new(move || {
            if load_fails && loads.fetch_add(1, Ordering::SeqCst) == 0 {
                anyhow::bail!("models missing");
            }
            Ok(LoadedEngines {
                asr: Box::new(FakeAsr(calls.clone())),
                diarizer: Box::new(FakeDiarizer { gate: gate.lock().unwrap().take().map(Mutex::new), fail }),
                vad: Box::new(FakeVad),
            })
        });
        let sink = events.clone();
        let jobs = Jobs::start(lib.clone(), loader, Arc::new(move |e| sink.lock().unwrap().push(e)));
        Setup { _dir: dir, lib, jobs, events, asr_calls }
    }

    fn meeting(lib: &Library) -> Meta {
        let m = lib.create("T", Source::Recorded, "wav", None, Status::Recording).unwrap();
        let pcm = vec![0.1f32; 16_000 * 2];
        std::fs::write(lib.audio_path(&m), annotator_core::audio::wav_bytes_16k(&pcm)).unwrap();
        m
    }

    fn wait_for(lib: &Library, id: &str, status: Status) -> Meta {
        let start = Instant::now();
        loop {
            let m = lib.load(id).unwrap();
            if m.status == status {
                return m;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "stuck in {:?}", m.status);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn runs_job_to_ready_and_saves_transcript() {
        let s = setup(None, false, false);
        let m = meeting(&s.lib);
        let queued = s.jobs.enqueue(&m.id, Some(2)).unwrap();
        assert_eq!((queued.status, queued.num_speakers), (Status::Queued, Some(2)));
        let done = wait_for(&s.lib, &m.id, Status::Ready);
        assert!((done.duration_s - 2.0).abs() < 0.01);
        let t = s.lib.load_transcript(&m.id).unwrap().unwrap();
        assert_eq!(t.segments[0].text, "rapat dimulai");
        let events = s.events.lock().unwrap();
        let statuses: Vec<Status> = events
            .iter()
            .filter_map(|e| match e {
                JobEvent::Updated { meta } => Some(meta.status),
                _ => None,
            })
            .collect();
        assert_eq!(statuses, vec![Status::Queued, Status::Transcribing, Status::Ready]);
        let clips: Vec<(usize, usize)> = events
            .iter()
            .filter_map(|e| match e {
                JobEvent::Progress { stage, done, total, .. } if stage == "transcribe" && *total > 0 => Some((*done, *total)),
                _ => None,
            })
            .collect();
        assert_eq!(clips, vec![(1, 1)]);
    }

    #[test]
    fn rejects_a_meeting_that_is_already_queued() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        assert!(s.jobs.enqueue(&m.id, None).is_err());
        assert!(s.jobs.is_busy(&m.id));
        tx.send(()).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!s.jobs.is_busy(&m.id));
    }

    #[test]
    fn cancel_running_job() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Transcribing);
        s.jobs.cancel(&m.id).unwrap();
        tx.send(()).unwrap();
        wait_for(&s.lib, &m.id, Status::Cancelled);
        assert_eq!(s.asr_calls.load(Ordering::SeqCst), 0);
        assert!(s.lib.load_transcript(&m.id).unwrap().is_none());
    }

    #[test]
    fn cancel_queued_job_skips_it() {
        let (tx, rx) = mpsc::channel();
        let s = setup(Some(rx), false, false);
        let first = meeting(&s.lib);
        let second = meeting(&s.lib);
        s.jobs.enqueue(&first.id, None).unwrap();
        s.jobs.enqueue(&second.id, None).unwrap();
        wait_for(&s.lib, &first.id, Status::Transcribing);
        s.jobs.cancel(&second.id).unwrap();
        assert_eq!(s.lib.load(&second.id).unwrap().status, Status::Cancelled);
        tx.send(()).unwrap();
        wait_for(&s.lib, &first.id, Status::Ready);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(s.lib.load(&second.id).unwrap().status, Status::Cancelled);
        assert_eq!(s.asr_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn engine_error_fails_the_job_with_its_message() {
        let s = setup(None, true, false);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        let failed = wait_for(&s.lib, &m.id, Status::Failed);
        assert!(failed.error.unwrap().contains("boom"));
    }

    #[test]
    fn failed_engine_load_is_retried_on_the_next_job() {
        let s = setup(None, false, true);
        let m = meeting(&s.lib);
        s.jobs.enqueue(&m.id, None).unwrap();
        let failed = wait_for(&s.lib, &m.id, Status::Failed);
        assert!(failed.error.unwrap().contains("models missing"));
        s.jobs.enqueue(&m.id, None).unwrap();
        wait_for(&s.lib, &m.id, Status::Ready);
    }
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p annotator-app jobs`
Expected: compile errors (`Jobs`, `Loader`, `LoadedEngines`, `JobEvent` not found).

- [ ] **Step 3: Implement** (above the test module)

```rust
//! Final-pass queue: one worker thread; engines are loaded on first use and kept.

use std::collections::HashSet;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use annotator_core::asr::AsrEngine;
use annotator_core::diarize::Diarizer;
use annotator_core::pipeline::{self, CancelToken, Engines, Event, Inputs, Options};
use annotator_core::vad::VoiceDetector;
use anyhow::{Result, bail};
use serde::Serialize;

use crate::library::{Library, Meta, Status};

pub struct LoadedEngines {
    pub asr: Box<dyn AsrEngine>,
    pub diarizer: Box<dyn Diarizer>,
    pub vad: Box<dyn VoiceDetector>,
}

pub type Loader = Box<dyn Fn() -> Result<LoadedEngines> + Send>;
pub type Notify = Arc<dyn Fn(JobEvent) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobEvent {
    Updated { meta: Meta },
    Progress { id: String, stage: String, done: usize, total: usize },
}

#[derive(Default)]
struct Shared {
    /// Queued and not started; removing an id here cancels it.
    pending: HashSet<String>,
    running: Option<(String, CancelToken)>,
}

pub struct Jobs {
    tx: Sender<String>,
    shared: Arc<Mutex<Shared>>,
    library: Library,
    notify: Notify,
}

impl Jobs {
    pub fn start(library: Library, loader: Loader, notify: Notify) -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let mut worker = Worker {
            library: library.clone(),
            loader,
            engines: None,
            shared: shared.clone(),
            notify: notify.clone(),
        };
        thread::spawn(move || {
            for id in rx {
                worker.run(&id);
            }
        });
        Self { tx, shared, library, notify }
    }

    /// Marks the meeting queued and adds it to the queue.
    pub fn enqueue(&self, id: &str, num_speakers: Option<usize>) -> Result<Meta> {
        {
            let mut shared = self.shared.lock().unwrap();
            if shared.pending.contains(id) || is_running(&shared, id) {
                bail!("This meeting is already being transcribed.");
            }
            shared.pending.insert(id.to_string());
        }
        let updated = self.library.update(id, |m| {
            m.status = Status::Queued;
            m.error = None;
            m.num_speakers = num_speakers;
        });
        let meta = match updated {
            Ok(meta) => meta,
            Err(e) => {
                self.shared.lock().unwrap().pending.remove(id);
                return Err(e);
            }
        };
        (self.notify)(JobEvent::Updated { meta: meta.clone() });
        self.tx.send(id.to_string())?;
        Ok(meta)
    }

    /// Stops the running job at its next checkpoint, or drops a queued one right away.
    pub fn cancel(&self, id: &str) -> Result<()> {
        let mut shared = self.shared.lock().unwrap();
        if let Some((running, token)) = &shared.running
            && running == id
        {
            token.cancel();
        } else if shared.pending.remove(id) {
            let meta = self.library.update(id, |m| m.status = Status::Cancelled)?;
            (self.notify)(JobEvent::Updated { meta });
        }
        Ok(())
    }

    /// Queued or running.
    pub fn is_busy(&self, id: &str) -> bool {
        let shared = self.shared.lock().unwrap();
        shared.pending.contains(id) || is_running(&shared, id)
    }
}

fn is_running(shared: &Shared, id: &str) -> bool {
    shared.running.as_ref().is_some_and(|(running, _)| running == id)
}

struct Worker {
    library: Library,
    loader: Loader,
    engines: Option<LoadedEngines>,
    shared: Arc<Mutex<Shared>>,
    notify: Notify,
}

impl Worker {
    fn run(&mut self, id: &str) {
        let token = CancelToken::default();
        {
            let mut shared = self.shared.lock().unwrap();
            if !shared.pending.remove(id) {
                return; // cancelled while queued, or a duplicate after re-queueing
            }
            shared.running = Some((id.to_string(), token.clone()));
        }
        let result = self.transcribe(id, &token);
        self.shared.lock().unwrap().running = None;
        let cancelled = token.is_cancelled();
        let updated = self.library.update(id, |m| match &result {
            _ if cancelled => m.status = Status::Cancelled,
            Ok(duration) => {
                m.status = Status::Ready;
                m.duration_s = *duration;
            }
            Err(e) => {
                m.status = Status::Failed;
                m.error = Some(format!("{e:#}"));
            }
        });
        if let Ok(meta) = updated {
            (self.notify)(JobEvent::Updated { meta });
        }
    }

    fn transcribe(&mut self, id: &str, token: &CancelToken) -> Result<f64> {
        let meta = self.library.update(id, |m| m.status = Status::Transcribing)?;
        (self.notify)(JobEvent::Updated { meta: meta.clone() });
        let progress = |stage: &str, done: usize, total: usize| {
            (self.notify)(JobEvent::Progress { id: id.to_string(), stage: stage.to_string(), done, total })
        };
        if self.engines.is_none() {
            progress("load", 0, 0);
            self.engines = Some((self.loader)()?);
        }
        let engines = self.engines.as_ref().expect("loaded above");
        let on_event = |event: Event| match event {
            Event::Stage(stage) => progress(stage, 0, 0),
            Event::Clips { done, total } => progress("transcribe", done, total),
            Event::Warning(w) => eprintln!("meeting {id}: {w}"),
        };
        let transcript = pipeline::run(
            &Inputs { main: self.library.audio_path(&meta), system: None },
            &Engines {
                asr: engines.asr.as_ref(),
                diarizer: engines.diarizer.as_ref(),
                vad: engines.vad.as_ref(),
            },
            &Options { num_speakers: meta.num_speakers, ..Options::default() },
            token,
            &on_event,
        )?;
        self.library.save_transcript(id, &transcript)?;
        Ok(transcript.audio.duration_s)
    }
}
```

Borrow note: `progress` borrows `self.notify` immutably while `self.engines = Some(...)` needs `&mut self`. If the compiler rejects it, clone the notifier first (`let notify = self.notify.clone();`) and build `progress` from the clone.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p annotator-app jobs`
Expected: 6 tests pass.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/jobs.rs app/src-tauri/src/lib.rs
```
Commit message: `feat(app): add final-pass job queue`

---

### Task 11: `setup`, required models and engine loading

**Files:**
- Create: `app/src-tauri/src/setup.rs`
- Modify: `app/src-tauri/src/lib.rs` (add `pub mod setup;`)

- [ ] **Step 1: Write the failing tests** (bottom of `setup.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_store_misses_all_required_models() {
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        let missing = missing(&store);
        let keys: Vec<_> = missing.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(
            keys,
            [config::default_final_model(), "silero-vad", "pyannote-seg-3.0", "campplus-zh-en"]
        );
        assert_eq!(missing[0].label, "Speech recognition");
        assert_eq!(missing[1].label, "Voice detection");
        assert_eq!(missing[2].label, "Speaker separation");
    }

    #[test]
    fn verified_models_are_not_missing() {
        let dir = tempfile::tempdir().unwrap();
        let vad = ModelStore::find("silero-vad").unwrap();
        std::fs::write(dir.path().join(vad.file), b"x").unwrap();
        std::fs::write(dir.path().join(format!("{}.verified", vad.file)), vad.sha256).unwrap();
        let store = ModelStore::new(dir.path()).unwrap();
        assert!(missing(&store).iter().all(|m| m.key != "silero-vad"));
        assert_eq!(missing(&store).len(), 3);
    }
}
```

- [ ] **Step 2: Run to verify they fail**

Run: `cargo test -p annotator-app setup`
Expected: compile errors (`missing` not found).

- [ ] **Step 3: Implement** (above the test module)

```rust
//! First-run model setup and loading the final-pass engines.

use std::cell::Cell;
use std::time::{Duration, Instant};

use annotator_core::asr::whisper::WhisperEngine;
use annotator_core::config;
use annotator_core::diarize::SherpaDiarizer;
use annotator_core::models::{ModelFile, ModelStore};
use annotator_core::vad::SileroVad;
use anyhow::Result;
use serde::Serialize;

use crate::jobs::LoadedEngines;

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MissingModel {
    pub key: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DownloadProgress {
    pub key: String,
    pub label: String,
    pub done: u64,
    pub total: Option<u64>,
}

fn required() -> Vec<&'static ModelFile> {
    [config::default_final_model(), "silero-vad", "pyannote-seg-3.0", "campplus-zh-en"]
        .into_iter()
        .map(|key| ModelStore::find(key).expect("registered model"))
        .collect()
}

fn label(key: &str) -> &'static str {
    match key {
        "silero-vad" => "Voice detection",
        k if k.starts_with("whisper") => "Speech recognition",
        _ => "Speaker separation",
    }
}

pub fn missing(store: &ModelStore) -> Vec<MissingModel> {
    required()
        .into_iter()
        .filter(|m| !store.is_ready(m))
        .map(|m| MissingModel { key: m.key.to_string(), label: label(m.key).to_string() })
        .collect()
}

/// Downloads the missing models one by one; progress is throttled per file.
pub fn download_missing(store: &ModelStore, on_progress: &dyn Fn(DownloadProgress)) -> Result<()> {
    for m in required() {
        if store.is_ready(m) {
            continue;
        }
        let last: Cell<Option<Instant>> = Cell::new(None);
        store.ensure_with_progress(m, &|done, total| {
            if total == Some(done) || last.get().is_none_or(|t| t.elapsed() >= PROGRESS_INTERVAL) {
                last.set(Some(Instant::now()));
                on_progress(DownloadProgress {
                    key: m.key.to_string(),
                    label: label(m.key).to_string(),
                    done,
                    total,
                });
            }
        })?;
    }
    Ok(())
}

/// The final-pass engines with the default models (the same wiring as the CLI).
pub fn load_engines(store: &ModelStore) -> Result<LoadedEngines> {
    let key = config::default_final_model();
    let threads = config::default_threads();
    Ok(LoadedEngines {
        asr: Box::new(WhisperEngine::load(&store.path(key)?, key, threads)?),
        diarizer: Box::new(SherpaDiarizer::new(
            &store.path("pyannote-seg-3.0")?,
            &store.path("campplus-zh-en")?,
            threads,
            config::DIAR_THRESHOLD,
            config::MIN_CLUSTER_SECONDS,
        )),
        vad: Box::new(SileroVad::new(&store.path("silero-vad")?)?),
    })
}
```

- [ ] **Step 4: Run the tests**

Run: `cargo test -p annotator-app setup`
Expected: 2 tests pass.

- [ ] **Step 5: Stage**

```bash
git add app/src-tauri/src/setup.rs app/src-tauri/src/lib.rs
```
Commit message: `feat(app): add model setup and engine loading`

---

### Task 12: Tauri commands, state and startup

Commands are synchronous, and Tauri runs synchronous commands on the main thread, so each one must stay short. Anything long runs on its own `std::thread` (downloads) or in the job worker. `reqwest::blocking` must not be created inside an async runtime, so `run()` builds `ModelStore` before the app starts, and the download thread builds its own.

**Files:**
- Create: `app/src-tauri/src/commands.rs`
- Modify: `app/src-tauri/src/lib.rs`

- [ ] **Step 1: Write `commands.rs`**

```rust
//! Tauri command and event layer; the logic lives in the other modules.

use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::thread;

use annotator_core::models::ModelStore;
use annotator_core::transcript::Transcript;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::export::{self, Format};
use crate::jobs::Jobs;
use crate::library::{self, Library, Meta, Source, Speaker, Status};
use crate::recorder::Recorder;
use crate::setup::{self, MissingModel};

pub const MEETING_UPDATED: &str = "meeting-updated";
pub const JOB_PROGRESS: &str = "job-progress";
pub const RECORDING_LEVEL: &str = "recording-level";
pub const RECORDING_ERROR: &str = "recording-error";
pub const SETUP_PROGRESS: &str = "setup-progress";
pub const SETUP_DONE: &str = "setup-done";
pub const SETUP_ERROR: &str = "setup-error";

const TITLE: &str = "Meeting Annotator";
const RECORDING_TITLE: &str = "● Recording · Meeting Annotator";

pub struct AppState {
    pub library: Library,
    pub store: ModelStore,
    pub jobs: Jobs,
    pub recording: Mutex<Option<(String, Recorder)>>,
}

type Res<T> = Result<T, String>;

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[derive(Serialize)]
pub struct MeetingDetail {
    meta: Meta,
    transcript: Option<Transcript>,
    speakers: Vec<Speaker>,
    audio_path: String,
}

#[derive(Serialize)]
pub struct RecordingStarted {
    meta: Meta,
    device: String,
}

fn detail(lib: &Library, id: &str) -> anyhow::Result<MeetingDetail> {
    let meta = lib.load(id)?;
    let transcript = lib.load_transcript(id)?;
    let speakers = transcript.as_ref().map(|t| library::speakers(&meta, t)).unwrap_or_default();
    let audio_path = lib.audio_path(&meta).to_string_lossy().into_owned();
    Ok(MeetingDetail { meta, transcript, speakers, audio_path })
}

fn set_title(app: &AppHandle, title: &str) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_title(title);
    }
}

fn is_recording(state: &AppState, id: &str) -> bool {
    state.recording.lock().unwrap().as_ref().is_some_and(|(rec_id, _)| rec_id == id)
}

#[tauri::command]
pub fn setup_status(state: State<AppState>) -> Vec<MissingModel> {
    setup::missing(&state.store)
}

#[tauri::command]
pub fn download_models(app: AppHandle) {
    thread::spawn(move || {
        let result = ModelStore::new(ModelStore::default_dir())
            .map_err(anyhow::Error::from)
            .and_then(|store| {
                setup::download_missing(&store, &|p| {
                    let _ = app.emit(SETUP_PROGRESS, p);
                })
            });
        let _ = match result {
            Ok(()) => app.emit(SETUP_DONE, ()),
            Err(e) => app.emit(SETUP_ERROR, err(e)),
        };
    });
}

#[tauri::command]
pub fn list_meetings(state: State<AppState>) -> Res<Vec<Meta>> {
    state.library.list().map_err(err)
}

#[tauri::command]
pub fn get_meeting(state: State<AppState>, id: String) -> Res<MeetingDetail> {
    detail(&state.library, &id).map_err(err)
}

#[tauri::command]
pub fn start_recording(
    app: AppHandle,
    state: State<AppState>,
    title: String,
) -> Res<RecordingStarted> {
    let mut recording = state.recording.lock().unwrap();
    if recording.is_some() {
        return Err("A recording is already running.".into());
    }
    let lib = &state.library;
    let meta = lib
        .create(&title, Source::Recorded, "wav", None, Status::Recording)
        .map_err(err)?;
    let (level_app, error_app) = (app.clone(), app.clone());
    let recorder = match Recorder::start(
        &lib.audio_path(&meta),
        move |rms| {
            let _ = level_app.emit(RECORDING_LEVEL, rms);
        },
        move |message| {
            let _ = error_app.emit(RECORDING_ERROR, message);
        },
    ) {
        Ok(r) => r,
        Err(e) => {
            let _ = lib.delete(&meta.id);
            return Err(err(e));
        }
    };
    let device = recorder.device.clone();
    *recording = Some((meta.id.clone(), recorder));
    set_title(&app, RECORDING_TITLE);
    let _ = app.emit(MEETING_UPDATED, &meta);
    Ok(RecordingStarted { meta, device })
}

/// Stops the recording, saves it and queues the final pass.
pub fn stop(app: &AppHandle, state: &AppState, num_speakers: Option<usize>) -> anyhow::Result<Option<Meta>> {
    let Some((id, recorder)) = state.recording.lock().unwrap().take() else {
        return Ok(None);
    };
    set_title(app, TITLE);
    let meta = match recorder.stop() {
        Ok(duration) => {
            state.library.update(&id, |m| m.duration_s = duration)?;
            state.jobs.enqueue(&id, num_speakers)?
        }
        Err(e) => state.library.update(&id, |m| {
            m.status = Status::Failed;
            m.error = Some(format!("The recording could not be saved: {e:#}"));
        })?,
    };
    let _ = app.emit(MEETING_UPDATED, &meta);
    Ok(Some(meta))
}

/// On quit: saves a running recording as `recovered` (the job queue dies with the process,
/// so nothing is queued). If saving fails, startup crash recovery repairs the file instead.
pub fn save_on_exit(state: &AppState) -> anyhow::Result<()> {
    let Some((id, recorder)) = state.recording.lock().unwrap().take() else {
        return Ok(());
    };
    let duration = recorder.stop()?;
    state.library.update(&id, |m| {
        m.status = Status::Recovered;
        m.duration_s = duration;
    })?;
    Ok(())
}

#[tauri::command]
pub fn stop_recording(app: AppHandle, state: State<AppState>, num_speakers: Option<usize>) -> Res<Option<Meta>> {
    stop(&app, &state, num_speakers).map_err(err)
}

#[tauri::command]
pub fn import_audio(state: State<AppState>, path: String) -> Res<Meta> {
    let src = Path::new(&path);
    let ext = src
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .ok_or("The file has no extension, so its format is unknown.")?;
    let title = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = src.file_name().map(|s| s.to_string_lossy().into_owned());
    let lib = &state.library;
    let meta = lib.create(&title, Source::Imported, &ext, name, Status::Queued).map_err(err)?;
    if let Err(e) = fs::copy(src, lib.audio_path(&meta)) {
        let _ = lib.delete(&meta.id);
        return Err(format!("Could not copy {path}: {e}"));
    }
    state.jobs.enqueue(&meta.id, None).map_err(err)
}

#[tauri::command]
pub fn transcribe(state: State<AppState>, id: String, num_speakers: Option<usize>) -> Res<Meta> {
    if is_recording(&state, &id) {
        return Err("Stop the recording first.".into());
    }
    state.jobs.enqueue(&id, num_speakers).map_err(err)
}

#[tauri::command]
pub fn cancel_job(state: State<AppState>, id: String) -> Res<()> {
    state.jobs.cancel(&id).map_err(err)
}

#[tauri::command]
pub fn rename_meeting(state: State<AppState>, id: String, title: String) -> Res<Meta> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Err("The title can't be empty.".into());
    }
    state.library.update(&id, |m| m.title = title).map_err(err)
}

#[tauri::command]
pub fn rename_speaker(state: State<AppState>, id: String, label: String, name: String) -> Res<MeetingDetail> {
    state.library.rename_speaker(&id, &label, &name).map_err(err)?;
    detail(&state.library, &id).map_err(err)
}

#[tauri::command]
pub fn move_segment(state: State<AppState>, id: String, index: usize, label: Option<String>) -> Res<MeetingDetail> {
    state
        .library
        .edit_transcript(&id, |t| library::move_segment(t, index, label.as_deref()))
        .map_err(err)?;
    detail(&state.library, &id).map_err(err)
}

#[tauri::command]
pub fn edit_segment_text(state: State<AppState>, id: String, index: usize, text: String) -> Res<MeetingDetail> {
    state.library.edit_transcript(&id, |t| library::set_text(t, index, &text)).map_err(err)?;
    detail(&state.library, &id).map_err(err)
}

#[tauri::command]
pub fn delete_meeting(state: State<AppState>, id: String) -> Res<()> {
    if is_recording(&state, &id) {
        return Err("Stop the recording first.".into());
    }
    if state.jobs.is_busy(&id) {
        return Err("Cancel the transcription first.".into());
    }
    state.library.delete(&id).map_err(err)
}

#[tauri::command]
pub fn export_meeting(state: State<AppState>, id: String, format: Format, path: String) -> Res<()> {
    let meta = state.library.load(&id).map_err(err)?;
    let transcript = state
        .library
        .load_transcript(&id)
        .map_err(err)?
        .ok_or("This meeting has no transcript yet.")?;
    export::export(&meta, &transcript, format, Path::new(&path)).map_err(err)
}

#[tauri::command]
pub fn open_mic_settings() -> Res<()> {
    std::process::Command::new("open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}
```

The export command is named `export_meeting` (not `export`) so it doesn't collide with the `export` module. If `#[tauri::command]` rejects the elided `State<AppState>`, write `State<'_, AppState>`.

- [ ] **Step 2: Replace `lib.rs`**

```rust
pub mod commands;
pub mod export;
pub mod jobs;
pub mod library;
pub mod recorder;
pub mod setup;

use std::sync::{Arc, Mutex};

use annotator_core::models::ModelStore;
use tauri::{Emitter, Manager, RunEvent};

use commands::{AppState, JOB_PROGRESS, MEETING_UPDATED};
use jobs::{JobEvent, Jobs};
use library::Library;

pub fn run() {
    let library = Library::new(Library::default_root());
    if let Err(e) = library.recover_after_crash(recorder::recover) {
        eprintln!("crash recovery failed: {e:#}");
    }
    let store = ModelStore::new(ModelStore::default_dir()).expect("model store");
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let handle = app.handle().clone();
            let notify: jobs::Notify = Arc::new(move |event| {
                let _ = match event {
                    JobEvent::Updated { meta } => handle.emit(MEETING_UPDATED, meta),
                    progress @ JobEvent::Progress { .. } => handle.emit(JOB_PROGRESS, progress),
                };
            });
            let loader: jobs::Loader = Box::new(|| {
                setup::load_engines(&ModelStore::new(ModelStore::default_dir())?)
            });
            app.manage(AppState {
                jobs: Jobs::start(library.clone(), loader, notify),
                library,
                store,
                recording: Mutex::new(None),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::setup_status,
            commands::download_models,
            commands::list_meetings,
            commands::get_meeting,
            commands::start_recording,
            commands::stop_recording,
            commands::import_audio,
            commands::transcribe,
            commands::cancel_job,
            commands::rename_meeting,
            commands::rename_speaker,
            commands::move_segment,
            commands::edit_segment_text,
            commands::delete_meeting,
            commands::export_meeting,
            commands::open_mic_settings,
        ])
        .build(tauri::generate_context!())
        .expect("error while building the app")
        .run(|app, event| {
            // Closing the window and Cmd+Q both end here; save a running recording first.
            if let RunEvent::Exit = event
                && let Err(e) = commands::save_on_exit(&app.state::<AppState>())
            {
                eprintln!("stopping the recording on exit failed: {e:#}");
            }
        });
}
```

`Builder::setup` takes an `FnOnce`, so moving `library` and `store` into it is fine.

- [ ] **Step 3: Build, test and lint**

```bash
cargo test -p annotator-app
cargo clippy --workspace --all-targets -- -D warnings
cd app && npm run build && cd ..
cargo build -p annotator-app
```
Expected: all app tests pass (library 9, export 3, recorder 8, jobs 6, setup 2), no warnings, build succeeds.

- [ ] **Step 4: Stage**

```bash
git add app/src-tauri/src/commands.rs app/src-tauri/src/lib.rs
```
Commit message: `feat(app): wire commands, events and startup recovery`

---

### Task 13: Frontend foundation: API, strings, formatting, styles, shared components

No JS test runner is added (spec §6). Frontend tasks are verified with `npm run typecheck` and `npm run build`. The Task 17 smoke test checks the whole UI.

**Files:**
- Create: `app/src/api.ts`, `app/src/useEvent.ts`, `app/src/format.ts`, `app/src/strings.ts`, `app/src/styles.css`
- Create: `app/src/components/Toast.tsx`, `Confirm.tsx`, `SpeakersSelect.tsx`, `PaneHeader.tsx`
- Modify: `app/src/main.tsx` (import the stylesheet)

- [ ] **Step 1: `app/src/api.ts`** (mirrors the Rust types in `library.rs`, `commands.rs`, `setup.rs`, `jobs.rs`; Tauri maps camelCase argument names to the snake_case Rust parameters)

```ts
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Status = "recording" | "recovered" | "queued" | "transcribing" | "ready" | "failed" | "cancelled";

export interface Meta {
  version: number;
  id: string;
  title: string;
  created_at: number;
  duration_s: number;
  source: "recorded" | "imported";
  original_name: string | null;
  audio_file: string;
  status: Status;
  error: string | null;
  num_speakers: number | null;
  speaker_names: Record<string, string>;
}

export interface Segment {
  speaker: string;
  start: number;
  end: number;
  text: string;
}

export interface Transcript {
  version: number;
  audio: { inputs: string[]; duration_s: number };
  engine: { asr: string; diarizer: string };
  segments: Segment[];
}

export interface Speaker {
  label: string;
  name: string;
}

export interface MeetingDetail {
  meta: Meta;
  transcript: Transcript | null;
  speakers: Speaker[];
  audio_path: string;
}

export interface MissingModel {
  key: string;
  label: string;
}

export interface DownloadProgress {
  key: string;
  label: string;
  done: number;
  total: number | null;
}

export interface JobProgress {
  kind: "progress";
  id: string;
  stage: string;
  done: number;
  total: number;
}

export type ExportFormat = "markdown" | "json" | "docx";

/** Error text `start_recording` returns when macOS blocks the microphone. */
export const PERMISSION_DENIED = "microphone-permission-denied";

export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return String(e);
}

export const api = {
  setupStatus: () => invoke<MissingModel[]>("setup_status"),
  downloadModels: () => invoke<void>("download_models"),
  listMeetings: () => invoke<Meta[]>("list_meetings"),
  getMeeting: (id: string) => invoke<MeetingDetail>("get_meeting", { id }),
  startRecording: (title: string) => invoke<{ meta: Meta; device: string }>("start_recording", { title }),
  stopRecording: (numSpeakers: number | null) => invoke<Meta | null>("stop_recording", { numSpeakers }),
  importAudio: (path: string) => invoke<Meta>("import_audio", { path }),
  transcribe: (id: string, numSpeakers: number | null) => invoke<Meta>("transcribe", { id, numSpeakers }),
  cancelJob: (id: string) => invoke<void>("cancel_job", { id }),
  renameMeeting: (id: string, title: string) => invoke<Meta>("rename_meeting", { id, title }),
  renameSpeaker: (id: string, label: string, name: string) =>
    invoke<MeetingDetail>("rename_speaker", { id, label, name }),
  moveSegment: (id: string, index: number, label: string | null) =>
    invoke<MeetingDetail>("move_segment", { id, index, label }),
  editSegmentText: (id: string, index: number, text: string) =>
    invoke<MeetingDetail>("edit_segment_text", { id, index, text }),
  deleteMeeting: (id: string) => invoke<void>("delete_meeting", { id }),
  exportMeeting: (id: string, format: ExportFormat, path: string) =>
    invoke<void>("export_meeting", { id, format, path }),
  openMicSettings: () => invoke<void>("open_mic_settings"),
};

type Handler<T> = (value: T) => void;

/** Event names match the constants in `commands.rs`. */
export const events = {
  meetingUpdated: (cb: Handler<Meta>) => listen<Meta>("meeting-updated", (e) => cb(e.payload)),
  jobProgress: (cb: Handler<JobProgress>) => listen<JobProgress>("job-progress", (e) => cb(e.payload)),
  recordingLevel: (cb: Handler<number>) => listen<number>("recording-level", (e) => cb(e.payload)),
  recordingError: (cb: Handler<string>) => listen<string>("recording-error", (e) => cb(e.payload)),
  setupProgress: (cb: Handler<DownloadProgress>) =>
    listen<DownloadProgress>("setup-progress", (e) => cb(e.payload)),
  setupDone: (cb: Handler<null>) => listen<null>("setup-done", (e) => cb(e.payload)),
  setupError: (cb: Handler<string>) => listen<string>("setup-error", (e) => cb(e.payload)),
};
```

- [ ] **Step 2: `app/src/useEvent.ts`**

```ts
import { useEffect, useRef } from "react";
import type { UnlistenFn } from "@tauri-apps/api/event";

/** Listens to a Tauri event while the component is mounted; `handler` may change between renders. */
export function useEvent<T>(
  subscribe: (cb: (value: T) => void) => Promise<UnlistenFn>,
  handler: (value: T) => void,
) {
  const latest = useRef(handler);
  useEffect(() => {
    latest.current = handler;
  });
  useEffect(() => {
    const unlisten = subscribe((value) => latest.current(value));
    return () => {
      void unlisten.then((stop) => stop());
    };
  }, [subscribe]);
}
```

- [ ] **Step 3: `app/src/format.ts`** (`formatTimestamp` matches `format_timestamp` in the core)

```ts
const pad = (n: number) => String(n).padStart(2, "0");

export function formatTimestamp(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`;
}

/** Elapsed recording time, always h:mm:ss with two-digit hours. */
export function formatClock(seconds: number): string {
  const t = Math.max(0, Math.floor(seconds));
  return [Math.floor(t / 3600), Math.floor((t % 3600) / 60), t % 60].map(pad).join(":");
}

export function formatDuration(seconds: number): string {
  const minutes = Math.max(1, Math.round(seconds / 60));
  return minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${minutes % 60} min`;
}

export function formatDate(unixSeconds: number): string {
  return new Date(unixSeconds * 1000).toLocaleDateString("en-GB", { day: "numeric", month: "short" });
}

export function formatMegabytes(bytes: number): string {
  return Math.round(bytes / 1_000_000).toLocaleString("en-US");
}

export function meetingTitle(d: Date): string {
  const day = d.toLocaleDateString("en-GB", { day: "numeric", month: "short" });
  return `Meeting ${day} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
```

- [ ] **Step 4: `app/src/strings.ts`** (all user-facing text)

```ts
import type { Status } from "./api";

export const S = {
  record: "● Record",
  recording: "Recording…",
  importFile: "Import file…",
  meetings: "Meetings",
  noMeetings: "No meetings yet.",
  empty: "Record a meeting or import an audio file to get started.",
  dismiss: "Dismiss",
  cancel: "Cancel",
  delete: "Delete",

  setupTitle: "Download speech models",
  setupBody: "Transcription runs on this Mac. The models are downloaded once, about 1.1 GB in total.",
  download: "Download",
  retry: "Retry",
  setupHint: "If the connection drops, press Retry. The download continues where it stopped.",
  done: "Done",
  waiting: "Waiting",
  megabytes: (done: string, total: string | null) => (total ? `${done} / ${total} MB` : `${done} MB`),

  speakers: "Speakers",
  auto: "Auto",
  stop: "■ Stop",
  notice: "Let everyone in the meeting know it is being recorded.",
  micBlockedTitle: "Microphone access is off",
  micBlockedBody: "Allow Meeting Annotator to use the microphone in System Settings, then press Record again.",
  openSettings: "Open System Settings",

  queued: "Waiting for the previous transcription to finish.",
  stages: {
    load: "Loading models",
    decode: "Reading audio",
    vad: "Finding speech",
    diarize: "Finding speakers",
    transcribe: "Transcribing speech",
  } as Record<string, string>,
  clips: (done: number, total: number) => `${done} of ${total} clips`,
  keepWorking: "You can keep using the app or record another meeting.",

  failedTitle: "Transcription failed",
  cancelledTitle: "Transcription cancelled",
  cancelledBody: "The audio is kept, so you can transcribe it again.",
  recoveredTitle: "Recording recovered",
  recoveredBody: "The app closed during this recording. The audio up to that point was saved.",
  transcribe: "Transcribe",

  exportMenu: "Export ▾",
  exportMarkdown: "Markdown",
  exportWord: "Word",
  exportJson: "JSON",
  exported: (path: string) => `Saved ${path}`,
  moreMenu: "⋯",
  renameMeeting: "Rename meeting",
  transcribeAgain: "Transcribe again",
  newSpeaker: "New speaker…",
  playFrom: (time: string) => `Play from ${time}`,
  confirmRetranscribeTitle: "Transcribe again?",
  confirmRetranscribeBody: "Your edits to this transcript will be replaced.",
  confirmDeleteTitle: "Delete this meeting?",
  confirmDeleteBody: "The recording and its transcript will be removed from this Mac.",

  pills: {
    recording: "REC",
    queued: "Queued",
    failed: "Failed",
    cancelled: "Cancelled",
    recovered: "Recovered",
  } as Partial<Record<Status, string>>,
};
```

- [ ] **Step 5: `app/src/styles.css`**

```css
:root {
  --bg: #f3f4f7;
  --surface: #ffffff;
  --sunken: #e9ebf1;
  --line: #d5d9e3;
  --ink: #1b2130;
  --muted: #5d6577;
  --accent: #d23a3a;
  --progress: #3d6fd8;
  --select: #dfe7fb;
  --ok: #2f8a57;
  color-scheme: light;
  font: 14px/1.5 -apple-system, BlinkMacSystemFont, "Helvetica Neue", sans-serif;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #14171e;
    --surface: #1d212b;
    --sunken: #262b37;
    --line: #353b49;
    --ink: #e6e9f0;
    --muted: #9aa2b3;
    --accent: #ef5a5a;
    --progress: #6c95ef;
    --select: #2b3a5c;
    --ok: #4fbf7f;
    color-scheme: dark;
  }
}
* { box-sizing: border-box; }
html, body, #root { height: 100%; margin: 0; }
body { background: var(--bg); color: var(--ink); }
button, select, input { font: inherit; color: inherit; }
button { cursor: pointer; border-radius: 6px; border: 1px solid var(--line); background: var(--surface); padding: 5px 12px; }
button:disabled { opacity: 0.6; cursor: default; }
button:focus-visible, select:focus-visible, input:focus-visible, [contenteditable]:focus-visible { outline: 2px solid var(--progress); outline-offset: 1px; }
.primary { background: var(--progress); border-color: var(--progress); color: #fff; }
.danger { background: var(--accent); border-color: var(--accent); color: #fff; }
.secondary { background: var(--surface); }
.record { background: var(--accent); border-color: var(--accent); color: #fff; font-weight: 600; }
.link { border: 0; background: none; color: var(--progress); padding: 0 4px; }
.muted { color: var(--muted); }
.small { font-size: 12px; }
.error-text { color: var(--accent); white-space: pre-wrap; }
.danger-text { color: var(--accent); }
.label { font-size: 11px; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); margin: 12px 0 4px; font-weight: 500; }

.app { display: flex; height: 100%; }
.sidebar { width: 260px; flex: none; background: var(--sunken); border-right: 1px solid var(--line); padding: 12px; display: flex; flex-direction: column; gap: 6px; overflow-y: auto; }
.meetings { list-style: none; margin: 0; padding: 0; display: grid; gap: 2px; }
.meeting { width: 100%; border: 0; background: none; text-align: left; padding: 6px 8px; display: grid; grid-template-columns: 1fr auto; gap: 0 6px; }
.meeting.selected { background: var(--select); }
.meeting-title { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.meeting-sub { grid-column: 1; font-size: 12px; color: var(--muted); }
.pill { grid-column: 2; grid-row: 1 / span 2; align-self: center; font-size: 11px; border: 1px solid currentColor; border-radius: 99px; padding: 0 7px; font-variant-numeric: tabular-nums; }
.pill-recording, .pill-failed { color: var(--accent); }
.pill-transcribing, .pill-queued { color: var(--progress); }
.pill-cancelled, .pill-recovered { color: var(--muted); }

.pane { flex: 1; min-width: 0; overflow-y: auto; }
.pane-body { padding: 20px 28px 40px; display: grid; gap: 14px; align-content: start; max-width: 900px; }
.pane-header h1 { font-size: 20px; margin: 0; }
.pane-header p { margin: 2px 0 0; }
.empty { padding: 40px 28px; }
.row { display: flex; justify-content: space-between; gap: 12px; }
.row-actions { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
.status { display: grid; gap: 10px; }
.status h3 { margin: 0; }

.track { height: 8px; border-radius: 99px; background: var(--sunken); overflow: hidden; }
.track > div { height: 100%; background: var(--progress); transition: width 0.2s; }
.track.indeterminate > div { width: 30%; animation: slide 1.2s ease-in-out infinite; }
@keyframes slide { from { transform: translateX(-100%); } to { transform: translateX(340%); } }
@media (prefers-reduced-motion: reduce) { .track.indeterminate > div { animation: none; width: 100%; opacity: 0.4; } }
.progress { display: grid; gap: 10px; max-width: 520px; }
.progress button { justify-self: start; }

.center-pane { display: grid; justify-items: center; gap: 12px; padding-top: 12vh; text-align: center; }
.timer { font: 500 40px ui-monospace, Menlo, monospace; font-variant-numeric: tabular-nums; }
.meter { width: 260px; height: 10px; border-radius: 99px; background: var(--sunken); overflow: hidden; }
.meter > div { height: 100%; background: var(--ok); transition: width 0.1s; }
.notice { background: var(--sunken); border-radius: 6px; padding: 6px 12px; color: var(--muted); }
.speakers-select { display: inline-flex; gap: 6px; align-items: center; color: var(--muted); }

.setup { max-width: 560px; margin: 12vh auto 0; padding: 0 24px; display: grid; gap: 12px; }
.setup h1 { font-size: 22px; margin: 0; }
.downloads { list-style: none; padding: 0; margin: 0; display: grid; gap: 10px; }
.setup button { justify-self: start; }

.transcript-header { display: flex; justify-content: space-between; gap: 12px; align-items: flex-start; }
.actions { display: flex; gap: 6px; }
.menu { position: relative; }
.menu summary { list-style: none; cursor: pointer; border: 1px solid var(--line); border-radius: 6px; padding: 5px 12px; background: var(--surface); }
.menu summary::-webkit-details-marker { display: none; }
.menu-items { position: absolute; right: 0; top: calc(100% + 4px); z-index: 5; background: var(--surface); border: 1px solid var(--line); border-radius: 8px; padding: 4px; display: grid; min-width: 170px; box-shadow: 0 6px 20px rgb(0 0 0 / 0.15); }
.menu-items button { border: 0; text-align: left; background: none; }
.menu-items button:hover { background: var(--select); }
.title-input { font-size: 20px; font-weight: 700; width: 100%; max-width: 480px; }
.chips { display: flex; gap: 6px; flex-wrap: wrap; align-items: center; }
.chip { border-radius: 99px; background: var(--sunken); border: 0; padding: 2px 10px; }
.chip-input { border-radius: 99px; padding: 2px 10px; border: 1px solid var(--progress); width: 160px; }
.player { width: 100%; }
.segments { list-style: none; margin: 0; padding: 0; display: grid; gap: 10px; }
.segment { display: grid; grid-template-columns: auto auto 1fr; gap: 4px 10px; align-items: baseline; }
.timestamp { border: 0; background: none; padding: 0; color: var(--muted); font: 12px ui-monospace, Menlo, monospace; text-decoration: underline dotted; }
.speaker { border: 0; background: none; font-weight: 600; padding: 0; max-width: 180px; }
.text { padding: 0 3px; border-radius: 3px; }
.text:focus { outline: 1.5px solid var(--progress); }

.overlay { position: fixed; inset: 0; background: rgb(0 0 0 / 0.35); display: grid; place-items: center; z-index: 10; }
.dialog { background: var(--surface); border-radius: 10px; padding: 18px 20px; width: min(420px, 90vw); display: grid; gap: 10px; }
.dialog h3, .dialog p { margin: 0; }
.dialog-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 6px; }
.toast { position: fixed; bottom: 16px; left: 50%; transform: translateX(-50%); background: var(--ink); color: var(--bg); padding: 8px 14px; border-radius: 8px; display: flex; gap: 10px; align-items: center; max-width: 80vw; z-index: 20; }
.toast .link { color: var(--bg); text-decoration: underline; }
```

- [ ] **Step 6: Shared components**

`app/src/components/Toast.tsx`:

```tsx
import { useEffect } from "react";
import { S } from "../strings";

export function Toast({ message, onClose }: { message: string; onClose: () => void }) {
  // Depends on the message only: the parent re-renders often (progress events).
  useEffect(() => {
    const timer = setTimeout(onClose, 6000);
    return () => clearTimeout(timer);
  }, [message]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div className="toast" role="status">
      <span>{message}</span>
      <button className="link" onClick={onClose}>
        {S.dismiss}
      </button>
    </div>
  );
}
```

`app/src/components/Confirm.tsx`:

```tsx
import type { ReactNode } from "react";
import { S } from "../strings";

interface Props {
  title: string;
  body: string;
  confirmLabel: string;
  danger?: boolean;
  children?: ReactNode;
  onConfirm: () => void;
  onCancel: () => void;
}

/** In-app confirmation; the webview's confirm() dialog is not used. */
export function Confirm({ title, body, confirmLabel, danger, children, onConfirm, onCancel }: Props) {
  return (
    <div className="overlay" role="dialog" aria-modal="true" aria-label={title}>
      <div className="dialog">
        <h3>{title}</h3>
        <p className="muted">{body}</p>
        {children}
        <div className="dialog-actions">
          <button className="secondary" onClick={onCancel}>
            {S.cancel}
          </button>
          <button className={danger ? "danger" : "primary"} onClick={onConfirm} autoFocus>
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
  );
}
```

`app/src/components/SpeakersSelect.tsx`:

```tsx
import { S } from "../strings";

const COUNTS = [2, 3, 4, 5, 6, 7, 8, 9, 10];

/** `null` means automatic speaker count. */
export function SpeakersSelect({ value, onChange }: { value: number | null; onChange: (n: number | null) => void }) {
  return (
    <label className="speakers-select">
      {S.speakers}
      <select value={value ?? ""} onChange={(e) => onChange(e.target.value ? Number(e.target.value) : null)}>
        <option value="">{S.auto}</option>
        {COUNTS.map((n) => (
          <option key={n} value={n}>
            {n}
          </option>
        ))}
      </select>
    </label>
  );
}
```

`app/src/components/PaneHeader.tsx`:

```tsx
import type { Meta } from "../api";
import { formatDate, formatDuration } from "../format";

export function PaneHeader({ meta }: { meta: Meta }) {
  const details = [formatDate(meta.created_at)];
  if (meta.duration_s > 0) details.push(formatDuration(meta.duration_s));
  if (meta.original_name) details.push(meta.original_name);
  return (
    <div className="pane-header">
      <h1>{meta.title}</h1>
      <p className="muted">{details.join(" · ")}</p>
    </div>
  );
}
```

Add `import "./styles.css";` as the first line of `app/src/main.tsx`.

- [ ] **Step 7: Verify**

Run: `cd app && npm run typecheck && npm run build`
Expected: no type errors; Vite writes `dist/`.

- [ ] **Step 8: Stage**

```bash
git add app/src
```
Commit message: `feat(app): add UI foundation (API client, strings, styles, shared components)`

---

### Task 14: Setup, recording, progress and status panes

**Files:**
- Create: `app/src/components/SetupScreen.tsx`, `RecordingPane.tsx`, `ProgressPane.tsx`, `StatusPane.tsx`

- [ ] **Step 1: `SetupScreen.tsx`**

```tsx
import { useState } from "react";
import { api, errorText, events, type DownloadProgress, type MissingModel } from "../api";
import { formatMegabytes } from "../format";
import { S } from "../strings";
import { useEvent } from "../useEvent";

export function SetupScreen({ missing, onDone }: { missing: MissingModel[]; onDone: () => void }) {
  const [progress, setProgress] = useState<Record<string, DownloadProgress>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEvent(events.setupProgress, (p) => setProgress((all) => ({ ...all, [p.key]: p })));
  useEvent(events.setupDone, () => onDone());
  useEvent(events.setupError, (message) => {
    setBusy(false);
    setError(message);
  });

  function start() {
    setBusy(true);
    setError(null);
    api.downloadModels().catch((e) => {
      setBusy(false);
      setError(errorText(e));
    });
  }

  return (
    <div className="setup">
      <h1>{S.setupTitle}</h1>
      <p className="muted">{S.setupBody}</p>
      <ul className="downloads">
        {missing.map((m) => {
          const p = progress[m.key];
          return (
            <li key={m.key}>
              <div className="row">
                <span>{m.label}</span>
                <span className="muted">{describe(p)}</span>
              </div>
              <div className="track">
                <div style={{ width: `${p?.total ? (100 * p.done) / p.total : 0}%` }} />
              </div>
            </li>
          );
        })}
      </ul>
      {error && <p className="error-text">{error}</p>}
      <button className="primary" disabled={busy} onClick={start}>
        {error ? S.retry : S.download}
      </button>
      <p className="muted small">{S.setupHint}</p>
    </div>
  );
}

function describe(p: DownloadProgress | undefined): string {
  if (!p) return S.waiting;
  if (p.total !== null && p.done >= p.total) return S.done;
  return S.megabytes(formatMegabytes(p.done), p.total === null ? null : formatMegabytes(p.total));
}
```

- [ ] **Step 2: `RecordingPane.tsx`** (also holds the microphone-blocked message)

```tsx
import { useEffect, useState } from "react";
import { events } from "../api";
import { formatClock } from "../format";
import { S } from "../strings";
import { useEvent } from "../useEvent";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  device: string;
  startedAt: number;
  onStop: (numSpeakers: number | null) => void;
}

export function RecordingPane({ device, startedAt, onStop }: Props) {
  const [now, setNow] = useState(Date.now());
  const [level, setLevel] = useState(0);
  const [speakers, setSpeakers] = useState<number | null>(null);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, []);
  useEvent(events.recordingLevel, setLevel);
  return (
    <div className="center-pane">
      <div className="timer">{formatClock((now - startedAt) / 1000)}</div>
      <div className="meter" aria-hidden="true">
        {/* speech RMS is usually below 0.25, so scale it up for the meter */}
        <div style={{ width: `${Math.min(1, level * 4) * 100}%` }} />
      </div>
      <p className="muted">{device}</p>
      <SpeakersSelect value={speakers} onChange={setSpeakers} />
      <button className="record" onClick={() => onStop(speakers)}>
        {S.stop}
      </button>
      <p className="notice">{S.notice}</p>
    </div>
  );
}

export function MicBlocked({ onOpen, onDismiss }: { onOpen: () => void; onDismiss: () => void }) {
  return (
    <div className="pane-body status">
      <h3>{S.micBlockedTitle}</h3>
      <p className="muted">{S.micBlockedBody}</p>
      <div className="row-actions">
        <button className="primary" onClick={onOpen}>
          {S.openSettings}
        </button>
        <button className="secondary" onClick={onDismiss}>
          {S.dismiss}
        </button>
      </div>
    </div>
  );
}
```

- [ ] **Step 3: `ProgressPane.tsx`**

```tsx
import type { JobProgress, Meta } from "../api";
import { S } from "../strings";
import { PaneHeader } from "./PaneHeader";

interface Props {
  meta: Meta;
  progress: JobProgress | undefined;
  onCancel: () => void;
}

export function ProgressPane({ meta, progress, onCancel }: Props) {
  const queued = meta.status === "queued";
  const clips = !queued && progress && progress.total > 0 ? progress : null;
  return (
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="progress">
        {queued ? (
          <p>{S.queued}</p>
        ) : (
          <div className="row">
            <span>{S.stages[progress?.stage ?? "load"] ?? progress?.stage}</span>
            {clips && <span className="muted">{S.clips(clips.done, clips.total)}</span>}
          </div>
        )}
        <div className={clips ? "track" : "track indeterminate"}>
          <div style={clips ? { width: `${(100 * clips.done) / clips.total}%` } : undefined} />
        </div>
        {!queued && <p className="muted">{S.keepWorking}</p>}
        <button className="secondary" onClick={onCancel}>
          {S.cancel}
        </button>
      </div>
    </div>
  );
}
```

- [ ] **Step 4: `StatusPane.tsx`** (failed, cancelled, recovered)

```tsx
import { useState } from "react";
import type { Meta } from "../api";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

interface Props {
  meta: Meta;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
}

export function StatusPane({ meta, onTranscribe, onDelete }: Props) {
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const { title, body } = describe(meta);
  return (
    <div className="pane-body">
      <PaneHeader meta={meta} />
      <div className="status">
        <h3>{title}</h3>
        {body && <p className={meta.status === "failed" ? "error-text" : "muted"}>{body}</p>}
        <div className="row-actions">
          <SpeakersSelect value={speakers} onChange={setSpeakers} />
          <button className="primary" onClick={() => onTranscribe(speakers)}>
            {S.transcribe}
          </button>
          <button className="secondary" onClick={() => setConfirmDelete(true)}>
            {S.delete}
          </button>
        </div>
      </div>
      {confirmDelete && (
        <Confirm
          title={S.confirmDeleteTitle}
          body={S.confirmDeleteBody}
          confirmLabel={S.delete}
          danger
          onConfirm={onDelete}
          onCancel={() => setConfirmDelete(false)}
        />
      )}
    </div>
  );
}

function describe(meta: Meta): { title: string; body: string | null } {
  switch (meta.status) {
    case "failed":
      return { title: S.failedTitle, body: meta.error };
    case "cancelled":
      return { title: S.cancelledTitle, body: S.cancelledBody };
    case "recovered":
      return { title: S.recoveredTitle, body: S.recoveredBody };
    default:
      return { title: meta.title, body: null };
  }
}
```

- [ ] **Step 5: Verify**

Run: `cd app && npm run typecheck`
Expected: no errors.

- [ ] **Step 6: Stage**

```bash
git add app/src/components
```
Commit message: `feat(app): add setup, recording, progress and status panes`

---

### Task 15: Transcript pane: rename, move, edit, play, export

**Files:**
- Create: `app/src/components/TranscriptPane.tsx`

- [ ] **Step 1: Write the component**

```tsx
import { useEffect, useRef, useState, type ReactNode } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { api, type ExportFormat, type MeetingDetail, type Meta, type Speaker } from "../api";
import { formatTimestamp } from "../format";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { PaneHeader } from "./PaneHeader";
import { SpeakersSelect } from "./SpeakersSelect";

const EXPORTS: { format: ExportFormat; label: string; ext: string }[] = [
  { format: "markdown", label: S.exportMarkdown, ext: "md" },
  { format: "docx", label: S.exportWord, ext: "docx" },
  { format: "json", label: S.exportJson, ext: "json" },
];
const NEW_SPEAKER = "__new__";

interface Props {
  meta: Meta;
  onError: (e: unknown) => void;
  onNotice: (message: string) => void;
  onTranscribe: (numSpeakers: number | null) => void;
  onDelete: () => void;
  onRenamed: (meta: Meta) => void;
}

export function TranscriptPane({ meta, onError, onNotice, onTranscribe, onDelete, onRenamed }: Props) {
  const [detail, setDetail] = useState<MeetingDetail | null>(null);
  const [dialog, setDialog] = useState<"retranscribe" | "delete" | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [speakers, setSpeakers] = useState<number | null>(meta.num_speakers);
  const audio = useRef<HTMLAudioElement>(null);

  // `meta` changes whenever the backend reports an update, e.g. after "Transcribe again".
  useEffect(() => {
    api.getMeeting(meta.id).then(setDetail).catch(onError);
  }, [meta]); // eslint-disable-line react-hooks/exhaustive-deps

  const transcript = detail?.transcript;
  if (!detail || !transcript) return null;
  const id = meta.id;

  const update = (request: Promise<MeetingDetail>) => request.then(setDetail).catch(onError);

  function play(start: number) {
    const player = audio.current;
    if (!player) return;
    player.currentTime = start;
    void player.play();
  }

  async function exportAs(format: ExportFormat, ext: string) {
    const path = await save({ defaultPath: `${meta.title}.${ext}`, filters: [{ name: format, extensions: [ext] }] });
    if (!path) return;
    try {
      await api.exportMeeting(id, format, path);
      onNotice(S.exported(path));
    } catch (e) {
      onError(e);
    }
  }

  async function renameMeeting(title: string) {
    setRenaming(false);
    if (!title.trim() || title === meta.title) return;
    try {
      onRenamed(await api.renameMeeting(id, title));
    } catch (e) {
      onError(e);
    }
  }

  return (
    <div className="pane-body">
      <header className="transcript-header">
        {renaming ? (
          <InlineInput initial={meta.title} className="title-input" onDone={renameMeeting} />
        ) : (
          <PaneHeader meta={meta} />
        )}
        <div className="actions">
          <Menu label={S.exportMenu}>
            {EXPORTS.map((x) => (
              <button key={x.format} onClick={() => exportAs(x.format, x.ext)}>
                {x.label}
              </button>
            ))}
          </Menu>
          <Menu label={S.moreMenu}>
            <button onClick={() => setRenaming(true)}>{S.renameMeeting}</button>
            <button onClick={() => setDialog("retranscribe")}>{S.transcribeAgain}</button>
            <button className="danger-text" onClick={() => setDialog("delete")}>
              {S.delete}
            </button>
          </Menu>
        </div>
      </header>

      <SpeakerChips speakers={detail.speakers} onRename={(label, name) => update(api.renameSpeaker(id, label, name))} />
      <audio ref={audio} className="player" controls src={convertFileSrc(detail.audio_path)} />

      <ol className="segments">
        {transcript.segments.map((seg, i) => (
          <li key={i} className="segment">
            <button
              className="timestamp"
              title={S.playFrom(formatTimestamp(seg.start))}
              onClick={() => play(seg.start)}
            >
              {formatTimestamp(seg.start)}
            </button>
            <select
              className="speaker"
              value={seg.speaker}
              onChange={(e) => update(api.moveSegment(id, i, e.target.value === NEW_SPEAKER ? null : e.target.value))}
            >
              {detail.speakers.map((s) => (
                <option key={s.label} value={s.label}>
                  {s.name}
                </option>
              ))}
              <option value={NEW_SPEAKER}>{S.newSpeaker}</option>
            </select>
            <div
              className="text"
              contentEditable
              suppressContentEditableWarning
              spellCheck={false}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !e.shiftKey) {
                  e.preventDefault();
                  e.currentTarget.blur();
                } else if (e.key === "Escape") {
                  e.currentTarget.textContent = seg.text;
                  e.currentTarget.blur();
                }
              }}
              onBlur={(e) => {
                const text = (e.currentTarget.textContent ?? "").trim();
                if (text !== seg.text) update(api.editSegmentText(id, i, text));
              }}
            >
              {seg.text}
            </div>
          </li>
        ))}
      </ol>

      {dialog === "retranscribe" && (
        <Confirm
          title={S.confirmRetranscribeTitle}
          body={S.confirmRetranscribeBody}
          confirmLabel={S.transcribeAgain}
          onConfirm={() => {
            setDialog(null);
            onTranscribe(speakers);
          }}
          onCancel={() => setDialog(null)}
        >
          <SpeakersSelect value={speakers} onChange={setSpeakers} />
        </Confirm>
      )}
      {dialog === "delete" && (
        <Confirm
          title={S.confirmDeleteTitle}
          body={S.confirmDeleteBody}
          confirmLabel={S.delete}
          danger
          onConfirm={onDelete}
          onCancel={() => setDialog(null)}
        />
      )}
    </div>
  );
}

function SpeakerChips({ speakers, onRename }: { speakers: Speaker[]; onRename: (label: string, name: string) => void }) {
  const [editing, setEditing] = useState<string | null>(null);
  return (
    <div className="chips">
      <span className="muted">{S.speakers}</span>
      {speakers.map((s) =>
        editing === s.label ? (
          <InlineInput
            key={s.label}
            initial={s.name}
            className="chip-input"
            onDone={(name) => {
              setEditing(null);
              if (name !== s.name) onRename(s.label, name);
            }}
          />
        ) : (
          <button key={s.label} className="chip" onClick={() => setEditing(s.label)}>
            {s.name} ✎
          </button>
        ),
      )}
    </div>
  );
}

/** Enter or blur saves, Escape restores; `onDone` fires once. */
function InlineInput({ initial, className, onDone }: { initial: string; className: string; onDone: (value: string) => void }) {
  const [value, setValue] = useState(initial);
  const finished = useRef(false);
  const finish = (v: string) => {
    if (finished.current) return;
    finished.current = true;
    onDone(v);
  };
  return (
    <input
      className={className}
      autoFocus
      value={value}
      onChange={(e) => setValue(e.target.value)}
      onBlur={() => finish(value)}
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(value);
        if (e.key === "Escape") finish(initial);
      }}
    />
  );
}

/** Dropdown on a native <details>; picking an item closes it. */
function Menu({ label, children }: { label: string; children: ReactNode }) {
  const ref = useRef<HTMLDetailsElement>(null);
  return (
    <details
      className="menu"
      ref={ref}
      onClick={(e) => {
        if ((e.target as HTMLElement).tagName === "BUTTON") ref.current?.removeAttribute("open");
      }}
    >
      <summary>{label}</summary>
      <div className="menu-items">{children}</div>
    </details>
  );
}
```

- [ ] **Step 2: Verify**

Run: `cd app && npm run typecheck`
Expected: no errors.

- [ ] **Step 3: Stage**

```bash
git add app/src/components/TranscriptPane.tsx
```
Commit message: `feat(app): add transcript pane with editing, playback and export`

---

### Task 16: Sidebar and app shell

**Files:**
- Create: `app/src/components/Sidebar.tsx`
- Modify: `app/src/App.tsx` (replace the placeholder)

- [ ] **Step 1: `Sidebar.tsx`**

```tsx
import type { JobProgress, Meta } from "../api";
import { formatDate, formatDuration } from "../format";
import { S } from "../strings";

interface Props {
  meetings: Meta[];
  selected: string | null;
  recording: boolean;
  progress: Record<string, JobProgress>;
  onSelect: (id: string) => void;
  onRecord: () => void;
  onImport: () => void;
}

export function Sidebar({ meetings, selected, recording, progress, onSelect, onRecord, onImport }: Props) {
  return (
    <aside className="sidebar">
      <button className="record" onClick={onRecord} disabled={recording}>
        {recording ? S.recording : S.record}
      </button>
      <button className="secondary" onClick={onImport}>
        {S.importFile}
      </button>
      <h2 className="label">{S.meetings}</h2>
      {meetings.length === 0 && <p className="muted">{S.noMeetings}</p>}
      <ul className="meetings">
        {meetings.map((m) => (
          <li key={m.id}>
            <button className={m.id === selected ? "meeting selected" : "meeting"} onClick={() => onSelect(m.id)}>
              <span className="meeting-title">{m.title}</span>
              <span className="meeting-sub">
                {formatDate(m.created_at)}
                {m.duration_s > 0 && ` · ${formatDuration(m.duration_s)}`}
              </span>
              <Pill meta={m} progress={progress[m.id]} />
            </button>
          </li>
        ))}
      </ul>
    </aside>
  );
}

function Pill({ meta, progress }: { meta: Meta; progress: JobProgress | undefined }) {
  if (meta.status === "transcribing") {
    const text = progress && progress.total > 0 ? `${Math.floor((100 * progress.done) / progress.total)}%` : "…";
    return <span className="pill pill-transcribing">{text}</span>;
  }
  const text = S.pills[meta.status];
  return text ? <span className={`pill pill-${meta.status}`}>{text}</span> : null;
}
```

- [ ] **Step 2: `App.tsx`**

```tsx
import { useCallback, useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { api, errorText, events, PERMISSION_DENIED, type JobProgress, type Meta, type MissingModel } from "./api";
import { MicBlocked, RecordingPane } from "./components/RecordingPane";
import { ProgressPane } from "./components/ProgressPane";
import { SetupScreen } from "./components/SetupScreen";
import { Sidebar } from "./components/Sidebar";
import { StatusPane } from "./components/StatusPane";
import { Toast } from "./components/Toast";
import { TranscriptPane } from "./components/TranscriptPane";
import { meetingTitle } from "./format";
import { S } from "./strings";
import { useEvent } from "./useEvent";

const AUDIO_EXTENSIONS = ["wav", "mp3", "m4a", "aac", "mp4", "flac", "ogg"];

export default function App() {
  const [missing, setMissing] = useState<MissingModel[] | null>(null);
  const check = useCallback(() => {
    api.setupStatus().then(setMissing);
  }, []);
  useEffect(check, [check]);
  if (missing === null) return null;
  return missing.length > 0 ? <SetupScreen missing={missing} onDone={check} /> : <Main />;
}

interface Recording {
  id: string;
  device: string;
  startedAt: number;
}

function Main() {
  const [meetings, setMeetings] = useState<Meta[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [recording, setRecording] = useState<Recording | null>(null);
  const [progress, setProgress] = useState<Record<string, JobProgress>>({});
  const [toast, setToast] = useState<string | null>(null);
  const [micBlocked, setMicBlocked] = useState(false);
  const fail = (e: unknown) => setToast(errorText(e));

  useEffect(() => {
    api.listMeetings().then(setMeetings).catch(fail);
  }, []);
  useEvent(events.meetingUpdated, (meta) => {
    setMeetings((list) => upsert(list, meta));
    if (meta.status === "queued") {
      setProgress(({ [meta.id]: _stale, ...rest }) => rest);
    }
  });
  useEvent(events.jobProgress, (p) => setProgress((all) => ({ ...all, [p.id]: p })));
  useEvent(events.recordingError, (message) => {
    setToast(message);
    void stopRecording(null);
  });

  async function startRecording() {
    setMicBlocked(false);
    try {
      const started = await api.startRecording(meetingTitle(new Date()));
      setRecording({ id: started.meta.id, device: started.device, startedAt: Date.now() });
      setSelected(started.meta.id);
    } catch (e) {
      if (errorText(e) === PERMISSION_DENIED) setMicBlocked(true);
      else fail(e);
    }
  }

  async function stopRecording(numSpeakers: number | null) {
    setRecording(null);
    try {
      await api.stopRecording(numSpeakers);
    } catch (e) {
      fail(e);
    }
  }

  async function importFile() {
    const path = await open({ multiple: false, directory: false, filters: [{ name: "Audio", extensions: AUDIO_EXTENSIONS }] });
    if (typeof path !== "string") return;
    try {
      setSelected((await api.importAudio(path)).id);
    } catch (e) {
      fail(e);
    }
  }

  async function transcribe(id: string, numSpeakers: number | null) {
    try {
      await api.transcribe(id, numSpeakers);
    } catch (e) {
      fail(e);
    }
  }

  async function remove(id: string) {
    try {
      await api.deleteMeeting(id);
      setMeetings((list) => list.filter((m) => m.id !== id));
      setSelected(null);
    } catch (e) {
      fail(e);
    }
  }

  const meta = meetings.find((m) => m.id === selected);
  let pane;
  if (micBlocked) {
    pane = <MicBlocked onOpen={() => api.openMicSettings().catch(fail)} onDismiss={() => setMicBlocked(false)} />;
  } else if (!meta) {
    pane = <p className="empty muted">{S.empty}</p>;
  } else if (recording?.id === meta.id) {
    pane = <RecordingPane device={recording.device} startedAt={recording.startedAt} onStop={stopRecording} />;
  } else if (meta.status === "queued" || meta.status === "transcribing") {
    pane = <ProgressPane meta={meta} progress={progress[meta.id]} onCancel={() => api.cancelJob(meta.id).catch(fail)} />;
  } else if (meta.status === "ready") {
    pane = (
      <TranscriptPane
        meta={meta}
        onError={fail}
        onNotice={setToast}
        onTranscribe={(n) => transcribe(meta.id, n)}
        onDelete={() => remove(meta.id)}
        onRenamed={(m) => setMeetings((list) => upsert(list, m))}
      />
    );
  } else {
    pane = <StatusPane meta={meta} onTranscribe={(n) => transcribe(meta.id, n)} onDelete={() => remove(meta.id)} />;
  }

  return (
    <div className="app">
      <Sidebar
        meetings={meetings}
        selected={selected}
        recording={recording !== null}
        progress={progress}
        onSelect={setSelected}
        onRecord={startRecording}
        onImport={importFile}
      />
      <main className="pane">{pane}</main>
      {toast && <Toast message={toast} onClose={() => setToast(null)} />}
    </div>
  );
}

/** Replaces or adds a meeting, keeping newest first (ids are creation times). */
function upsert(list: Meta[], meta: Meta): Meta[] {
  return [meta, ...list.filter((m) => m.id !== meta.id)].sort((a, b) => Number(b.id) - Number(a.id));
}
```

`_stale` is intentionally unused (destructuring removes the key); if `noUnusedLocals` flags it, replace the line with `setProgress((all) => { const next = { ...all }; delete next[meta.id]; return next; });`.

- [ ] **Step 3: Verify the whole app builds**

```bash
cd app && npm run typecheck && npm run build && cd ..
cargo build -p annotator-app
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```
Expected: all succeed; test counts: core + CLI as before plus the new core tests, app 28.

- [ ] **Step 4: Stage**

```bash
git add app/src
```
Commit message: `feat(app): add sidebar and app shell`

---

### Task 17: Smoke test, docs and memory

The smoke test needs a person at the Mac (microphone, clicks, permission prompt). The controller asks the user to run it and report each step's result; nothing is marked done without that report.

- [ ] **Step 1: Build a debug bundle**

```bash
cd app && npx tauri build --debug --bundles app && cd ..
```
Expected: `target/debug/bundle/macos/Meeting Annotator.app`.

- [ ] **Step 2: Manual checklist**

The user launches the app with `open "target/debug/bundle/macos/Meeting Annotator.app"`. Item 1 needs an empty models directory, and `open` doesn't pass environment variables, so for item 1 run the executable directly:

```bash
ANNOTATOR_MODELS_DIR=/tmp/annotator-empty-models "target/debug/bundle/macos/Meeting Annotator.app/Contents/MacOS/"*
```

1. Empty models directory: the setup screen shows 4 rows; Download shows progress; quit mid-download and relaunch, Download resumes (progress starts above 0); after completion the library opens.
2. Normal launch: press Record; the macOS microphone prompt appears (first time); the timer runs, the meter moves, the title bar shows "● Recording". Speak for 30 s with a second voice if possible; press Stop; the meeting shows Queued/percentage, then the transcript.
3. Rename a speaker chip; move a segment to another speaker and to "New speaker…"; edit a segment's text (Enter saves); click a timestamp and hear the audio from that point. Switch meetings and back: the edits persisted.
4. Export Markdown, Word and JSON; open each file: names and edited text appear.
5. Import an mp3 or m4a: it transcribes.
6. Start a recording, then `kill -9` the app process (`pkill -9 -f "Meeting Annotator.app"`); relaunch: the meeting shows "Recording recovered"; Transcribe works. Repeat with Cmd+Q instead of `kill -9`: same result.
7. Transcribe again (⋯ menu) asks for confirmation; Delete asks for confirmation and removes the meeting folder under `~/Library/Application Support/meeting-annotator/meetings/`.
8. With microphone access turned off in System Settings, Record shows "Microphone access is off" and the button opens the settings pane.

Record the result of every item in the final report, with the failure text for any item that fails.

- [ ] **Step 3: Docs**

- `docs/superpowers/specs/2026-09-27-desktop-app-design.md`: set `**Status:**` to `Implemented (sub-project 2a)` and record deviations found during implementation, in the spec's existing style.
- Memory: update `core-pipeline-status.md` (project memory) with 2a's state and any follow-ups.

- [ ] **Step 4: Stage**

```bash
git add docs/superpowers/specs/2026-09-27-desktop-app-design.md
```
Commit message: `docs: mark desktop app (2a) spec as implemented`
