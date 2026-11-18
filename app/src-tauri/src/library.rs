//! Meeting folders on disk: `meta.json`, the audio file and `transcript.json`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use annotator_core::transcript::Transcript;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::recorder::has_sound;
use crate::settings::{Retention, Settings};

const META: &str = "meta.json";
const TRANSCRIPT: &str = "transcript.json";
const NOTES: &str = "notes.json";
/// File name of the system-audio track of an online meeting.
pub const SYSTEM_AUDIO: &str = "system.wav";
/// File name of the mixed mic+system track played back for online meetings.
pub const PLAYBACK: &str = "playback.wav";
const SECONDS_PER_DAY: u64 = 86_400;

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
    /// System-audio track of an online meeting; absent in meetings saved before 2b.
    #[serde(default)]
    pub system_audio_file: Option<String>,
    pub status: Status,
    pub error: Option<String>,
    pub num_speakers: Option<usize>,
    pub speaker_names: BTreeMap<String, String>,
    /// When the audio files were removed (unix seconds); the transcript and notes stay.
    #[serde(default)]
    pub audio_deleted_at: Option<u64>,
    /// When the user confirmed the participants were told about the recording (unix seconds);
    /// absent in imported meetings and in recordings made before the confirmation existed.
    #[serde(default)]
    pub consent_confirmed_at: Option<u64>,
}

impl Meta {
    /// Recorded with a system-audio track for the remote participants.
    pub fn online(&self) -> bool {
        self.system_audio_file.is_some()
    }

    /// A final pass needs the audio.
    pub fn can_transcribe(&self) -> bool {
        self.audio_deleted_at.is_none()
    }
}

/// A meeting as the frontend receives it: the stored metadata plus answers derived from it,
/// which are not written to `meta.json`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MeetingView {
    #[serde(flatten)]
    meta: Meta,
    online: bool,
    can_transcribe: bool,
}

impl From<Meta> for MeetingView {
    fn from(meta: Meta) -> Self {
        Self {
            online: meta.online(),
            can_transcribe: meta.can_transcribe(),
            meta,
        }
    }
}

/// How a recording ended.
#[derive(Debug, Clone, PartialEq)]
pub enum RecordingEnd {
    /// Saved, and the final pass is queued next; the status stays until then.
    Saved {
        duration_s: f64,
    },
    /// Saved without a final pass: on quit, after a crash, or when queueing failed.
    Recovered {
        duration_s: f64,
    },
    Failed(String),
}

/// How a final pass ended.
#[derive(Debug, Clone, PartialEq)]
pub enum PassEnd {
    Done {
        duration_s: f64,
    },
    Cancelled,
    Failed(String),
    /// The app quit or crashed while the pass was queued or running.
    Interrupted,
}

/// When the audio of a meeting has outlived `retention` (unix seconds); never for audio
/// that is kept forever or already deleted.
pub fn audio_due_at(meta: &Meta, retention: Retention) -> Option<u64> {
    let days = retention.days()?;
    meta.audio_deleted_at
        .is_none()
        .then(|| meta.created_at + days * SECONDS_PER_DAY)
}

fn audio_in_use(status: Status) -> bool {
    matches!(
        status,
        Status::Recording | Status::Queued | Status::Transcribing
    )
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Speaker {
    pub label: String,
    pub name: String,
}

/// Notes of a meeting with how they were made; `edited` once the user changed them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredNotes {
    pub notes: annotator_core::notes::Notes,
    pub model: String,
    pub created_at: u64,
    pub edited: bool,
    /// The meeting was transcribed again after these notes were written.
    #[serde(default)]
    pub outdated: bool,
}

#[derive(Clone)]
pub struct Library {
    root: PathBuf,
    /// Serializes reads-modify-writes across all clones (background job + Tauri commands).
    lock: Arc<Mutex<()>>,
}

