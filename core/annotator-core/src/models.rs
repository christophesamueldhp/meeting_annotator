use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, TryLockError};
use std::time::Duration;

use reqwest::StatusCode;
use sha2::{Digest, Sha256};

use crate::http;
use crate::pipeline::{CANCEL_POLL, CancelToken};
use crate::{Error, Result};

pub struct ModelFile {
    pub key: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

/// Pinned model files (URLs at fixed revisions; sha256 from eval/models.lock.json or the Hugging Face API).
pub const MODELS: &[ModelFile] = &[
    ModelFile {
        key: "whisper-large-v3-q5_0",
        file: "ggml-large-v3-q5_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-q5_0.bin",
        sha256: "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1",
    },
    ModelFile {
        key: "whisper-large-v3-turbo-q5_0",
        file: "ggml-large-v3-turbo-q5_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    },
    ModelFile {
        key: "whisper-large-v3-turbo-q8_0",
        file: "ggml-large-v3-turbo-q8_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q8_0.bin",
        sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1",
    },
    ModelFile {
        key: "whisper-tiny-q5_1",
        file: "ggml-tiny-q5_1.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-tiny-q5_1.bin",
        sha256: "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7",
    },
    ModelFile {
        key: "silero-vad",
        file: "silero_vad.onnx",
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
        sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
    },
    ModelFile {
        key: "pyannote-seg-3.0",
        file: "pyannote-segmentation-3.0.onnx",
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/9403a6902bb58e3d5ae8c7e77c3422de279db2e0/model.onnx",
        sha256: "220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079",
    },
    ModelFile {
        key: "campplus-zh-en",
        file: "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
        sha256: "aa3cfc16963a10586a9393f5035d6d6b57e98d358b347f80c2a30bf4f00ceba2",
    },
];

/// Download progress: bytes of the file on disk so far, and its full size when known.
pub type Progress<'a> = &'a dyn Fn(u64, Option<u64>);

pub struct ModelStore {
    dir: PathBuf,
    client: reqwest::Client,
    attempts: u32,
    backoff: Duration,
    max_download_bytes: u64,
}

const READ_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_BACKOFF: Duration = Duration::from_secs(16);
const MAX_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;

impl ModelStore {
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self> {
        Self::new_with_read_timeout(dir, READ_TIMEOUT)
    }

    fn new_with_read_timeout(dir: impl Into<PathBuf>, read_timeout: Duration) -> Result<Self> {
        let builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(read_timeout);
        #[cfg(not(test))]
        let builder = builder.https_only(true);
        let client = builder
            .build()
            .map_err(|e| Error::Model(e.without_url().to_string()))?;
        Ok(Self {
            dir: dir.into(),
            client,
            attempts: 5,
            backoff: Duration::from_secs(1),
            max_download_bytes: MAX_DOWNLOAD_BYTES,
        })
    }

    #[cfg(test)]
    fn with_max_download_bytes(mut self, limit: u64) -> Self {
        self.max_download_bytes = limit;
        self
    }

    pub fn with_attempts(mut self, attempts: u32) -> Self {
        self.attempts = attempts.max(1);
        self
    }

    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff.min(MAX_BACKOFF);
        self
    }

    /// `ANNOTATOR_MODELS_DIR`, else `<user data dir>/meeting-annotator/models`.
    pub fn default_dir() -> PathBuf {
        Self::default_dir_from(
            |name| std::env::var_os(name),
            dirs::data_dir(),
            dirs::home_dir(),
        )
    }

    fn default_dir_from(
        read_env: impl Fn(&str) -> Option<std::ffi::OsString>,
        data_dir: Option<PathBuf>,
        home_dir: Option<PathBuf>,
    ) -> PathBuf {
        if let Some(value) = read_env("ANNOTATOR_MODELS_DIR") {
            match value.to_str() {
                Some(s) => {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        return PathBuf::from(trimmed);
                    }
                }
                None if !value.is_empty() => return PathBuf::from(value),
                None => {}
            }
        }
        if let Some(dir) = data_dir {
            return dir.join("meeting-annotator").join("models");
        }
        if let Some(home) = home_dir {
            return home
                .join(".local")
                .join("share")
                .join("meeting-annotator")
                .join("models");
        }
        private_temp_models_dir()
    }

