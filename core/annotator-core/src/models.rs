use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use reqwest::StatusCode;
use sha2::{Digest, Sha256};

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
    client: reqwest::blocking::Client,
    attempts: u32,
}

impl ModelStore {
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self> {
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(60)) // per-read stall timeout; stalls are retried and resumed
            .build()
            .map_err(|e| Error::Model(e.to_string()))?;
        Ok(Self {
            dir: dir.into(),
            client,
            attempts: 5,
        })
    }

    pub fn with_attempts(mut self, attempts: u32) -> Self {
        self.attempts = attempts.max(1);
        self
    }

    /// `ANNOTATOR_MODELS_DIR`, else `<user data dir>/meeting-annotator/models`.
    pub fn default_dir() -> PathBuf {
        std::env::var_os("ANNOTATOR_MODELS_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(std::env::temp_dir)
                    .join("meeting-annotator")
                    .join("models")
            })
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
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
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
    use super::*;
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
        m.assert(); // exactly one request
    }

    #[test]
    fn checksum_mismatch_fails_and_removes_file() {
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
    }

    #[test]
    fn resumes_partial_download_with_range_request() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(GET).path("/m.bin").header("range", "bytes=3-");
            then.status(206).body("lo world");
        });
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("m.bin.part"), b"hel").unwrap();
        let store = ModelStore::new(dir.path()).unwrap().with_attempts(1);
        let p = store.ensure(&file(&server, sha(b"hello world"))).unwrap();
        assert_eq!(std::fs::read(p).unwrap(), b"hello world");
        m.assert();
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
}