impl Library {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            lock: Arc::new(Mutex::new(())),
        }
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

    pub fn system_audio_path(&self, meta: &Meta) -> Option<PathBuf> {
        meta.system_audio_file
            .as_ref()
            .map(|f| self.root.join(&meta.id).join(f))
    }

    /// The mixed mic+system track for an online meeting, once it exists; else the mic-only audio.
    pub fn playback_path(&self, meta: &Meta) -> PathBuf {
        let playback = self.root.join(&meta.id).join(PLAYBACK);
        if meta.system_audio_file.is_some() && playback.exists() {
            playback
        } else {
            self.audio_path(meta)
        }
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
        self.create_with(title, source, audio_ext, original_name, status, |_| {})
    }

    /// A meeting about to be recorded, with a system-audio track when `online`.
    pub fn create_recording(
        &self,
        title: &str,
        online: bool,
        consent_confirmed_at: u64,
    ) -> Result<Meta> {
        self.create_with(
            title,
            Source::Recorded,
            "wav",
            None,
            Status::Recording,
            |m| {
                m.consent_confirmed_at = Some(consent_confirmed_at);
                if online {
                    m.system_audio_file = Some(SYSTEM_AUDIO.into());
                }
            },
        )
    }

    fn create_with(
        &self,
        title: &str,
        source: Source,
        audio_ext: &str,
        original_name: Option<String>,
        status: Status,
        adjust: impl FnOnce(&mut Meta),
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
        let mut meta = Meta {
            version: 1,
            id,
            title: title.to_string(),
            created_at: now.as_secs(),
            duration_s: 0.0,
            source,
            original_name,
            audio_file: format!("audio.{audio_ext}"),
            system_audio_file: None,
            status,
            error: None,
            num_speakers: None,
            speaker_names: BTreeMap::new(),
            audio_deleted_at: None,
            consent_confirmed_at: None,
        };
        adjust(&mut meta);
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
        let meta: Meta =
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        let names = std::iter::once(&meta.audio_file).chain(&meta.system_audio_file);
        for name in names {
            if Path::new(name).file_name() != Some(OsStr::new(name)) {
                bail!("invalid audio file {name:?} in {}", path.display());
            }
        }
        Ok(meta)
    }

    pub fn save(&self, meta: &Meta) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        self.save_locked(meta)
    }

    fn save_locked(&self, meta: &Meta) -> Result<()> {
        write_atomic(
            &self.dir(&meta.id)?.join(META),
            serde_json::to_string_pretty(meta)?.as_bytes(),
        )
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Meta)) -> Result<Meta> {
        let _guard = self.lock.lock().unwrap();
        let mut meta = self.load(id)?;
        f(&mut meta);
        self.save_locked(&meta)?;
        Ok(meta)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<Meta> {
        self.update(id, |m| m.title = title.to_string())
    }

    /// Records how a recording ended. A system track that was not kept (silent, empty or
    /// broken) is dropped, which loses only the remote side.
    pub fn recording_ended(&self, id: &str, system_kept: bool, end: RecordingEnd) -> Result<Meta> {
        self.update(id, |m| {
            if !system_kept {
                m.system_audio_file = None;
            }
            match end {
                RecordingEnd::Saved { duration_s } => m.duration_s = duration_s,
                RecordingEnd::Recovered { duration_s } => {
                    m.status = Status::Recovered;
                    m.duration_s = duration_s;
                }
                RecordingEnd::Failed(error) => {
                    m.status = Status::Failed;
                    m.error = Some(error);
                }
            }
        })
    }

    /// Marks the meeting queued for a final pass; refused once its audio was deleted.
    pub fn queue_final_pass(&self, id: &str, num_speakers: Option<usize>) -> Result<Meta> {
        let _guard = self.lock.lock().unwrap();
        let mut meta = self.load(id)?;
        if !meta.can_transcribe() {
            bail!("The audio of this meeting was deleted, so it can't be transcribed again.");
        }
        meta.status = Status::Queued;
        meta.error = None;
        meta.num_speakers = num_speakers;
        self.save_locked(&meta)?;
        Ok(meta)
    }

    pub fn final_pass_started(&self, id: &str) -> Result<Meta> {
        self.update(id, |m| m.status = Status::Transcribing)
    }

    /// Records how a final pass ended. A pass that did not finish must not hide a transcript
    /// from an earlier run: the meeting stays `ready` and the error says what happened.
    pub fn final_pass_ended(&self, id: &str, end: PassEnd) -> Result<Meta> {
        let _guard = self.lock.lock().unwrap();
        let mut meta = self.load(id)?;
        let has_transcript = self.has_transcript(id);
        let (status, error) = match end {
            PassEnd::Done { duration_s } => {
                if let Err(e) = self.mark_notes_outdated_locked(id) {
                    eprintln!("meeting {id}: failed to mark notes outdated: {e:#}");
                }
                meta.duration_s = duration_s;
                meta.speaker_names.clear();
                (Status::Ready, None)
            }
            PassEnd::Cancelled if has_transcript => (
                Status::Ready,
                Some("Transcription cancelled; showing the previous transcript.".into()),
            ),
            PassEnd::Cancelled => (Status::Cancelled, meta.error.take()),
            PassEnd::Failed(error) if has_transcript => (Status::Ready, Some(error)),
            PassEnd::Failed(error) => (Status::Failed, Some(error)),
            PassEnd::Interrupted if has_transcript => (
                Status::Ready,
                Some("Interrupted; showing the previous transcript.".into()),
            ),
            PassEnd::Interrupted => (Status::Failed, Some("Interrupted".into())),
        };
        meta.status = status;
        meta.error = error;
        self.save_locked(&meta)?;
        Ok(meta)
    }

    pub fn has_transcript(&self, id: &str) -> bool {
        self.dir(id).is_ok_and(|d| d.join(TRANSCRIPT).exists())
    }

    pub fn load_transcript(&self, id: &str) -> Result<Option<Transcript>> {
        let path = self.dir(id)?.join(TRANSCRIPT);
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        Ok(Some(
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?,
        ))
    }

    pub fn save_transcript(&self, id: &str, t: &Transcript) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        self.save_transcript_locked(id, t)
    }

    fn save_transcript_locked(&self, id: &str, t: &Transcript) -> Result<()> {
        write_atomic(&self.dir(id)?.join(TRANSCRIPT), t.to_json().as_bytes())
    }

    pub fn load_notes(&self, id: &str) -> Result<Option<StoredNotes>> {
        let path = self.dir(id)?.join(NOTES);
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        Ok(Some(
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?,
        ))
    }

    pub fn save_notes(&self, id: &str, notes: &StoredNotes) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        self.save_notes_locked(id, notes)
    }

    fn save_notes_locked(&self, id: &str, notes: &StoredNotes) -> Result<()> {
        let json = serde_json::to_string_pretty(notes)?;
        write_atomic(&self.dir(id)?.join(NOTES), json.as_bytes())
    }

    /// Replaces the notes' content with the user's edit and marks them edited.
    pub fn edit_notes(&self, id: &str, notes: annotator_core::notes::Notes) -> Result<StoredNotes> {
        let _guard = self.lock.lock().unwrap();
        let mut stored = self
            .load_notes(id)?
            .context("this meeting has no notes yet")?;
        stored.notes = notes;
        stored.edited = true;
        self.save_notes_locked(id, &stored)?;
        Ok(stored)
    }

    /// Flags existing notes as written from an earlier transcript; no notes is not an error.
    fn mark_notes_outdated_locked(&self, id: &str) -> Result<()> {
        let Some(mut stored) = self.load_notes(id)? else {
            return Ok(());
        };
        stored.outdated = true;
        self.save_notes_locked(id, &stored)
    }

    /// Removes the meeting folder with its audio and all derived data.
    pub fn delete(&self, id: &str) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        fs::remove_dir_all(self.dir(id)?)?;
        Ok(())
    }

    /// Removes the audio files and records when; the transcript, notes and metadata stay.
    pub fn delete_audio(&self, id: &str) -> Result<Meta> {
        let _guard = self.lock.lock().unwrap();
        let mut meta = self.load(id)?;
        if meta.audio_deleted_at.is_some() {
            return Ok(meta);
        }
        if meta.status == Status::Recording {
            bail!("Stop the recording first.");
        }
        if audio_in_use(meta.status) {
            bail!("Cancel the transcription first.");
        }
        let dir = self.dir(id)?;
        // By name, not through `system_audio_file`: a dropped system track can still be on disk.
        for name in [meta.audio_file.as_str(), SYSTEM_AUDIO, PLAYBACK] {
            match fs::remove_file(dir.join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        meta.audio_deleted_at = Some(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs());
        self.save_locked(&meta)?;
        Ok(meta)
    }

    /// Meetings whose audio has outlived `retention` at `now` (unix seconds). Only meetings
    /// with a readable transcript count, and never one that is recording or being transcribed.
    pub fn audio_due(&self, retention: Retention, now: u64) -> Vec<Meta> {
        if retention.days().is_none() {
            return Vec::new();
        }
        let mut due = self.list().unwrap_or_default();
        due.retain(|m| {
            audio_due_at(m, retention).is_some_and(|at| now >= at)
                && !audio_in_use(m.status)
                && matches!(self.load_transcript(&m.id), Ok(Some(_)))
        });
        due
    }

    /// Deletes the audio that is due and returns the meetings it was removed from. Does
    /// nothing until the first-launch retention notice has been answered.
    pub fn delete_due_audio(&self, settings: &Settings, now: u64) -> Vec<Meta> {
        if !settings.retention_notice_answered {
            return Vec::new();
        }
        self.audio_due(settings.retention, now)
            .iter()
            .filter_map(|m| match self.delete_audio(&m.id) {
                Ok(meta) => Some(meta),
                Err(e) => {
                    eprintln!("deleting the audio of meeting {} failed: {e:#}", m.id);
                    None
                }
            })
            .collect()
    }

    /// How many meetings would lose their audio at `now` under each period.
    pub fn audio_due_counts(&self, now: u64) -> BTreeMap<Retention, usize> {
        [
            Retention::Days7,
            Retention::Days30,
            Retention::Days90,
            Retention::Never,
        ]
        .into_iter()
        .map(|r| (r, self.audio_due(r, now).len()))
        .collect()
    }

    /// Stores the answer to the first-launch retention notice, then deletes the audio that
    /// is due. Nothing is deleted when the answer cannot be saved.
    pub fn answer_retention_notice(
        &self,
        settings_path: &Path,
        retention: Retention,
        now: u64,
    ) -> Result<(Settings, Vec<Meta>)> {
        let settings = Settings {
            retention,
            retention_notice_answered: true,
        };
        settings.save(settings_path)?;
        let deleted = self.delete_due_audio(&settings, now);
        Ok((settings, deleted))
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
    /// (or `failed` if the audio can't be repaired); interrupted jobs become `failed`,
    /// or `ready` if a transcript from an earlier run already exists.
    pub fn recover_after_crash(&self, repair_wav: impl Fn(&Path) -> Result<f64>) -> Result<()> {
        for meta in self.list()? {
            let result = match meta.status {
                Status::Recording => {
                    let repaired = repair_wav(&self.audio_path(&meta));
                    let system_kept = self
                        .system_audio_path(&meta)
                        .is_none_or(|p| repair_wav(&p).is_ok_and(|d| d > 0.0) && has_sound(&p));
                    let end = match repaired {
                        Ok(duration_s) => RecordingEnd::Recovered { duration_s },
                        Err(e) => {
                            RecordingEnd::Failed(format!("Recording could not be recovered: {e}"))
                        }
                    };
                    self.recording_ended(&meta.id, system_kept, end)
                }
                Status::Queued | Status::Transcribing => {
                    self.final_pass_ended(&meta.id, PassEnd::Interrupted)
                }
                _ => continue,
            };
            if let Err(e) = result {
                eprintln!(
                    "recover_after_crash: failed to update meeting {}: {e:#}",
                    meta.id
                );
            }
        }
        Ok(())
    }

    pub fn edit_transcript(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Transcript) -> Result<()>,
    ) -> Result<Transcript> {
        let _guard = self.lock.lock().unwrap();
        let mut t = self
            .load_transcript(id)?
            .context("this meeting has no transcript yet")?;
        edit(&mut t)?;
        self.save_transcript_locked(id, &t)?;
        Ok(t)
    }
}

/// Assigns a segment to `label`, or to a new speaker when `label` is `None`.
/// `speaker_names` is consulted too, so a new speaker never reuses a label that
/// still carries a custom name from an earlier, now-orphaned assignment.
pub fn move_segment(
    t: &mut Transcript,
    index: usize,
    label: Option<&str>,
    speaker_names: &BTreeMap<String, String>,
) -> Result<()> {
    let label = label.map_or_else(|| next_label(t, speaker_names), str::to_string);
    let seg = t.segments.get_mut(index).context("segment not found")?;
    seg.speaker = label;
    Ok(())
}

pub fn set_text(t: &mut Transcript, index: usize, text: &str) -> Result<()> {
    let seg = t.segments.get_mut(index).context("segment not found")?;
    seg.text = text.trim().to_string();
    seg.failed = false;
    Ok(())
}

fn next_label(t: &Transcript, speaker_names: &BTreeMap<String, String>) -> String {
    let max = t
        .segments
        .iter()
        .map(|s| s.speaker.as_str())
        .chain(speaker_names.keys().map(String::as_str))
        .filter_map(|s| s.strip_prefix("spk")?.parse::<usize>().ok())
        .max();
    format!("spk{}", max.map_or(0, |n| n + 1))
}

/// The user's name for a pipeline label, else "Speaker N" for `spk{N-1}`, else the label.
pub fn display_name(meta: &Meta, label: &str) -> String {
    if let Some(name) = meta.speaker_names.get(label) {
        return name.clone();
    }
    match label
        .strip_prefix("spk")
        .and_then(|n| n.parse::<usize>().ok())
    {
        Some(n) => format!("Speaker {}", n + 1),
        None => label.to_string(),
    }
}

/// Speakers in order of first appearance, with display names.
pub fn speakers(meta: &Meta, t: &Transcript) -> Vec<Speaker> {
    let mut out: Vec<Speaker> = Vec::new();
    for seg in &t.segments {
        if !out.iter().any(|s| s.label == seg.speaker) {
            out.push(Speaker {
                label: seg.speaker.clone(),
                name: display_name(meta, &seg.speaker),
            });
        }
    }
    out
}

/// Who talks most in each of `buckets` equal slices of the meeting, as an index into
/// `speakers(meta, t)` (first appearance order); `None` where nobody talks.
pub fn speaker_strip(t: &Transcript, buckets: usize) -> Vec<Option<u8>> {
    let mut order: Vec<&str> = Vec::new();
    for seg in &t.segments {
        if !order.contains(&seg.speaker.as_str()) {
            order.push(&seg.speaker);
        }
    }
    let last_end = t.segments.iter().map(|s| s.end).fold(0.0, f64::max);
    let duration = if t.audio.duration_s > 0.0 {
        t.audio.duration_s
    } else {
        last_end
    };
    if duration <= 0.0 {
        return vec![None; buckets];
    }
    let width = duration / buckets as f64;
    (0..buckets)
        .map(|b| {
            let (lo, hi) = (b as f64 * width, (b + 1) as f64 * width);
            let mut talk = vec![0.0_f64; order.len()];
            for seg in &t.segments {
                let overlap = seg.end.min(hi) - seg.start.max(lo);
                if overlap > 0.0 {
                    let i = order
                        .iter()
                        .position(|s| *s == seg.speaker)
                        .expect("listed above");
                    talk[i] += overlap;
                }
            }
            talk.iter()
                .enumerate()
                .filter(|(_, talk_s)| **talk_s > 0.0)
                // On equal talk time the earlier speaker wins.
                .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(&a.0)))
                .map(|(i, _)| u8::try_from(i).unwrap_or(u8::MAX))
        })
        .collect()
}