    pub fn find(key: &str) -> Result<&'static ModelFile> {
        MODELS.iter().find(|m| m.key == key).ok_or_else(|| {
            let known: Vec<&str> = MODELS.iter().map(|m| m.key).collect();
            Error::Model(format!(
                "unknown model '{key}' (known: {})",
                known.join(", ")
            ))
        })
    }

    /// Path to a verified model file, downloading it first if needed.
    pub fn path(&self, key: &str) -> Result<PathBuf> {
        self.ensure(Self::find(key)?)
    }

    /// True when the file is downloaded and its checksum was verified.
    pub fn is_ready(&self, m: &ModelFile) -> bool {
        let marker = self.dir.join(format!("{}.verified", m.file));
        self.dir.join(m.file).exists()
            && fs::read_to_string(marker).ok().as_deref() == Some(m.sha256)
    }

    pub fn ready_path(&self, key: &str) -> Result<Option<PathBuf>> {
        let model = Self::find(key)?;
        Ok(self.is_ready(model).then(|| self.dir.join(model.file)))
    }

    pub fn ensure(&self, m: &ModelFile) -> Result<PathBuf> {
        self.ensure_with_progress(m, &|_, _| {})
    }

    pub fn ensure_with_progress(&self, m: &ModelFile, progress: Progress) -> Result<PathBuf> {
        self.ensure_with_progress_cancel(m, &CancelToken::default(), progress)
    }

    pub fn ensure_with_progress_cancel(
        &self,
        m: &ModelFile,
        cancel: &CancelToken,
        progress: Progress,
    ) -> Result<PathBuf> {
        static ENSURE_LOCK: Mutex<()> = Mutex::new(());
        cancel.check()?;
        let dest = self.dir.join(m.file);
        if self.is_ready(m) {
            return Ok(dest);
        }
        let _guard = loop {
            cancel.check()?;
            match ENSURE_LOCK.try_lock() {
                Ok(guard) => break guard,
                Err(TryLockError::Poisoned(e)) => break e.into_inner(),
                Err(TryLockError::WouldBlock) => cancel.sleep(CANCEL_POLL)?,
            }
        };
        if self.is_ready(m) {
            return Ok(dest);
        }
        fs::create_dir_all(&self.dir)?;
        if dest.exists() {
            let digest = sha256_file_cancel(&dest, cancel)?;
            if digest != m.sha256 {
                fs::remove_file(&dest)?;
                return Err(Error::Model(format!(
                    "{}: sha256 {digest} does not match pinned {}",
                    m.file, m.sha256
                )));
            }
        } else {
            let part = part_path(&dest);
            eprintln!("downloading {} ...", m.file);
            self.download(m.url, &part, cancel, progress)?;
            let digest = sha256_file_cancel(&part, cancel)?;
            if digest != m.sha256 {
                let _ = fs::remove_file(&part);
                return Err(Error::Model(format!(
                    "{}: sha256 {digest} does not match pinned {}",
                    m.file, m.sha256
                )));
            }
            fs::rename(&part, &dest)?;
        }
        write_verified_atomic(&self.dir, m.file, m.sha256)?;
        Ok(dest)
    }

    fn download(
        &self,
        url: &str,
        part: &Path,
        cancel: &CancelToken,
        progress: Progress,
    ) -> Result<()> {
        let mut last = String::new();
        let mut backoff = self.backoff;
        for attempt in 1..=self.attempts {
            cancel.check()?;
            let result = http::run(http::cancellable(
                cancel,
                self.download_once(url, part, cancel, progress),
            ));
            cancel.check()?;
            match result {
                Ok(()) => return Ok(()),
                Err(e) => {
                    last = e.to_string();
                    eprintln!(
                        "download attempt {attempt}/{} failed: {last}",
                        self.attempts
                    );
                }
            }
            if attempt < self.attempts {
                cancel.sleep(backoff)?;
                backoff = (backoff * 2).min(MAX_BACKOFF);
            }
        }
        Err(Error::Model(format!(
            "download failed after {} attempts: {last}",
            self.attempts
        )))
    }

    async fn download_once(
        &self,
        url: &str,
        part: &Path,
        cancel: &CancelToken,
        progress: Progress<'_>,
    ) -> Result<()> {
        let mut have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        if have > self.max_download_bytes {
            let _ = fs::remove_file(part);
            have = 0;
        }
        let mut response = loop {
            let mut request = self.client.get(url);
            if have > 0 {
                request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
            }
            let response = request
                .send()
                .await
                .map_err(|e| Error::Model(e.without_url().to_string()))?;
            cancel.check()?;
            if response.status() != StatusCode::RANGE_NOT_SATISFIABLE || have == 0 {
                break response;
            }
            let total = response
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("bytes */"))
                .and_then(|value| value.parse::<u64>().ok());
            if total == Some(have) {
                return Ok(());
            }
            have = 0;
            fs::remove_file(part)?;
        };
        let status = response.status();
        if !status.is_success() {
            return Err(Error::Model(format!("HTTP {status}")));
        }
        let resumed = if status == StatusCode::PARTIAL_CONTENT {
            let expected_prefix = format!("bytes {have}-");
            let valid_range = have > 0
                && response
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.starts_with(&expected_prefix));
            if !valid_range {
                if have > 0 {
                    let _ = fs::remove_file(part);
                }
                return Err(Error::Model(format!(
                    "unexpected 206 Partial Content response (expected Content-Range starting with '{expected_prefix}')"
                )));
            }
            true
        } else {
            false
        };
        let mut done = if resumed { have } else { 0 };
        let total = response.content_length().map(|n| n.saturating_add(done));
        if total.is_some_and(|n| n > self.max_download_bytes) {
            return Err(Error::Model("download exceeds maximum allowed size".into()));
        }
        let mut file = if resumed {
            OpenOptions::new().append(true).open(part)?
        } else {
            File::create(part)?
        };
        progress(done, total);
        loop {
            cancel.check()?;
            let Some(chunk) = response
                .chunk()
                .await
                .map_err(|e| Error::Model(format!("download read failed: {}", e.without_url())))?
            else {
                break;
            };
            let next_done = done.saturating_add(chunk.len() as u64);
            if next_done > self.max_download_bytes {
                drop(file);
                let _ = fs::remove_file(part);
                return Err(Error::Model("download exceeds maximum allowed size".into()));
            }
            file.write_all(&chunk)?;
            done = next_done;
            progress(done, total);
        }
        file.flush()?;
        Ok(())
    }
}

fn part_path(dest: &Path) -> PathBuf {
    dest.with_file_name(format!(
        "{}.part",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("model")
    ))
}

fn write_verified_atomic(dir: &Path, file: &str, sha256: &str) -> Result<()> {
    let marker = dir.join(format!("{file}.verified"));
    let tmp = dir.join(format!("{file}.verified.tmp"));
    fs::write(&tmp, sha256)?;
    fs::rename(&tmp, &marker)?;
    Ok(())
}

fn private_temp_models_dir() -> PathBuf {
    let root = std::env::temp_dir().join(format!("meeting-annotator-{}", std::process::id()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let _ = fs::DirBuilder::new().mode(0o700).create(&root);
    }
    root.join("models")
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    sha256_file_cancel(path, &CancelToken::default())
}

fn sha256_file_cancel(path: &Path, cancel: &CancelToken) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        cancel.check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::time::Instant;

    use super::*;
    use crate::http::tests::{accept_request, assert_disconnected};
    use httpmock::prelude::*;

    fn leak(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn sha(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn file(server: &MockServer, sha256: String) -> ModelFile {
        ModelFile {
            key: "test",
            file: "m.bin",
            url: leak(server.url("/m.bin")),
            sha256: leak(sha256),
        }
    }

    #[test]
    fn downloads_verifies_and_skips_second_download() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(200).body("hello world");
        });
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let mf = file(&server, sha(b"hello world"));
        let p = store.ensure(&mf).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"hello world");
        store.ensure(&mf).unwrap();
        m.assert();
    }

    #[test]
    fn checksum_mismatch_fails_before_rename_and_cleans_partial() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(200).body("tampered");
        });
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let err = store.ensure(&file(&server, "0".repeat(64))).unwrap_err();
        assert!(
            matches!(err, Error::Model(ref m) if m.contains("does not match")),
            "{err}"
        );
        assert!(!dir.path().join("m.bin").exists());
        assert!(!dir.path().join("m.bin.part").exists());
        assert!(!dir.path().join("m.bin.verified").exists());
    }

    #[test]
    fn resumes_partial_download_with_range_request() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(GET).path("/m.bin").header("range", "bytes=3-");
            then.status(206)
                .header("content-range", "bytes 3-10/11")
                .body("lo world");
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("m.bin.part"), b"hel").unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let p = store.ensure(&file(&server, sha(b"hello world"))).unwrap();
        assert_eq!(std::fs::read(p).unwrap(), b"hello world");
        m.assert();
    }

    #[test]
    fn a_rejected_range_restarts_from_zero_when_the_partial_length_is_wrong() {
        let server = MockServer::start();
        let rejected = server.mock(|when, then| {
            when.method(GET).path("/m.bin").header("range", "bytes=8-");
            then.status(416).header("content-range", "bytes */5");
        });
        let full = server.mock(|when, then| {
            when.method(GET).path("/m.bin").header_missing("range");
            then.status(200).body("model");
        });
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("m.bin.part"), b"too long").unwrap();
        let model = file(&server, sha(b"model"));
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        assert_eq!(fs::read(store.ensure(&model).unwrap()).unwrap(), b"model");
        rejected.assert_calls(1);
        full.assert_calls(1);
    }

    #[test]
    fn resumes_when_server_ignores_range_and_returns_full_body() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(200).body("hello world");
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("m.bin.part"), b"hel").unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let p = store.ensure(&file(&server, sha(b"hello world"))).unwrap();
        assert_eq!(std::fs::read(p).unwrap(), b"hello world");
        m.assert();
    }

    #[test]
    fn unknown_key_is_an_error_and_registry_is_consistent() {
        assert!(matches!(ModelStore::find("nope"), Err(Error::Model(_))));
        for m in MODELS {
            assert_eq!(m.sha256.len(), 64, "{}", m.key);
            assert!(ModelStore::find(m.key).is_ok());
        }
    }

    #[test]
    fn progress_reports_bytes_up_to_file_size_including_resume() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/m.bin").header("range", "bytes=3-");
            then.status(206)
                .header("content-range", "bytes 3-10/11")
                .body("lo world");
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

    #[test]
    fn steadily_streaming_a_model_can_take_longer_than_the_read_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let model = ModelFile {
            key: "test",
            file: "m.bin",
            url: leak(format!("http://{}/m.bin", listener.local_addr().unwrap())),
            sha256: leak(sha(b"abcd")),
        };
        let server = std::thread::spawn(move || {
            let mut connection = accept_request(listener);
            connection
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\na")
                .unwrap();
            for byte in b"bcd" {
                std::thread::sleep(Duration::from_millis(200));
                connection.write_all(&[*byte]).unwrap();
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new_with_read_timeout(dir.path(), Duration::from_millis(500))
            .unwrap()
            .with_attempts(1);
        let path = store.ensure(&model).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"abcd");
        server.join().unwrap();
    }

    #[test]
    fn a_stalled_body_disconnects_on_cancel_and_keeps_received_bytes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/m.bin", listener.local_addr().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let cancel = CancelToken::default();
        let dest = dir.path().join("m.bin");
        let (received, written) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let server = scope.spawn(move || {
                let mut connection = accept_request(listener);
                connection
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\na")
                    .unwrap();
                assert_disconnected(connection);
            });
            let cancel_request = &cancel;
            let canceller = scope.spawn(move || {
                written.recv_timeout(Duration::from_secs(2)).unwrap();
                let start = Instant::now();
                cancel_request.cancel();
                start
            });
            let part = part_path(&dest);
            let result = store.download(&url, &part, &cancel, &|done, _| {
                if done > 0 {
                    received.send(()).unwrap();
                }
            });
            let returned = Instant::now();
            assert!(matches!(result, Err(Error::Cancelled)));
            assert!(returned.duration_since(canceller.join().unwrap()) < Duration::from_secs(1));
            server.join().unwrap();
        });
        assert!(!dest.exists());
        assert_eq!(fs::read(dest.with_extension("bin.part")).unwrap(), b"a");
    }

    #[test]
    fn cancelling_after_a_chunk_leaves_a_resumable_partial_file() {
        let server = MockServer::start();
        let request = server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(200).body("hello world");
        });
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path())
            .unwrap()
            .with_backoff(Duration::ZERO);
        let model = file(&server, sha(b"hello world"));
        let cancel = CancelToken::default();
        let result = store.ensure_with_progress_cancel(&model, &cancel, &|done, _| {
            if done > 0 {
                cancel.cancel();
            }
        });
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(dir.path().join("m.bin.part").metadata().unwrap().len() > 0);
        assert!(!dir.path().join(model.file).exists());
        assert!(!store.is_ready(&model));
        request.assert_calls(1);
    }

    #[test]
    fn a_failed_download_retries_up_to_the_attempt_limit() {
        let server = MockServer::start();
        let request = server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(503);
        });
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path())
            .unwrap()
            .with_attempts(3)
            .with_backoff(Duration::ZERO);
        let result = store.ensure(&file(&server, sha(b"hello world")));
        assert!(matches!(result, Err(Error::Model(e)) if e.contains("after 3 attempts")));
        request.assert_calls(3);
    }

    #[test]
    fn cancelling_during_backoff_prevents_another_request() {
        let server = MockServer::start();
        let request = server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(503);
        });
        let dir = tempfile::tempdir().unwrap();
        let cancel = CancelToken::default();
        let store = ModelStore::new(dir.path())
            .unwrap()
            .with_backoff(Duration::from_secs(16));
        let model = file(&server, sha(b"hello world"));
        std::thread::scope(|scope| {
            let worker =
                scope.spawn(|| store.ensure_with_progress_cancel(&model, &cancel, &|_, _| {}));
            let deadline = Instant::now() + Duration::from_secs(5);
            while request.calls() == 0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(50));
            let cancelled_at = Instant::now();
            cancel.cancel();
            assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
            assert!(cancelled_at.elapsed() < Duration::from_secs(3));
        });
        request.assert_calls(1);
    }

    #[test]
    fn rejects_invalid_or_unsolicited_206_content_range_and_restarts_cleanly() {
        let server = MockServer::start();
        let bad_206 = server.mock(|when, then| {
            when.method(GET).path("/m.bin").header("range", "bytes=3-");
            then.status(206)
                .header("content-range", "bytes 0-10/11")
                .body("hello world");
        });
        let full = server.mock(|when, then| {
            when.method(GET).path("/m.bin").header_missing("range");
            then.status(200).body("hello world");
        });
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("m.bin.part"), b"hel").unwrap();
        let store = ModelStore::new(dir.path())
            .unwrap()
            .with_attempts(2)
            .with_backoff(Duration::ZERO);
        let p = store.ensure(&file(&server, sha(b"hello world"))).unwrap();
        assert_eq!(fs::read(p).unwrap(), b"hello world");
        bad_206.assert_calls(1);
        full.assert_calls(1);

        let unsolicited_server = MockServer::start();
        unsolicited_server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(206)
                .header("content-range", "bytes 0-4/5")
                .body("hello");
        });
        let dir2 = tempfile::tempdir().unwrap();
        let store2 = ModelStore::new(dir2.path()).unwrap().with_attempts(1);
        let err = store2
            .ensure(&file(&unsolicited_server, sha(b"hello")))
            .unwrap_err();
        assert!(err.to_string().contains("206"), "{err}");
    }

    #[test]
    fn download_size_limit_rejects_oversize_payloads() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET).path("/m.bin");
            then.status(200).body("0123456789abcdef");
        });
        let dir = tempfile::tempdir().unwrap();
        let store = ModelStore::new(dir.path())
            .unwrap()
            .with_attempts(1)
            .with_max_download_bytes(8);
        let err = store
            .ensure(&file(&server, sha(b"0123456789abcdef")))
            .unwrap_err();
        assert!(err.to_string().contains("maximum allowed size"), "{err}");
        assert!(!dir.path().join("m.bin").exists());
    }

    #[test]
    fn default_dir_trims_env_and_avoids_shared_tmp_fallback() {
        let from_env = ModelStore::default_dir_from(
            |_| Some("  /custom/models  ".into()),
            Some(PathBuf::from("/data")),
            Some(PathBuf::from("/home/u")),
        );
        assert_eq!(from_env, PathBuf::from("/custom/models"));

        let blank_env = ModelStore::default_dir_from(
            |_| Some("   ".into()),
            Some(PathBuf::from("/data")),
            Some(PathBuf::from("/home/u")),
        );
        assert_eq!(blank_env, PathBuf::from("/data/meeting-annotator/models"));

        let home_fallback =
            ModelStore::default_dir_from(|_| None, None, Some(PathBuf::from("/home/u")));
        assert_eq!(
            home_fallback,
            PathBuf::from("/home/u/.local/share/meeting-annotator/models")
        );

        let temp_fallback = ModelStore::default_dir_from(|_| None, None, None);
        assert_ne!(
            temp_fallback,
            std::env::temp_dir()
                .join("meeting-annotator")
                .join("models")
        );
    }
}