/// Copy of the transcript with display names in place of labels, for export.
pub fn named(meta: &Meta, t: &Transcript) -> Transcript {
    let mut t = t.clone();
    for seg in &mut t.segments {
        seg.speaker = display_name(meta, &seg.speaker);
    }
    t
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use annotator_core::transcript::{AudioInfo, EngineInfo, Segment};

    pub(crate) fn transcript(labels: &[&str]) -> Transcript {
        Transcript {
            version: 1,
            audio: AudioInfo {
                inputs: vec!["audio.wav".into()],
                duration_s: 9.0,
            },
            engine: EngineInfo {
                asr: "fake".into(),
                diarizer: "fake".into(),
            },
            segments: labels
                .iter()
                .enumerate()
                .map(|(i, l)| Segment {
                    speaker: l.to_string(),
                    start: i as f64,
                    end: i as f64 + 1.0,
                    text: format!("text {i}"),
                    failed: false,
                })
                .collect(),
        }
    }

    fn lib() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        (dir, lib)
    }

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_800_000_000;

    /// A meeting created `age_days` ago, with audio on disk.
    fn aged(lib: &Library, status: Status, age_days: u64, with_transcript: bool) -> Meta {
        let m = lib
            .create("T", Source::Recorded, "wav", None, status)
            .unwrap();
        fs::write(lib.audio_path(&m), "pcm").unwrap();
        if with_transcript {
            lib.save_transcript(&m.id, &transcript(&["spk0"])).unwrap();
        }
        lib.update(&m.id, |m| m.created_at = NOW - age_days * DAY)
            .unwrap()
    }

    fn due_ids(lib: &Library, retention: Retention) -> Vec<String> {
        let mut ids: Vec<String> = lib
            .audio_due(retention, NOW)
            .into_iter()
            .map(|m| m.id)
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn audio_is_due_once_the_meeting_is_older_than_the_period() {
        let (_d, lib) = lib();
        let _young = aged(&lib, Status::Ready, 6, true);
        let week = aged(&lib, Status::Ready, 7, true);
        let old = aged(&lib, Status::Ready, 40, true);
        assert_eq!(due_ids(&lib, Retention::Days7), [week.id, old.id.clone()]);
        assert_eq!(due_ids(&lib, Retention::Days30), [old.id]);
        assert!(due_ids(&lib, Retention::Days90).is_empty());
        assert!(due_ids(&lib, Retention::Never).is_empty());
    }

    #[test]
    fn audio_is_never_due_without_a_transcript_or_while_in_use() {
        let (_d, lib) = lib();
        for status in [Status::Failed, Status::Cancelled, Status::Recovered] {
            aged(&lib, status, 400, false);
        }
        for status in [Status::Recording, Status::Queued, Status::Transcribing] {
            aged(&lib, status, 400, true);
        }
        let unreadable = aged(&lib, Status::Ready, 400, true);
        fs::write(lib.root().join(&unreadable.id).join(TRANSCRIPT), "{").unwrap();
        let gone = aged(&lib, Status::Ready, 400, true);
        lib.delete_audio(&gone.id).unwrap();
        assert!(due_ids(&lib, Retention::Days7).is_empty());
    }

    fn answered(retention: Retention) -> Settings {
        Settings {
            retention,
            retention_notice_answered: true,
        }
    }

    #[test]
    fn the_sweep_deletes_due_audio_and_keeps_everything_else() {
        let (_d, lib) = lib();
        let young = aged(&lib, Status::Ready, 3, true);
        let old = aged(&lib, Status::Ready, 31, true);
        let deleted = lib.delete_due_audio(&answered(Retention::Days30), NOW);
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].id, old.id);
        assert!(deleted[0].audio_deleted_at.is_some());
        assert!(!lib.audio_path(&old).exists());
        assert!(lib.has_transcript(&old.id));
        assert!(lib.audio_path(&young).exists());
        assert!(
            lib.delete_due_audio(&answered(Retention::Days30), NOW)
                .is_empty()
        );
    }

    #[test]
    fn the_sweep_deletes_nothing_while_the_notice_is_unanswered() {
        let (_d, lib) = lib();
        let old = aged(&lib, Status::Ready, 400, true);
        let settings = Settings {
            retention: Retention::Days7,
            retention_notice_answered: false,
        };
        assert!(lib.delete_due_audio(&settings, NOW).is_empty());
        assert!(lib.audio_path(&old).exists());
        assert_eq!(lib.load(&old.id).unwrap().audio_deleted_at, None);
    }

    #[test]
    fn the_notice_counts_the_meetings_due_under_each_period() {
        let (_d, lib) = lib();
        assert!(lib.audio_due_counts(NOW).values().all(|&n| n == 0));
        aged(&lib, Status::Ready, 3, true);
        aged(&lib, Status::Ready, 8, true);
        aged(&lib, Status::Ready, 31, true);
        aged(&lib, Status::Failed, 400, false);
        let counts = lib.audio_due_counts(NOW);
        assert_eq!(counts[&Retention::Days7], 2);
        assert_eq!(counts[&Retention::Days30], 1);
        assert_eq!(counts[&Retention::Days90], 0);
        assert_eq!(counts[&Retention::Never], 0);
    }

    #[test]
    fn answering_the_notice_saves_the_choice_and_then_deletes_due_audio() {
        let (d, lib) = lib();
        let path = d.path().join("settings.json");
        let young = aged(&lib, Status::Ready, 3, true);
        let old = aged(&lib, Status::Ready, 8, true);
        let (settings, deleted) = lib
            .answer_retention_notice(&path, Retention::Days7, NOW)
            .unwrap();
        assert_eq!(settings, answered(Retention::Days7));
        assert_eq!(Settings::load(&path), settings);
        assert_eq!(deleted.len(), 1);
        assert_eq!(deleted[0].id, old.id);
        assert!(!lib.audio_path(&old).exists());
        assert!(lib.audio_path(&young).exists());
    }

    #[test]
    fn answering_never_sets_the_flag_and_deletes_nothing() {
        let (d, lib) = lib();
        let path = d.path().join("settings.json");
        let old = aged(&lib, Status::Ready, 400, true);
        let (settings, deleted) = lib
            .answer_retention_notice(&path, Retention::Never, NOW)
            .unwrap();
        assert!(settings.retention_notice_answered);
        assert!(Settings::load(&path).retention_notice_answered);
        assert!(deleted.is_empty());
        assert!(lib.audio_path(&old).exists());
    }

    #[test]
    fn an_answer_that_cannot_be_saved_deletes_nothing() {
        let (d, lib) = lib();
        let old = aged(&lib, Status::Ready, 400, true);
        // A folder where the settings file should be makes the save fail.
        let path = d.path().join("settings.json");
        fs::create_dir(&path).unwrap();
        assert!(
            lib.answer_retention_notice(&path, Retention::Days7, NOW)
                .is_err()
        );
        assert!(lib.audio_path(&old).exists());
    }

    #[test]
    fn strip_marks_who_talks_most_per_slice() {
        // Segments of one second at 0, 1 and 2; the meeting is 9 s long.
        let t = transcript(&["spk1", "spk0", "spk1"]);
        assert_eq!(speaker_strip(&t, 3), vec![Some(0), None, None]);
        assert_eq!(
            speaker_strip(&t, 9),
            vec![
                Some(0),
                Some(1),
                Some(0),
                None,
                None,
                None,
                None,
                None,
                None
            ]
        );
    }

    #[test]
    fn strip_indexes_follow_the_speakers_order() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let t = transcript(&["spk1", "spk0", "spk2"]);
        let labels: Vec<String> = speakers(&m, &t).into_iter().map(|s| s.label).collect();
        let strip = speaker_strip(&t, 9);
        for (i, seg) in t.segments.iter().enumerate() {
            assert_eq!(labels[strip[i].unwrap() as usize], seg.speaker);
        }
    }

    #[test]
    fn strip_ties_go_to_the_earlier_speaker() {
        let t = transcript(&["spk0", "spk1"]);
        assert_eq!(speaker_strip(&t, 1), vec![Some(0)]);
    }

    #[test]
    fn strip_of_an_empty_transcript_is_silent() {
        let mut t = transcript(&["spk0"]);
        t.segments.clear();
        assert_eq!(speaker_strip(&t, 2), vec![None, None]);
    }

    #[test]
    fn strip_falls_back_to_the_last_segment_end() {
        let mut t = transcript(&["spk0", "spk1"]);
        t.audio.duration_s = 0.0;
        assert_eq!(speaker_strip(&t, 2), vec![Some(0), Some(1)]);
    }

    #[test]
    fn create_list_load_delete() {
        let (_d, lib) = lib();
        let a = lib
            .create("First", Source::Recorded, "wav", None, Status::Recording)
            .unwrap();
        let b = lib
            .create(
                "Second",
                Source::Imported,
                "m4a",
                Some("call.m4a".into()),
                Status::Queued,
            )
            .unwrap();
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
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Recording)
            .unwrap();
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
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        assert!(lib.load_transcript(&m.id).unwrap().is_none());
        let t = transcript(&["spk0", "spk1"]);
        lib.save_transcript(&m.id, &t).unwrap();
        assert_eq!(lib.load_transcript(&m.id).unwrap(), Some(t));
    }

    pub(crate) fn sample_notes() -> annotator_core::notes::Notes {
        use annotator_core::notes::{ActionItem, Notes, NotesLang};
        Notes {
            lang: NotesLang::Id,
            summary: "Ringkas.".into(),
            decisions: vec!["Mulai November".into()],
            action_items: vec![ActionItem {
                task: "Kirim deck".into(),
                owner: Some("Budi".into()),
                due: None,
            }],
            topics: vec![],
        }
    }

    #[test]
    fn notes_are_saved_loaded_and_edited() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        assert_eq!(lib.load_notes(&m.id).unwrap(), None);
        let stored = StoredNotes {
            notes: sample_notes(),
            model: "m".into(),
            created_at: 7,
            edited: false,
            outdated: false,
        };
        lib.save_notes(&m.id, &stored).unwrap();
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(stored.clone()));

        let mut changed = sample_notes();
        changed.summary = "Baru.".into();
        let edited = lib.edit_notes(&m.id, changed.clone()).unwrap();
        assert!(edited.edited);
        assert_eq!(edited.notes, changed);
        assert_eq!(edited.model, "m");
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(edited));
    }

    #[test]
    fn editing_missing_notes_fails() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        assert!(lib.edit_notes(&m.id, sample_notes()).is_err());
    }

    #[test]
    fn marking_notes_outdated_keeps_their_content() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.final_pass_ended(&m.id, PassEnd::Done { duration_s: 1.0 })
            .unwrap();
        assert_eq!(lib.load_notes(&m.id).unwrap(), None);

        let stored = StoredNotes {
            notes: sample_notes(),
            model: "m".into(),
            created_at: 7,
            edited: true,
            outdated: false,
        };
        lib.save_notes(&m.id, &stored).unwrap();
        lib.final_pass_ended(&m.id, PassEnd::Done { duration_s: 1.0 })
            .unwrap();
        let loaded = lib.load_notes(&m.id).unwrap().unwrap();
        assert!(loaded.outdated);
        assert_eq!(loaded.notes, stored.notes);
        assert!(loaded.edited);
    }

    #[test]
    fn notes_saved_without_the_outdated_flag_load_as_current() {
        let (dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let mut old = serde_json::to_value(StoredNotes {
            notes: sample_notes(),
            model: "m".into(),
            created_at: 7,
            edited: false,
            outdated: false,
        })
        .unwrap();
        old.as_object_mut().unwrap().remove("outdated");
        fs::write(
            dir.path().join("meetings").join(&m.id).join("notes.json"),
            old.to_string(),
        )
        .unwrap();
        assert!(!lib.load_notes(&m.id).unwrap().unwrap().outdated);
    }

    #[test]
    fn speakers_use_names_then_default_labels() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let m = lib.rename_speaker(&m.id, "spk1", "  Budi ").unwrap();
        let t = transcript(&["spk1", "spk0", "spk1"]);
        let speakers = speakers(&m, &t);
        assert_eq!(
            speakers,
            vec![
                Speaker {
                    label: "spk1".into(),
                    name: "Budi".into()
                },
                Speaker {
                    label: "spk0".into(),
                    name: "Speaker 1".into()
                },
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
        let rec = lib
            .create("R", Source::Recorded, "wav", None, Status::Recording)
            .unwrap();
        let bad = lib
            .create("B", Source::Recorded, "wav", None, Status::Recording)
            .unwrap();
        let job = lib
            .create("J", Source::Recorded, "wav", None, Status::Transcribing)
            .unwrap();
        let queued = lib
            .create("Q", Source::Imported, "mp3", None, Status::Queued)
            .unwrap();
        let done = lib
            .create("D", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let bad_path = lib.audio_path(&bad);
        lib.recover_after_crash(|p| {
            if p == bad_path {
                anyhow::bail!("no audio")
            } else {
                Ok(12.5)
            }
        })
        .unwrap();
        let rec = lib.load(&rec.id).unwrap();
        assert_eq!((rec.status, rec.duration_s), (Status::Recovered, 12.5));
        let bad = lib.load(&bad.id).unwrap();
        assert_eq!(bad.status, Status::Failed);
        assert!(bad.error.unwrap().contains("no audio"));
        for id in [&job.id, &queued.id] {
            let m = lib.load(id).unwrap();
            assert_eq!(
                (m.status, m.error.as_deref()),
                (Status::Failed, Some("Interrupted"))
            );
        }
        assert_eq!(lib.load(&done.id).unwrap().status, Status::Ready);
    }

    #[test]
    fn crash_recovery_keeps_an_existing_transcript_as_ready() {
        let (_d, lib) = lib();
        let job = lib
            .create("J", Source::Recorded, "wav", None, Status::Transcribing)
            .unwrap();
        lib.save_transcript(&job.id, &transcript(&["spk0"]))
            .unwrap();
        lib.recover_after_crash(|_| Ok(0.0)).unwrap();
        let m = lib.load(&job.id).unwrap();
        assert_eq!(m.status, Status::Ready);
        assert_eq!(
            m.error.as_deref(),
            Some("Interrupted; showing the previous transcript.")
        );
    }

    #[test]
    fn move_segment_and_edit_text_persist() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&m.id, &transcript(&["spk0", "spk1", "spk0"]))
            .unwrap();
        lib.edit_transcript(&m.id, |t| {
            move_segment(t, 1, Some("spk0"), &BTreeMap::new())
        })
        .unwrap();
        let t = lib
            .edit_transcript(&m.id, |t| set_text(t, 2, "  diperbaiki "))
            .unwrap();
        assert_eq!(lib.load_transcript(&m.id).unwrap().unwrap(), t);
        assert_eq!(t.segments[1].speaker, "spk0");
        assert_eq!(t.segments[2].text, "diperbaiki");
    }

    #[test]
    fn move_to_new_speaker_uses_next_free_label() {
        let mut t = transcript(&["spk0", "spk3", "Saya"]);
        move_segment(&mut t, 0, None, &BTreeMap::new()).unwrap();
        assert_eq!(t.segments[0].speaker, "spk4");
        assert!(move_segment(&mut t, 9, Some("spk0"), &BTreeMap::new()).is_err());
        assert!(set_text(&mut t, 9, "x").is_err());
    }

    #[test]
    fn typing_the_text_of_a_failed_clip_clears_its_marker() {
        let mut t = transcript(&["spk0"]);
        t.segments[0] = Segment::failed("spk0".into(), 0.0, 1.0);
        set_text(&mut t, 0, "diisi manual").unwrap();
        assert!(!t.segments[0].failed);
    }

    #[test]
    fn move_to_new_speaker_skips_labels_with_a_custom_name() {
        // spk3 has no segments left but still carries a custom name from an earlier move;
        // a new speaker must not reuse it even though it's higher than any current label.
        let mut t = transcript(&["spk0", "spk1"]);
        let mut names = BTreeMap::new();
        names.insert("spk3".to_string(), "Charlie".to_string());
        move_segment(&mut t, 0, None, &names).unwrap();
        assert_eq!(t.segments[0].speaker, "spk4");
    }

    #[test]
    fn edit_without_transcript_is_an_error() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Failed)
            .unwrap();
        assert!(lib.edit_transcript(&m.id, |t| set_text(t, 0, "x")).is_err());
    }

    #[test]
    fn concurrent_updates_do_not_lose_writes() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        std::thread::scope(|scope| {
            for t in 0..8 {
                let lib = &lib;
                let id = m.id.clone();
                scope.spawn(move || {
                    for i in 0..25 {
                        let label = format!("t{t}-{i}");
                        lib.update(&id, |m| {
                            m.speaker_names.insert(label.clone(), label.clone());
                        })
                        .unwrap();
                    }
                });
            }
        });
        let m = lib.load(&m.id).unwrap();
        assert_eq!(
            m.speaker_names.len(),
            200,
            "some concurrent updates were lost"
        );
    }

    #[test]
    fn load_rejects_audio_file_outside_the_meeting_folder() {
        let (_d, lib) = lib();
        std::fs::create_dir_all(lib.root().join("1")).unwrap();
        std::fs::write(
            lib.root().join("1").join("meta.json"),
            r#"{"version":1,"id":"1","title":"T","created_at":0,"duration_s":0.0,"source":"recorded","original_name":null,"audio_file":"../x.wav","status":"ready","error":null,"num_speakers":null,"speaker_names":{}}"#,
        )
        .unwrap();
        assert!(lib.load("1").is_err());
    }

    const OLD_META: &str = r#"{"version":1,"id":"1","title":"T","created_at":0,"duration_s":0.0,"source":"recorded","original_name":null,"audio_file":"audio.wav","status":"ready","error":null,"num_speakers":null,"speaker_names":{}}"#;

    #[test]
    fn playback_path_falls_back_to_audio_path_until_playback_wav_exists() {
        let (_d, lib) = lib();
        let in_person = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        assert_eq!(lib.playback_path(&in_person), lib.audio_path(&in_person));

        let online = lib
            .update(&in_person.id, |m| {
                m.system_audio_file = Some(SYSTEM_AUDIO.into())
            })
            .unwrap();
        assert_eq!(lib.playback_path(&online), lib.audio_path(&online));

        std::fs::write(lib.root().join(&online.id).join(PLAYBACK), b"").unwrap();
        assert_eq!(
            lib.playback_path(&online),
            lib.root().join(&online.id).join(PLAYBACK)
        );
    }

    #[test]
    fn meta_without_system_audio_file_loads() {
        let (_d, lib) = lib();
        std::fs::create_dir_all(lib.root().join("1")).unwrap();
        std::fs::write(lib.root().join("1").join("meta.json"), OLD_META).unwrap();
        let m = lib.load("1").unwrap();
        assert_eq!(m.system_audio_file, None);
        assert_eq!(lib.system_audio_path(&m), None);
    }

    #[test]
    fn load_rejects_system_audio_file_outside_the_meeting_folder() {
        let (_d, lib) = lib();
        std::fs::create_dir_all(lib.root().join("1")).unwrap();
        let meta = OLD_META.replace(
            r#""audio_file":"audio.wav","#,
            r#""audio_file":"audio.wav","system_audio_file":"../x.wav","#,
        );
        std::fs::write(lib.root().join("1").join("meta.json"), meta).unwrap();
        assert!(lib.load("1").is_err());
    }

    #[test]
    fn crash_recovery_repairs_both_tracks_and_drops_a_broken_system_track() {
        let (_d, lib) = lib();
        let online = |title: &str| {
            let m = lib
                .create(title, Source::Recorded, "wav", None, Status::Recording)
                .unwrap();
            lib.update(&m.id, |m| m.system_audio_file = Some(SYSTEM_AUDIO.into()))
                .unwrap()
        };
        let good = online("G");
        let broken = online("B");
        let empty = online("E");
        let silent = online("S");
        let write_wav = |path: &Path, sample: i16| {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: 16_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut w = hound::WavWriter::create(path, spec).unwrap();
            for _ in 0..1_600 {
                w.write_sample(sample).unwrap();
            }
            w.finalize().unwrap();
        };
        write_wav(&lib.system_audio_path(&good).unwrap(), 100);
        write_wav(&lib.system_audio_path(&silent).unwrap(), 0);
        assert_eq!(
            lib.system_audio_path(&good),
            Some(lib.root().join(&good.id).join("system.wav"))
        );
        let broken_system = lib.system_audio_path(&broken).unwrap();
        let empty_system = lib.system_audio_path(&empty).unwrap();
        let repaired = Mutex::new(Vec::new());
        lib.recover_after_crash(|p| {
            repaired.lock().unwrap().push(p.to_path_buf());
            if p == broken_system {
                anyhow::bail!("torn")
            }
            if p == empty_system {
                return Ok(0.0);
            }
            Ok(3.0)
        })
        .unwrap();
        let good = lib.load(&good.id).unwrap();
        assert_eq!((good.status, good.duration_s), (Status::Recovered, 3.0));
        assert_eq!(good.system_audio_file.as_deref(), Some(SYSTEM_AUDIO));
        // A broken system track loses only the remote side; the microphone is kept.
        let broken = lib.load(&broken.id).unwrap();
        assert_eq!(broken.status, Status::Recovered);
        assert_eq!(broken.system_audio_file, None);
        // A system track that repaired to zero samples (denied capture) is dropped too.
        let empty = lib.load(&empty.id).unwrap();
        assert_eq!(empty.status, Status::Recovered);
        assert_eq!(empty.system_audio_file, None);
        // So is one holding only exact zeros (capture switched off in System Settings).
        let silent = lib.load(&silent.id).unwrap();
        assert_eq!(silent.status, Status::Recovered);
        assert_eq!(silent.system_audio_file, None);
        assert_eq!(repaired.into_inner().unwrap().len(), 8);
    }

    #[test]
    fn deleting_audio_keeps_the_transcript_notes_and_metadata() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let m = lib
            .update(&m.id, |m| m.system_audio_file = Some(SYSTEM_AUDIO.into()))
            .unwrap();
        let folder = lib.root().join(&m.id);
        for name in ["audio.wav", "system.wav", "playback.wav"] {
            fs::write(folder.join(name), "pcm").unwrap();
        }
        let t = transcript(&["spk0"]);
        lib.save_transcript(&m.id, &t).unwrap();
        let notes = StoredNotes {
            notes: sample_notes(),
            model: "m".into(),
            created_at: 7,
            edited: false,
            outdated: false,
        };
        lib.save_notes(&m.id, &notes).unwrap();

        let before = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let after = lib.delete_audio(&m.id).unwrap();

        for name in ["audio.wav", "system.wav", "playback.wav"] {
            assert!(!folder.join(name).exists(), "{name}");
        }
        assert!(after.audio_deleted_at.is_some_and(|at| at >= before));
        assert_eq!(lib.load(&m.id).unwrap(), after);
        assert_eq!(
            Meta {
                audio_deleted_at: None,
                ..after
            },
            m
        );
        assert_eq!(lib.load_transcript(&m.id).unwrap(), Some(t));
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(notes));
    }

    #[test]
    fn deleting_audio_covers_imports_and_a_dropped_system_track() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Imported, "m4a", None, Status::Ready)
            .unwrap();
        let folder = lib.root().join(&m.id);
        // `system_audio_file` is unset, as after a recovery that gave up on the system track.
        for name in ["audio.m4a", "system.wav"] {
            fs::write(folder.join(name), "pcm").unwrap();
        }
        lib.delete_audio(&m.id).unwrap();
        for name in ["audio.m4a", "system.wav"] {
            assert!(!folder.join(name).exists(), "{name}");
        }
    }

    #[test]
    fn audio_is_not_deleted_while_recording_or_transcribing() {
        let (_d, lib) = lib();
        for status in [Status::Recording, Status::Queued, Status::Transcribing] {
            let m = lib
                .create("T", Source::Recorded, "wav", None, status)
                .unwrap();
            fs::write(lib.audio_path(&m), "pcm").unwrap();
            assert!(lib.delete_audio(&m.id).is_err(), "{status:?}");
            assert!(lib.audio_path(&m).exists(), "{status:?}");
            assert_eq!(lib.load(&m.id).unwrap(), m);
        }
    }

    #[test]
    fn deleting_audio_twice_keeps_the_first_date() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.delete_audio(&m.id).unwrap();
        let first = lib.update(&m.id, |m| m.audio_deleted_at = Some(5)).unwrap();
        assert_eq!(lib.delete_audio(&m.id).unwrap(), first);
    }

    #[test]
    fn metadata_saved_before_audio_deletion_existed_still_loads() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let old = format!(
            r#"{{"version":1,"id":"{}","title":"Old","created_at":1700000000,"duration_s":12.5,
            "source":"recorded","original_name":null,"audio_file":"audio.wav",
            "system_audio_file":null,"status":"ready","error":null,"num_speakers":2,
            "speaker_names":{{"spk0":"Budi"}}}}"#,
            m.id
        );
        fs::write(lib.root().join(&m.id).join(META), old).unwrap();
        let loaded = lib.load(&m.id).unwrap();
        assert_eq!(loaded.title, "Old");
        assert_eq!(loaded.audio_deleted_at, None);
    }

    #[test]
    fn a_recorded_meeting_holds_when_the_user_confirmed_participants_were_told() {
        let (_d, lib) = lib();
        let in_person = lib.create_recording("T", false, 1_800_000_000).unwrap();
        assert_eq!(in_person.consent_confirmed_at, Some(1_800_000_000));
        assert_eq!(in_person.system_audio_file, None);
        assert_eq!(in_person.status, Status::Recording);
        assert_eq!(lib.load(&in_person.id).unwrap(), in_person);

        let online = lib.create_recording("T", true, 1_800_000_001).unwrap();
        assert_eq!(online.consent_confirmed_at, Some(1_800_000_001));
        assert_eq!(online.system_audio_file.as_deref(), Some(SYSTEM_AUDIO));
        assert_eq!(lib.load(&online.id).unwrap(), online);
    }

    #[test]
    fn an_imported_meeting_has_no_confirmation_time() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Imported, "m4a", None, Status::Queued)
            .unwrap();
        assert_eq!(lib.load(&m.id).unwrap().consent_confirmed_at, None);
    }

    #[test]
    fn metadata_saved_before_the_recording_confirmation_existed_still_loads() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let old = format!(
            r#"{{"version":1,"id":"{}","title":"Old","created_at":1700000000,"duration_s":12.5,
            "source":"recorded","original_name":null,"audio_file":"audio.wav",
            "system_audio_file":null,"status":"ready","error":null,"num_speakers":2,
            "speaker_names":{{"spk0":"Budi"}},"audio_deleted_at":null}}"#,
            m.id
        );
        fs::write(lib.root().join(&m.id).join(META), old).unwrap();
        let loaded = lib.load(&m.id).unwrap();
        assert_eq!(loaded.title, "Old");
        assert_eq!(loaded.consent_confirmed_at, None);
    }

    #[test]
    fn a_recording_that_ended_is_saved_recovered_or_failed() {
        let (_d, lib) = lib();
        let new = || lib.create_recording("T", true, 0).unwrap();

        let saved = new();
        let m = lib
            .recording_ended(&saved.id, true, RecordingEnd::Saved { duration_s: 3.5 })
            .unwrap();
        assert_eq!((m.status, m.duration_s), (Status::Recording, 3.5));
        assert!(m.online());

        let recovered = new();
        let m = lib
            .recording_ended(
                &recovered.id,
                true,
                RecordingEnd::Recovered { duration_s: 2.0 },
            )
            .unwrap();
        assert_eq!((m.status, m.duration_s), (Status::Recovered, 2.0));

        let failed = new();
        let m = lib
            .recording_ended(&failed.id, true, RecordingEnd::Failed("disk full".into()))
            .unwrap();
        assert_eq!(
            (m.status, m.error.as_deref()),
            (Status::Failed, Some("disk full"))
        );
        assert_eq!(lib.load(&failed.id).unwrap(), m);
    }

    #[test]
    fn a_system_track_that_was_not_kept_is_dropped_however_the_recording_ended() {
        let (_d, lib) = lib();
        for end in [
            RecordingEnd::Saved { duration_s: 1.0 },
            RecordingEnd::Recovered { duration_s: 1.0 },
            RecordingEnd::Failed("x".into()),
        ] {
            let m = lib.create_recording("T", true, 0).unwrap();
            let m = lib.recording_ended(&m.id, false, end.clone()).unwrap();
            assert!(!m.online(), "{end:?}");
        }
    }

    #[test]
    fn queueing_a_final_pass_clears_the_last_error_and_sets_the_speaker_count() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Recovered)
            .unwrap();
        lib.final_pass_ended(&m.id, PassEnd::Failed("boom".into()))
            .unwrap();
        let queued = lib.queue_final_pass(&m.id, Some(3)).unwrap();
        assert_eq!(
            (queued.status, queued.error, queued.num_speakers),
            (Status::Queued, None, Some(3))
        );
        assert_eq!(
            lib.final_pass_started(&m.id).unwrap().status,
            Status::Transcribing
        );
    }

    #[test]
    fn a_final_pass_is_not_queued_once_the_audio_was_deleted() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let deleted = lib.delete_audio(&m.id).unwrap();
        assert!(!deleted.can_transcribe());
        let e = lib.queue_final_pass(&m.id, Some(2)).unwrap_err();
        assert!(e.to_string().contains("was deleted"), "{e}");
        assert_eq!(lib.load(&m.id).unwrap(), deleted);
    }

    #[test]
    fn a_final_pass_that_did_not_finish_keeps_an_earlier_transcript_ready() {
        let (_d, lib) = lib();
        let cases = [
            (
                PassEnd::Cancelled,
                (Status::Cancelled, None),
                "Transcription cancelled; showing the previous transcript.",
            ),
            (
                PassEnd::Failed("boom".into()),
                (Status::Failed, Some("boom")),
                "boom",
            ),
            (
                PassEnd::Interrupted,
                (Status::Failed, Some("Interrupted")),
                "Interrupted; showing the previous transcript.",
            ),
        ];
        for (end, without, with) in cases {
            let first = lib
                .create("T", Source::Recorded, "wav", None, Status::Transcribing)
                .unwrap();
            let m = lib.final_pass_ended(&first.id, end.clone()).unwrap();
            assert_eq!((m.status, m.error.as_deref()), without, "{end:?}");

            let rerun = lib
                .create("T", Source::Recorded, "wav", None, Status::Transcribing)
                .unwrap();
            lib.save_transcript(&rerun.id, &transcript(&["spk0"]))
                .unwrap();
            let m = lib.final_pass_ended(&rerun.id, end.clone()).unwrap();
            assert_eq!(
                (m.status, m.error.as_deref()),
                (Status::Ready, Some(with)),
                "{end:?}"
            );
            assert_eq!(lib.load(&rerun.id).unwrap(), m);
        }
    }

    #[test]
    fn a_finished_final_pass_is_ready_with_default_speaker_names_and_outdated_notes() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Transcribing)
            .unwrap();
        lib.save_transcript(&m.id, &transcript(&["spk0"])).unwrap();
        lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();
        lib.save_notes(
            &m.id,
            &StoredNotes {
                notes: sample_notes(),
                model: "m".into(),
                created_at: 7,
                edited: false,
                outdated: false,
            },
        )
        .unwrap();

        let done = lib
            .final_pass_ended(&m.id, PassEnd::Done { duration_s: 9.0 })
            .unwrap();
        assert_eq!(
            (done.status, done.duration_s, done.error),
            (Status::Ready, 9.0, None)
        );
        assert!(done.speaker_names.is_empty());
        assert!(lib.load_notes(&m.id).unwrap().unwrap().outdated);
    }

    #[test]
    fn refusing_to_delete_audio_says_what_to_do_first() {
        let (_d, lib) = lib();
        for (status, message) in [
            (Status::Recording, "Stop the recording first."),
            (Status::Queued, "Cancel the transcription first."),
            (Status::Transcribing, "Cancel the transcription first."),
        ] {
            let m = lib
                .create("T", Source::Recorded, "wav", None, status)
                .unwrap();
            let e = lib.delete_audio(&m.id).unwrap_err();
            assert_eq!(e.to_string(), message);
        }
    }

    #[test]
    fn a_meeting_sent_to_the_frontend_carries_answers_that_are_not_stored() {
        let (_d, lib) = lib();
        let m = lib.create_recording("T", true, 0).unwrap();
        let sent = serde_json::to_value(MeetingView::from(m.clone())).unwrap();
        assert_eq!(sent["id"], m.id);
        assert_eq!(sent["online"], true);
        assert_eq!(sent["can_transcribe"], true);

        let in_person = lib.create_recording("T", false, 0).unwrap();
        lib.recording_ended(
            &in_person.id,
            true,
            RecordingEnd::Recovered { duration_s: 1.0 },
        )
        .unwrap();
        let deleted = lib.delete_audio(&in_person.id).unwrap();
        let sent = serde_json::to_value(MeetingView::from(deleted)).unwrap();
        assert_eq!(sent["online"], false);
        assert_eq!(sent["can_transcribe"], false);

        let stored = fs::read_to_string(lib.root().join(&m.id).join(META)).unwrap();
        assert!(!stored.contains("online") && !stored.contains("can_transcribe"));
    }

    #[test]
    fn renaming_a_meeting_changes_only_the_title() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let renamed = lib.rename(&m.id, "Weekly").unwrap();
        assert_eq!(
            renamed,
            Meta {
                title: "Weekly".into(),
                ..m
            }
        );
    }

    #[test]
    fn audio_is_due_at_creation_plus_the_period_unless_kept_forever_or_already_deleted() {
        let (_d, lib) = lib();
        let m = aged(&lib, Status::Ready, 3, true);
        assert_eq!(
            audio_due_at(&m, Retention::Days7),
            Some(m.created_at + 7 * DAY)
        );
        assert_eq!(audio_due_at(&m, Retention::Never), None);
        let deleted = lib.delete_audio(&m.id).unwrap();
        assert_eq!(audio_due_at(&deleted, Retention::Days7), None);
    }
}
