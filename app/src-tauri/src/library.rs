use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use annotator_core::transcript::{FAILED_CLIP_TEXT, Segment, Transcript};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::recorder::has_sound;
use crate::settings::{Retention, Settings};

const META: &str = "meta.json";
const TRANSCRIPT: &str = "transcript.json";
const NOTES: &str = "notes.json";
const ANNOTATIONS: &str = "annotations.json";
pub const SYSTEM_AUDIO: &str = "system.wav";
pub const PLAYBACK: &str = "playback.wav";
const SECONDS_PER_DAY: u64 = 86_400;
pub const STRIP_BUCKETS: usize = 48;
pub const NO_IMPORTED_AUDIO: &str = "This meeting was imported without audio.";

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
    #[serde(default)]
    pub tags: Vec<String>,
    pub created_at: u64,
    pub duration_s: f64,
    pub source: Source,
    pub original_name: Option<String>,
    pub audio_file: String,
    #[serde(default)]
    pub system_audio_file: Option<String>,
    pub status: Status,
    pub error: Option<String>,
    pub num_speakers: Option<usize>,
    pub speaker_names: BTreeMap<String, String>,
    #[serde(default)]
    pub speaker_strip: Option<Vec<Option<u8>>>,
    /// When the audio files were removed (unix seconds); the transcript and notes stay.
    #[serde(default)]
    pub audio_deleted_at: Option<u64>,
    /// When the user confirmed the participants were told about the recording (unix seconds).
    /// Only recordings made while the app asked for that confirmation have it.
    #[serde(default)]
    pub consent_confirmed_at: Option<u64>,
}

impl Meta {
    pub fn online(&self) -> bool {
        self.system_audio_file.is_some()
    }

    pub fn can_transcribe(&self) -> bool {
        !self.audio_file.is_empty() && self.audio_deleted_at.is_none()
    }
}

pub fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut normalized = Vec::new();
    for tag in tags {
        let tag: String = tag
            .trim_start_matches(|ch: char| ch == '#' || ch.is_whitespace())
            .split_whitespace()
            .collect::<Vec<_>>()
            .join("-")
            .chars()
            .flat_map(char::to_lowercase)
            .take(32)
            .collect();
        if !tag.is_empty() && !normalized.contains(&tag) {
            normalized.push(tag);
            if normalized.len() == 12 {
                break;
            }
        }
    }
    normalized
}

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

#[derive(Debug, Clone, PartialEq)]
pub enum RecordingEnd {
    Saved { duration_s: f64 },
    Recovered { duration_s: f64 },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PassEnd {
    Done { duration_s: f64 },
    Cancelled,
    Failed(String),
    Interrupted,
}

pub fn audio_due_at(meta: &Meta, retention: Retention) -> Option<u64> {
    let days = retention.days()?;
    if !meta.can_transcribe() {
        return None;
    }
    meta.created_at
        .checked_add(days.saturating_mul(SECONDS_PER_DAY))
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StoredNotes {
    pub notes: annotator_core::notes::Notes,
    pub model: String,
    pub created_at: u64,
    pub edited: bool,
    /// The meeting was transcribed again after these notes were written.
    #[serde(default)]
    pub outdated: bool,
    #[serde(default)]
    pub redacted_items: usize,
    #[serde(default)]
    pub focus: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationTag {
    Key,
    Decision,
    Action,
    Question,
}

impl AnnotationTag {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Decision => "decision",
            Self::Action => "action",
            Self::Question => "question",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentBookmark {
    pub segment_index: usize,
    pub start: f64,
    pub tag: AnnotationTag,
    pub note: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveMarker {
    pub id: String,
    pub time: f64,
    pub tag: AnnotationTag,
    pub label: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct MeetingAnnotations {
    pub bookmarks: Vec<SegmentBookmark>,
    pub live_markers: Vec<LiveMarker>,
    pub completed_actions: Vec<String>,
    pub scratchpad: String,
}

impl MeetingAnnotations {
    pub fn mark_count(&self) -> usize {
        self.bookmarks.len() + self.live_markers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mark_count() == 0 && self.completed_actions.is_empty() && self.scratchpad.is_empty()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum FileStamp {
    Missing,
    Present {
        modified: SystemTime,
        len: u64,
        #[cfg(unix)]
        identity: (u64, u64, i64, i64),
    },
}

impl FileStamp {
    pub(crate) fn read(path: &Path) -> std::io::Result<Self> {
        let meta = match fs::metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::Missing),
            Err(e) => return Err(e),
        };
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self::Present {
            modified: meta.modified()?,
            len: meta.len(),
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MeetingFilesStamp {
    meta: FileStamp,
    transcript: FileStamp,
    notes: FileStamp,
    annotations: FileStamp,
}

struct CachedEntry<S, T> {
    stamp: S,
    value: T,
}

type CachedFile<T> = CachedEntry<FileStamp, T>;

fn read_cached_with<C, S: PartialEq, T: Clone>(
    cache: &Mutex<C>,
    map: impl Fn(&mut C) -> &mut HashMap<String, CachedEntry<S, T>>,
    id: &str,
    read_stamp: impl Fn() -> Option<S>,
    read: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let stamp = read_stamp();
    {
        let mut guard = crate::lock(cache);
        let entries = map(&mut guard);
        if let Some(cached) = entries.get(id) {
            if stamp.as_ref() == Some(&cached.stamp) {
                return Ok(cached.value.clone());
            }
            entries.remove(id);
        }
    }
    let value = read()?;
    if let Some(stamp) = stamp
        && read_stamp().as_ref() == Some(&stamp)
    {
        let mut guard = crate::lock(cache);
        map(&mut guard).insert(
            id.to_owned(),
            CachedEntry {
                stamp,
                value: value.clone(),
            },
        );
    }
    Ok(value)
}

fn read_cached<C, T: Clone>(
    cache: &Mutex<C>,
    map: impl Fn(&mut C) -> &mut HashMap<String, CachedFile<T>>,
    id: &str,
    path: &Path,
    read: impl FnOnce() -> Result<T>,
) -> Result<T> {
    read_cached_with(cache, map, id, || FileStamp::read(path).ok(), read)
}

#[derive(Default)]
struct LibraryCache {
    metadata: HashMap<String, CachedFile<Meta>>,
    annotation_counts: HashMap<String, CachedFile<Option<usize>>>,
    annotations: HashMap<String, CachedFile<Arc<MeetingAnnotations>>>,
    notes: HashMap<String, CachedFile<Option<Arc<StoredNotes>>>>,
    transcripts: HashMap<String, CachedFile<Option<Arc<Transcript>>>>,
    transcript_valid: HashMap<String, CachedFile<bool>>,
    search_docs: HashMap<String, CachedEntry<MeetingFilesStamp, Arc<crate::search::SearchDoc>>>,
    inbox_items:
        HashMap<String, CachedEntry<MeetingFilesStamp, Arc<Vec<crate::inbox::InboxActionItem>>>>,
}

impl LibraryCache {
    fn retain_ids(&mut self, ids: &HashSet<String>) {
        self.metadata.retain(|id, _| ids.contains(id));
        self.annotation_counts.retain(|id, _| ids.contains(id));
        self.annotations.retain(|id, _| ids.contains(id));
        self.notes.retain(|id, _| ids.contains(id));
        self.transcripts.retain(|id, _| ids.contains(id));
        self.transcript_valid.retain(|id, _| ids.contains(id));
        self.search_docs.retain(|id, _| ids.contains(id));
        self.inbox_items.retain(|id, _| ids.contains(id));
    }

    fn remove_all(&mut self, id: &str) {
        self.metadata.remove(id);
        self.annotation_counts.remove(id);
        self.annotations.remove(id);
        self.notes.remove(id);
        self.transcripts.remove(id);
        self.transcript_valid.remove(id);
        self.search_docs.remove(id);
        self.inbox_items.remove(id);
    }

    fn invalidate_meta(&mut self, id: &str) {
        self.metadata.remove(id);
        self.search_docs.remove(id);
        self.inbox_items.remove(id);
    }

    fn invalidate_transcript(&mut self, id: &str) {
        self.transcripts.remove(id);
        self.transcript_valid.remove(id);
        self.search_docs.remove(id);
        self.inbox_items.remove(id);
    }

    fn invalidate_notes(&mut self, id: &str) {
        self.notes.remove(id);
        self.search_docs.remove(id);
        self.inbox_items.remove(id);
    }

    fn invalidate_annotations(&mut self, id: &str) {
        self.annotations.remove(id);
        self.annotation_counts.remove(id);
        self.search_docs.remove(id);
        self.inbox_items.remove(id);
    }
}

pub(crate) struct TranscriptEdit {
    pub meta: Meta,
    pub transcript: Transcript,
    pub notes: Option<StoredNotes>,
    pub annotations: Option<MeetingAnnotations>,
}

#[derive(Clone)]
pub struct Library {
    root: PathBuf,
    lock: Arc<Mutex<()>>,
    cache: Arc<Mutex<LibraryCache>>,
}

impl Library {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            lock: Arc::new(Mutex::new(())),
            cache: Arc::default(),
        }
    }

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

    pub fn playback_path(&self, meta: &Meta) -> PathBuf {
        let playback = self.root.join(&meta.id).join(PLAYBACK);
        if meta.system_audio_file.is_some() && playback.exists() {
            playback
        } else {
            self.audio_path(meta)
        }
    }

    fn dir(&self, id: &str) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            bail!("invalid meeting id {id:?}");
        }
        Ok(self.root.join(id))
    }

    pub fn create(
        &self,
        title: &str,
        source: Source,
        audio_ext: &str,
        original_name: Option<String>,
        status: Status,
    ) -> Result<Meta> {
        self.create_with(
            title,
            source,
            Some(audio_ext),
            original_name,
            status,
            |_| Ok(()),
        )
    }

    pub fn import_audio(
        &self,
        title: &str,
        audio_ext: &str,
        original_name: Option<String>,
        copy: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Meta> {
        self.create_with(
            title,
            Source::Imported,
            Some(audio_ext),
            original_name,
            Status::Queued,
            |meta| copy(&self.audio_path(meta)),
        )
    }

    pub fn import_transcript(
        &self,
        title: &str,
        original_name: Option<String>,
        transcript: &Transcript,
        speaker_names: BTreeMap<String, String>,
    ) -> Result<Meta> {
        self.create_with(
            title,
            Source::Imported,
            None,
            original_name,
            Status::Ready,
            |meta| {
                meta.duration_s = transcript.audio.duration_s;
                meta.speaker_names = speaker_names;
                meta.speaker_strip = Some(speaker_strip(transcript, STRIP_BUCKETS));
                write_atomic(
                    &self.dir(&meta.id)?.join(TRANSCRIPT),
                    &serde_json::to_vec(transcript)?,
                )
            },
        )
    }

    pub fn create_recording(
        &self,
        title: &str,
        online: bool,
        consent_confirmed: bool,
    ) -> Result<Meta> {
        self.create_with(
            title,
            Source::Recorded,
            Some("wav"),
            None,
            Status::Recording,
            |m| {
                if online {
                    m.system_audio_file = Some(SYSTEM_AUDIO.into());
                }
                m.consent_confirmed_at = consent_confirmed.then_some(m.created_at);
                Ok(())
            },
        )
    }

    fn create_with(
        &self,
        title: &str,
        source: Source,
        audio_ext: Option<&str>,
        original_name: Option<String>,
        status: Status,
        prepare: impl FnOnce(&mut Meta) -> Result<()>,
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
            tags: Vec::new(),
            created_at: now.as_secs(),
            duration_s: 0.0,
            source,
            original_name,
            audio_file: audio_ext.map_or_else(String::new, |ext| format!("audio.{ext}")),
            system_audio_file: None,
            status,
            error: None,
            num_speakers: None,
            speaker_names: BTreeMap::new(),
            speaker_strip: None,
            audio_deleted_at: None,
            consent_confirmed_at: None,
        };
        if let Err(error) = prepare(&mut meta).and_then(|()| self.save(&meta)) {
            let _ = fs::remove_dir_all(self.root.join(&meta.id));
            return Err(error);
        }
        Ok(meta)
    }

    pub fn list(&self) -> Result<Vec<Meta>> {
        let ids: HashSet<String> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        crate::lock(&self.cache).retain_ids(&ids);
        let mut out: Vec<Meta> = ids.iter().filter_map(|id| self.load(id).ok()).collect();
        out.sort_by_key(|m| std::cmp::Reverse(m.id.parse::<u64>().unwrap_or(0)));
        Ok(out)
    }

    pub fn load(&self, id: &str) -> Result<Meta> {
        let path = self.dir(id)?.join(META);
        read_cached(&self.cache, |c| &mut c.metadata, id, &path, || {
            Self::read_meta(id, &path)
        })
    }

    fn meeting_files_stamp(&self, id: &str) -> Option<MeetingFilesStamp> {
        let dir = self.dir(id).ok()?;
        Some(MeetingFilesStamp {
            meta: FileStamp::read(&dir.join(META)).ok()?,
            transcript: FileStamp::read(&dir.join(TRANSCRIPT)).ok()?,
            notes: FileStamp::read(&dir.join(NOTES)).ok()?,
            annotations: FileStamp::read(&dir.join(ANNOTATIONS)).ok()?,
        })
    }

    pub(crate) fn cached_search_doc(
        &self,
        id: &str,
        build: impl FnOnce() -> Result<Arc<crate::search::SearchDoc>>,
    ) -> Result<Arc<crate::search::SearchDoc>> {
        read_cached_with(
            &self.cache,
            |c| &mut c.search_docs,
            id,
            || self.meeting_files_stamp(id),
            build,
        )
    }

    pub(crate) fn cached_inbox_items(
        &self,
        id: &str,
        build: impl FnOnce() -> Result<Arc<Vec<crate::inbox::InboxActionItem>>>,
    ) -> Result<Arc<Vec<crate::inbox::InboxActionItem>>> {
        read_cached_with(
            &self.cache,
            |c| &mut c.inbox_items,
            id,
            || self.meeting_files_stamp(id),
            build,
        )
    }

    fn read_meta(id: &str, path: &Path) -> Result<Meta> {
        let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let meta: Meta =
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        ensure!(meta.id == id, "meeting id does not match its directory");
        let names = Some(&meta.audio_file)
            .filter(|name| !name.is_empty())
            .into_iter()
            .chain(&meta.system_audio_file);
        for name in names {
            if Path::new(name).file_name() != Some(OsStr::new(name)) {
                bail!("invalid audio file {name:?} in {}", path.display());
            }
        }
        Ok(meta)
    }

    pub fn save(&self, meta: &Meta) -> Result<()> {
        let _guard = crate::lock(&self.lock);
        self.save_locked(meta)
    }

    fn save_locked(&self, meta: &Meta) -> Result<()> {
        write_atomic(
            &self.dir(&meta.id)?.join(META),
            serde_json::to_string_pretty(meta)?.as_bytes(),
        )?;
        crate::lock(&self.cache).invalidate_meta(&meta.id);
        Ok(())
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Meta)) -> Result<Meta> {
        let _guard = crate::lock(&self.lock);
        let mut meta = self.load(id)?;
        f(&mut meta);
        self.save_locked(&meta)?;
        Ok(meta)
    }

    pub fn rename(&self, id: &str, title: &str) -> Result<Meta> {
        self.update(id, |m| m.title = title.to_string())
    }

    pub fn set_tags(&self, id: &str, tags: &[String]) -> Result<Meta> {
        self.update(id, |meta| meta.tags = normalize_tags(tags))
    }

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

    pub fn queue_final_pass(&self, id: &str, num_speakers: Option<usize>) -> Result<Meta> {
        let _guard = crate::lock(&self.lock);
        let mut meta = self.load(id)?;
        ensure!(!meta.audio_file.is_empty(), NO_IMPORTED_AUDIO);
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

    pub fn final_pass_ended(&self, id: &str, end: PassEnd) -> Result<Meta> {
        let _guard = crate::lock(&self.lock);
        let mut meta = self.load(id)?;
        let has_transcript = self.has_transcript(id);
        let (status, error) = match end {
            PassEnd::Done { duration_s } => {
                if self.mark_notes_outdated_locked(id).is_err() {
                    crate::log::warn(&format!("meeting {id}: failed to mark notes outdated"));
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
        if status == Status::Ready
            && meta.speaker_strip.is_none()
            && let Ok(Some(transcript)) = self.load_transcript(id)
        {
            meta.speaker_strip = Some(speaker_strip(&transcript, STRIP_BUCKETS));
        }
        self.save_locked(&meta)?;
        Ok(meta)
    }

    pub fn has_transcript(&self, id: &str) -> bool {
        self.dir(id).is_ok_and(|d| d.join(TRANSCRIPT).exists())
    }

    pub fn load_transcript(&self, id: &str) -> Result<Option<Transcript>> {
        Ok(self.load_transcript_cached(id)?.map(|t| (*t).clone()))
    }

    pub(crate) fn load_transcript_cached(&self, id: &str) -> Result<Option<Arc<Transcript>>> {
        let path = self.dir(id)?.join(TRANSCRIPT);
        read_cached(&self.cache, |c| &mut c.transcripts, id, &path, || {
            let text = match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
            };
            let transcript: Transcript =
                serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
            Ok(Some(Arc::new(transcript)))
        })
    }

    pub(crate) fn has_valid_transcript(&self, id: &str) -> bool {
        let Ok(dir) = self.dir(id) else {
            return false;
        };
        let path = dir.join(TRANSCRIPT);
        let stamp = FileStamp::read(&path).ok();
        if matches!(stamp, Some(FileStamp::Missing)) {
            crate::lock(&self.cache).transcript_valid.insert(
                id.to_owned(),
                CachedEntry {
                    stamp: FileStamp::Missing,
                    value: false,
                },
            );
            return false;
        }
        {
            let mut cache = crate::lock(&self.cache);
            if let Some(cached) = cache.transcript_valid.get(id) {
                if stamp.as_ref() == Some(&cached.stamp) {
                    return cached.value;
                }
                cache.transcript_valid.remove(id);
            }
            if let Some(cached) = cache.transcripts.get(id)
                && stamp.as_ref() == Some(&cached.stamp)
            {
                let valid = cached.value.is_some();
                if let Some(s) = stamp {
                    cache.transcript_valid.insert(
                        id.to_owned(),
                        CachedEntry {
                            stamp: s,
                            value: valid,
                        },
                    );
                }
                return valid;
            }
        }
        let valid = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Transcript>(&text).ok())
            .is_some();
        if let Some(stamp) = stamp
            && FileStamp::read(&path).is_ok_and(|current| current == stamp)
        {
            crate::lock(&self.cache).transcript_valid.insert(
                id.to_owned(),
                CachedEntry {
                    stamp,
                    value: valid,
                },
            );
        }
        valid
    }

    pub fn save_transcript(&self, id: &str, t: &Transcript) -> Result<()> {
        let _guard = crate::lock(&self.lock);
        self.save_transcript_locked(id, t)
    }

    pub(crate) fn save_final_transcript(&self, id: &str, t: &Transcript) -> Result<()> {
        let _guard = crate::lock(&self.lock);
        let mut meta = self.load(id)?;
        let bytes = serde_json::to_vec(t)?;
        let staged = stage_atomic(&self.dir(id)?.join(TRANSCRIPT), &bytes)?;
        self.mark_notes_outdated_locked(id)?;
        meta.speaker_strip = None;
        meta.speaker_names.clear();
        self.save_locked(&meta)?;
        staged.commit()?;
        crate::lock(&self.cache).invalidate_transcript(id);
        self.cache_strip(&mut meta, &speaker_strip(t, STRIP_BUCKETS));
        Ok(())
    }

    fn save_transcript_locked(&self, id: &str, t: &Transcript) -> Result<()> {
        let mut meta = self.load(id)?;
        self.save_transcript_for_meta(&mut meta, t)
    }

    fn save_transcript_for_meta(&self, meta: &mut Meta, t: &Transcript) -> Result<()> {
        let strip = speaker_strip(t, STRIP_BUCKETS);
        let changed = meta.speaker_strip.as_ref() != Some(&strip);
        if changed && meta.speaker_strip.take().is_some() {
            self.save_locked(meta)?;
        }
        let bytes = serde_json::to_vec(t)?;
        write_atomic(&self.dir(&meta.id)?.join(TRANSCRIPT), &bytes)?;
        crate::lock(&self.cache).invalidate_transcript(&meta.id);
        if changed {
            self.cache_strip(meta, &strip);
        }
        Ok(())
    }

    pub fn backfill_speaker_strip(&self, id: &str) -> Result<Option<Vec<Option<u8>>>> {
        let _guard = crate::lock(&self.lock);
        let mut meta = self.load(id)?;
        if meta.status != Status::Ready {
            return Ok(None);
        }
        if meta.speaker_strip.is_some() {
            return Ok(meta.speaker_strip);
        }
        let Some(transcript) = self.load_transcript_cached(id)? else {
            return Ok(None);
        };
        let strip = speaker_strip(&transcript, STRIP_BUCKETS);
        self.cache_strip(&mut meta, &strip);
        Ok(Some(strip))
    }

    fn cache_strip(&self, meta: &mut Meta, strip: &[Option<u8>]) {
        meta.speaker_strip = Some(strip.to_vec());
        if self.save_locked(meta).is_err() {
            meta.speaker_strip = None;
            crate::log::warn(&format!(
                "meeting {}: failed to cache speaker strip",
                meta.id
            ));
        }
    }

    pub fn load_notes(&self, id: &str) -> Result<Option<StoredNotes>> {
        Ok(self.load_notes_cached(id)?.map(|n| (*n).clone()))
    }

    pub(crate) fn load_notes_cached(&self, id: &str) -> Result<Option<Arc<StoredNotes>>> {
        let path = self.dir(id)?.join(NOTES);
        read_cached(&self.cache, |c| &mut c.notes, id, &path, || {
            let text = match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
            };
            let notes: StoredNotes =
                serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
            Ok(Some(Arc::new(notes)))
        })
    }

    pub fn save_notes(&self, id: &str, notes: &StoredNotes) -> Result<()> {
        let _guard = crate::lock(&self.lock);
        self.save_notes_locked(id, notes)
    }

    fn save_notes_locked(&self, id: &str, notes: &StoredNotes) -> Result<()> {
        let json = serde_json::to_string_pretty(notes)?;
        write_atomic(&self.dir(id)?.join(NOTES), json.as_bytes())?;
        crate::lock(&self.cache).invalidate_notes(id);
        Ok(())
    }

    pub fn edit_notes(&self, id: &str, notes: annotator_core::notes::Notes) -> Result<StoredNotes> {
        let _guard = crate::lock(&self.lock);
        let stored = match self.load_notes(id)? {
            Some(stored) => StoredNotes {
                notes,
                edited: true,
                ..stored
            },
            None => {
                anyhow::ensure!(
                    self.has_transcript(id),
                    "this meeting has no transcript yet"
                );
                StoredNotes {
                    notes,
                    model: String::new(),
                    created_at: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
                    edited: true,
                    outdated: false,
                    redacted_items: 0,
                    focus: None,
                }
            }
        };
        self.save_notes_locked(id, &stored)?;
        Ok(stored)
    }

    fn mark_notes_outdated_locked(&self, id: &str) -> Result<Option<StoredNotes>> {
        let Some(mut stored) = self.load_notes(id)? else {
            return Ok(None);
        };
        stored.outdated = true;
        for sources in &mut stored.notes.decision_sources {
            sources.clear();
        }
        for item in &mut stored.notes.action_items {
            item.sources.clear();
        }
        for topic in &mut stored.notes.topics {
            topic.sources.clear();
        }
        self.save_notes_locked(id, &stored)?;
        Ok(Some(stored))
    }

    pub(crate) fn annotation_mark_count(&self, id: &str) -> Result<Option<usize>> {
        let path = self.dir(id)?.join(ANNOTATIONS);
        read_cached(
            &self.cache,
            |c| &mut c.annotation_counts,
            id,
            &path,
            || {
                let annotations = self.load_annotations_cached(id)?;
                Ok((!annotations.is_empty()).then(|| annotations.mark_count()))
            },
        )
    }

    pub fn load_annotations(&self, id: &str) -> Result<MeetingAnnotations> {
        Ok((*self.load_annotations_cached(id)?).clone())
    }

    pub(crate) fn load_annotations_cached(&self, id: &str) -> Result<Arc<MeetingAnnotations>> {
        let path = self.dir(id)?.join(ANNOTATIONS);
        read_cached(&self.cache, |c| &mut c.annotations, id, &path, || {
            let text = match fs::read_to_string(&path) {
                Ok(text) => text,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(Arc::new(MeetingAnnotations::default()));
                }
                Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
            };
            let annotations: MeetingAnnotations =
                serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
            Ok(Arc::new(annotations))
        })
    }

    pub fn save_annotations(
        &self,
        id: &str,
        annotations: &MeetingAnnotations,
    ) -> Result<MeetingAnnotations> {
        let _guard = crate::lock(&self.lock);
        self.load(id)?;
        let mut to_save = annotations.clone();
        if self.dir(id)?.join(ANNOTATIONS).exists()
            && let Ok(existing) = self.load_annotations(id)
        {
            to_save.completed_actions = existing.completed_actions;
        }
        self.save_annotations_locked(id, &to_save)?;
        Ok(to_save)
    }

    pub fn toggle_meeting_action(
        &self,
        id: &str,
        action_key: String,
    ) -> Result<MeetingAnnotations> {
        let _guard = crate::lock(&self.lock);
        self.load(id)?;
        let mut annotations = self.load_annotations(id)?;
        if annotations.completed_actions.contains(&action_key) {
            annotations
                .completed_actions
                .retain(|key| key != &action_key);
        } else {
            annotations.completed_actions.push(action_key);
        }
        self.save_annotations_locked(id, &annotations)?;
        Ok(annotations)
    }

    fn save_annotations_locked(&self, id: &str, annotations: &MeetingAnnotations) -> Result<()> {
        let json = serde_json::to_string_pretty(annotations)?;
        write_atomic(&self.dir(id)?.join(ANNOTATIONS), json.as_bytes())?;
        crate::lock(&self.cache).invalidate_annotations(id);
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        let _guard = crate::lock(&self.lock);
        fs::remove_dir_all(self.dir(id)?)?;
        crate::lock(&self.cache).remove_all(id);
        Ok(())
    }

    pub(crate) fn discard_empty_recording(&self, id: &str) -> Result<bool> {
        let _guard = crate::lock(&self.lock);
        let empty = self.load(id)?.tags.is_empty()
            && self
                .load_annotations_cached(id)
                .is_ok_and(|data| data.is_empty());
        if empty {
            fs::remove_dir_all(self.dir(id)?)?;
            crate::lock(&self.cache).remove_all(id);
        }
        Ok(empty)
    }

    pub fn delete_audio(&self, id: &str) -> Result<Meta> {
        let _guard = crate::lock(&self.lock);
        let mut meta = self.load(id)?;
        ensure!(!meta.audio_file.is_empty(), NO_IMPORTED_AUDIO);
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

    pub fn audio_due(&self, retention: Retention, now: u64) -> Vec<Meta> {
        if retention.days().is_none() {
            return Vec::new();
        }
        let mut due = self.list().unwrap_or_default();
        due.retain(|m| {
            audio_due_at(m, retention).is_some_and(|at| now >= at)
                && !audio_in_use(m.status)
                && self.has_valid_transcript(&m.id)
        });
        due
    }

    #[cfg(test)]
    pub fn delete_due_audio(&self, settings: &Settings, now: u64) -> Vec<Meta> {
        self.delete_due_audio_with(settings, now, |id| self.delete_audio(id))
    }

    pub(crate) fn delete_due_audio_with(
        &self,
        settings: &Settings,
        now: u64,
        delete: impl Fn(&str) -> Result<Meta>,
    ) -> Vec<Meta> {
        if !settings.retention_notice_answered {
            return Vec::new();
        }
        self.audio_due(settings.retention, now)
            .iter()
            .filter_map(|m| match delete(&m.id) {
                Ok(meta) => Some(meta),
                Err(_) => {
                    crate::log::warn(&format!("deleting the audio of meeting {} failed", m.id));
                    None
                }
            })
            .collect()
    }

    pub fn audio_due_counts(&self, now: u64) -> BTreeMap<Retention, usize> {
        let mut counts = BTreeMap::from([
            (Retention::Days7, 0),
            (Retention::Days30, 0),
            (Retention::Days90, 0),
            (Retention::Never, 0),
        ]);
        for meta in self.list().unwrap_or_default() {
            if audio_in_use(meta.status) || !self.has_valid_transcript(&meta.id) {
                continue;
            }
            for (retention, count) in &mut counts {
                if audio_due_at(&meta, *retention).is_some_and(|at| now >= at) {
                    *count += 1;
                }
            }
        }
        counts
    }

    #[cfg(test)]
    pub fn answer_retention_notice(
        &self,
        settings_path: &Path,
        retention: Retention,
        now: u64,
    ) -> Result<(Settings, Vec<Meta>)> {
        let settings = Settings::update(settings_path, |settings| {
            settings.retention = retention;
            settings.retention_notice_answered = true;
        })?;
        let deleted = self.delete_due_audio(&settings, now);
        Ok((settings, deleted))
    }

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

    pub fn recover_after_crash(&self, repair_wav: impl Fn(&Path) -> Result<f64>) -> Result<()> {
        for meta in self.list()? {
            let result = match meta.status {
                Status::Recording => {
                    let repaired = repair_wav(&self.audio_path(&meta));
                    let (system_kept, system_duration) = match self.system_audio_path(&meta) {
                        None => (true, 0.0),
                        Some(p) => match repair_wav(&p) {
                            Ok(d) if d > 0.0 && has_sound(&p) => (true, d),
                            _ => (false, 0.0),
                        },
                    };
                    let end = match repaired {
                        Ok(mic_duration) => RecordingEnd::Recovered {
                            duration_s: if system_kept {
                                mic_duration.max(system_duration)
                            } else {
                                mic_duration
                            },
                        },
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
            if result.is_err() {
                crate::log::warn(&format!(
                    "crash recovery failed to update meeting {}",
                    meta.id
                ));
            }
        }
        Ok(())
    }

    pub fn move_transcript_segment(
        &self,
        id: &str,
        index: usize,
        label: Option<&str>,
    ) -> Result<()> {
        self.move_transcript_segment_detail(id, index, label)?;
        Ok(())
    }

    pub(crate) fn move_transcript_segment_detail(
        &self,
        id: &str,
        index: usize,
        label: Option<&str>,
    ) -> Result<TranscriptEdit> {
        self.edit_transcript_with(id, |meta, transcript| {
            move_segment(transcript, index, label, &meta.speaker_names)
        })
    }

    pub fn edit_transcript(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Transcript) -> Result<()>,
    ) -> Result<Transcript> {
        Ok(self.edit_transcript_detail(id, edit)?.transcript)
    }

    pub(crate) fn edit_transcript_detail(
        &self,
        id: &str,
        edit: impl FnOnce(&mut Transcript) -> Result<()>,
    ) -> Result<TranscriptEdit> {
        self.edit_transcript_with(id, |_, transcript| edit(transcript))
    }

    fn edit_transcript_with(
        &self,
        id: &str,
        edit: impl FnOnce(&Meta, &mut Transcript) -> Result<()>,
    ) -> Result<TranscriptEdit> {
        let _guard = crate::lock(&self.lock);
        let mut meta = self.load(id)?;
        let mut t = self
            .load_transcript(id)?
            .context("this meeting has no transcript yet")?;
        edit(&meta, &mut t)?;
        let notes = self.mark_notes_outdated_locked(id)?;
        self.save_transcript_for_meta(&mut meta, &t)?;
        Ok(TranscriptEdit {
            meta,
            transcript: t,
            notes,
            annotations: None,
        })
    }

    pub fn split_segment(&self, id: &str, index: usize, split_at_chars: usize) -> Result<()> {
        self.split_segment_detail(id, index, split_at_chars)?;
        Ok(())
    }

    pub(crate) fn split_segment_detail(
        &self,
        id: &str,
        index: usize,
        split_at_chars: usize,
    ) -> Result<TranscriptEdit> {
        self.restructure_transcript(id, SegmentIndexEdit::Split(index), |segments| {
            let segment = segments.get_mut(index).context("Segment not found.")?;
            let (byte, _) = segment
                .text
                .char_indices()
                .nth(split_at_chars)
                .context("Place the cursor inside the segment text.")?;
            let (left, right) = segment.text.split_at(byte);
            let (left, right) = (left.trim(), right.trim());
            ensure!(
                !left.is_empty() && !right.is_empty(),
                "Both segments need text."
            );
            let left_len = left.chars().count();
            let ratio = left_len as f64 / (left_len + right.chars().count()) as f64;
            let end = segment.end.max(segment.start);
            let boundary = segment.start + (end - segment.start) * ratio;
            let next = Segment {
                speaker: segment.speaker.clone(),
                start: boundary,
                end,
                text: right.to_owned(),
                failed: segment.failed,
            };
            segment.text = left.to_owned();
            segment.end = boundary;
            segments.insert(index + 1, next);
            Ok(())
        })
    }

    pub fn merge_segment(&self, id: &str, index: usize) -> Result<()> {
        self.merge_segment_detail(id, index)?;
        Ok(())
    }

    pub(crate) fn merge_segment_detail(&self, id: &str, index: usize) -> Result<TranscriptEdit> {
        self.restructure_transcript(id, SegmentIndexEdit::Merge(index), |segments| {
            ensure!(
                index < segments.len().saturating_sub(1),
                "There is no next segment to merge."
            );
            let next = segments.remove(index + 1);
            let segment = &mut segments[index];
            segment.end = segment.end.max(next.end);
            segment.text = match (segment.failed, next.failed) {
                (true, true) => FAILED_CLIP_TEXT.into(),
                (true, false) => next.text.trim().into(),
                (false, true) => segment.text.trim().into(),
                (false, false) => [segment.text.trim(), next.text.trim()]
                    .into_iter()
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            segment.failed &= next.failed;
            Ok(())
        })
    }

    fn restructure_transcript(
        &self,
        id: &str,
        indices: SegmentIndexEdit,
        edit: impl FnOnce(&mut Vec<Segment>) -> Result<()>,
    ) -> Result<TranscriptEdit> {
        let _guard = crate::lock(&self.lock);
        let mut transcript = self
            .load_transcript(id)?
            .context("This meeting has no transcript yet.")?;
        edit(&mut transcript.segments)?;
        let mut annotations = self.load_annotations(id)?;
        let before = annotations.bookmarks.clone();
        indices.remap_bookmarks(&mut annotations.bookmarks, &transcript.segments);
        let dir = self.dir(id)?;
        let annotations_write = (before != annotations.bookmarks)
            .then(|| {
                stage_atomic(
                    &dir.join(ANNOTATIONS),
                    &serde_json::to_vec_pretty(&annotations)?,
                )
            })
            .transpose()?;
        let notes_write = self.stage_outdated_notes(id, Some(indices))?;
        let mut meta = self.load(id)?;
        self.save_transcript_for_meta(&mut meta, &transcript)?;
        if let Some(write) = annotations_write {
            write.commit()?;
            crate::lock(&self.cache).invalidate_annotations(id);
        }
        let notes = if let Some((write, stored)) = notes_write {
            write.commit()?;
            crate::lock(&self.cache).invalidate_notes(id);
            Some(stored)
        } else {
            None
        };
        Ok(TranscriptEdit {
            meta,
            transcript,
            notes,
            annotations: Some(annotations),
        })
    }

    pub(crate) fn save_retried_segment(
        &self,
        id: &str,
        original: &Transcript,
        index: usize,
        text: &str,
    ) -> Result<()> {
        let _guard = crate::lock(&self.lock);
        let mut meta = self.load(id)?;
        ensure!(!meta.audio_file.is_empty(), NO_IMPORTED_AUDIO);
        ensure!(meta.can_transcribe(), "The meeting audio was deleted.");
        ensure!(!audio_in_use(meta.status), "The meeting audio is in use.");
        let mut transcript = self
            .load_transcript(id)?
            .context("This meeting has no transcript yet.")?;
        ensure!(
            &transcript == original,
            "The transcript changed. Retry the clip again."
        );
        set_text(&mut transcript, index, text)?;
        let notes_write = self.stage_outdated_notes(id, None)?;
        self.save_transcript_for_meta(&mut meta, &transcript)?;
        if let Some((write, _)) = notes_write {
            write.commit()?;
            crate::lock(&self.cache).invalidate_notes(id);
        }
        Ok(())
    }

    fn stage_outdated_notes(
        &self,
        id: &str,
        edit: Option<SegmentIndexEdit>,
    ) -> Result<Option<(AtomicWrite, StoredNotes)>> {
        let Some(mut stored) = self.load_notes(id)? else {
            return Ok(None);
        };
        stored.outdated = true;
        if let Some(edit) = edit {
            let notes = &mut stored.notes;
            for citations in notes
                .decision_sources
                .iter_mut()
                .chain(notes.action_items.iter_mut().map(|item| &mut item.sources))
                .chain(notes.topics.iter_mut().map(|topic| &mut topic.sources))
            {
                for index in citations.iter_mut() {
                    *index = edit.remap(*index);
                }
                if matches!(edit, SegmentIndexEdit::Merge(_)) {
                    citations.sort_unstable();
                    citations.dedup();
                }
            }
        }
        let write = stage_atomic(
            &self.dir(id)?.join(NOTES),
            &serde_json::to_vec_pretty(&stored)?,
        )?;
        Ok(Some((write, stored)))
    }
}

#[derive(Clone, Copy)]
enum SegmentIndexEdit {
    Split(usize),
    Merge(usize),
}

impl SegmentIndexEdit {
    fn remap(self, index: usize) -> usize {
        match self {
            Self::Split(at) if index > at => index.saturating_add(1),
            Self::Merge(at) if index > at => index - 1,
            _ => index,
        }
    }

    fn remap_bookmarks(self, bookmarks: &mut Vec<SegmentBookmark>, segments: &[Segment]) {
        if let Self::Merge(at) = self
            && let Some(next) = bookmarks.iter().position(|b| b.segment_index == at + 1)
            && let Some(first) = bookmarks.iter().position(|b| b.segment_index == at)
        {
            let note = bookmarks[next].note.trim();
            let kept = bookmarks[first].note.trim();
            if !note.is_empty() && kept != note {
                bookmarks[first].note = if kept.is_empty() {
                    note.to_owned()
                } else {
                    format!("{kept}\n{note}")
                };
            }
            bookmarks.remove(next);
        }
        for bookmark in bookmarks {
            let index = bookmark.segment_index;
            bookmark.segment_index = self.remap(index);
            if let Self::Merge(at) = self
                && index == at + 1
            {
                bookmark.start = segments[at].start;
            }
        }
    }
}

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

pub fn speakers(meta: &Meta, t: &Transcript) -> Vec<Speaker> {
    let mut seen = HashSet::new();
    t.segments
        .iter()
        .filter(|segment| seen.insert(&segment.speaker))
        .map(|segment| Speaker {
            label: segment.speaker.clone(),
            name: display_name(meta, &segment.speaker),
        })
        .collect()
}

pub fn speaker_strip(t: &Transcript, buckets: usize) -> Vec<Option<u8>> {
    if buckets == 0 {
        return Vec::new();
    }
    let duration = if t.audio.duration_s > 0.0 {
        t.audio.duration_s
    } else {
        t.segments.iter().map(|s| s.end).fold(0.0, f64::max)
    };
    if duration <= 0.0 {
        return vec![None; buckets];
    }
    let width = duration / buckets as f64;
    let last_hi = buckets as f64 * width;
    let mut order = HashMap::new();
    let mut talk = Vec::new();
    for seg in &t.segments {
        let speaker = match order.get(seg.speaker.as_str()) {
            Some(&index) => index,
            None => {
                let index = order.len();
                order.insert(seg.speaker.as_str(), index);
                talk.resize((index + 1) * buckets, 0.0);
                index
            }
        };
        if seg.end.partial_cmp(&seg.start) != Some(std::cmp::Ordering::Greater)
            || seg.end <= 0.0
            || seg.start >= last_hi
        {
            continue;
        }
        let first = ((seg.start.max(0.0) / width).floor() as usize)
            .saturating_sub(1)
            .min(buckets - 1);
        let last = ((seg.end.min(last_hi) / width).floor() as usize)
            .saturating_add(1)
            .min(buckets - 1);
        let row = &mut talk[speaker * buckets..(speaker + 1) * buckets];
        for (b, slot) in row.iter_mut().enumerate().take(last + 1).skip(first) {
            let (lo, hi) = (b as f64 * width, (b + 1) as f64 * width);
            let overlap = seg.end.min(hi) - seg.start.max(lo);
            if overlap > 0.0 {
                *slot += overlap;
            }
        }
    }
    let speakers = order.len();
    (0..buckets)
        .map(|b| {
            (0..speakers)
                .filter_map(|i| {
                    let talk_s = talk[i * buckets + b];
                    (talk_s > 0.0).then_some((i, talk_s))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
                .map(|(i, _)| u8::try_from(i).unwrap_or(u8::MAX))
        })
        .collect()
}

pub fn named(meta: &Meta, mut t: Transcript) -> Transcript {
    for seg in &mut t.segments {
        seg.speaker = display_name(meta, &seg.speaker);
    }
    t
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    stage_atomic(path, bytes)?.commit()
}

pub(crate) fn write_atomic_private(path: &Path, bytes: &[u8]) -> Result<()> {
    stage_atomic_with_mode(path, bytes, true)?.commit()
}

pub(crate) struct AtomicWrite {
    temp: PathBuf,
    target: PathBuf,
}

impl AtomicWrite {
    pub(crate) fn create(path: &Path) -> Result<(Self, File)> {
        Self::create_with_mode(path, false)
    }

    fn create_with_mode(path: &Path, private: bool) -> Result<(Self, File)> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = path.file_name().context("missing output filename")?;
        loop {
            let mut temp_name = name.to_os_string();
            let next = NEXT.fetch_add(1, Ordering::Relaxed);
            temp_name.push(format!(".{}.{next}.tmp", std::process::id()));
            let temp = path.with_file_name(temp_name);
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            if private {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            #[cfg(not(unix))]
            let _ = private;
            match options.open(&temp) {
                Ok(file) => {
                    #[cfg(unix)]
                    if private {
                        use std::os::unix::fs::PermissionsExt;
                        file.set_permissions(fs::Permissions::from_mode(0o600))?;
                    }
                    return Ok((
                        Self {
                            temp,
                            target: path.to_owned(),
                        },
                        file,
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub(crate) fn commit(self) -> Result<()> {
        fs::rename(&self.temp, &self.target)?;
        Ok(())
    }
}

impl Drop for AtomicWrite {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.temp);
    }
}

#[cfg(test)]
thread_local! {
    static FAIL_STAGE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn stage_atomic(path: &Path, bytes: &[u8]) -> Result<AtomicWrite> {
    stage_atomic_with_mode(path, bytes, false)
}

fn stage_atomic_with_mode(path: &Path, bytes: &[u8], private: bool) -> Result<AtomicWrite> {
    #[cfg(test)]
    if FAIL_STAGE.with(|fail| fail.borrow().as_deref() == Some(path)) {
        bail!("write failed for {}", path.display());
    }
    let (write, mut file) = AtomicWrite::create_with_mode(path, private)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(write)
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

    #[test]
    fn annotations_round_trip_in_the_meeting_folder_and_replace_the_previous_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let meta = lib.create_recording("Planning", false, true).unwrap();
        let path = dir.path().join(&meta.id).join(ANNOTATIONS);
        assert_eq!(
            lib.load_annotations(&meta.id).unwrap(),
            MeetingAnnotations::default()
        );
        assert!(!path.exists());

        let mut annotations = MeetingAnnotations {
            bookmarks: vec![SegmentBookmark {
                segment_index: 2,
                start: 14.5,
                tag: AnnotationTag::Decision,
                note: "Confirm Friday".into(),
                created_at: 100,
            }],
            live_markers: vec![LiveMarker {
                id: "mark".into(),
                time: 6.0,
                tag: AnnotationTag::Question,
                label: "Which pilot teams?".into(),
                created_at: 99,
            }],
            completed_actions: vec!["task".into()],
            scratchpad: "Agenda\n[00:06] Check the invite flow".into(),
        };
        assert_eq!(
            lib.save_annotations(&meta.id, &annotations).unwrap(),
            annotations
        );
        let mut previous = File::open(&path).unwrap();
        let reopened = Library::new(dir.path());
        assert_eq!(reopened.load_annotations(&meta.id).unwrap(), annotations);

        let first = annotations.clone();
        annotations.scratchpad.clear();
        lib.save_annotations(&meta.id, &annotations).unwrap();
        assert_eq!(
            serde_json::from_reader::<_, MeetingAnnotations>(&mut previous).unwrap(),
            first
        );
        assert_eq!(reopened.load_annotations(&meta.id).unwrap(), annotations);
        assert!(!path.with_extension("json.tmp").exists());

        lib.delete(&meta.id).unwrap();
        assert!(!path.exists());
        assert!(lib.save_annotations(&meta.id, &annotations).is_err());
        assert!(lib.save_annotations("../other", &annotations).is_err());
    }

    #[test]
    fn partial_annotations_default_missing_fields_and_unreadable_annotations_report_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let meta = lib.create_recording("Planning", false, true).unwrap();
        let path = dir.path().join(&meta.id).join(ANNOTATIONS);
        fs::write(
            &path,
            r#"{"scratchpad":"[00:03] Hello","futureField":true}"#,
        )
        .unwrap();
        assert_eq!(
            lib.load_annotations(&meta.id).unwrap(),
            MeetingAnnotations {
                scratchpad: "[00:03] Hello".into(),
                ..Default::default()
            }
        );

        fs::write(&path, "{").unwrap();
        assert!(
            lib.load_annotations(&meta.id)
                .unwrap_err()
                .to_string()
                .contains("parse")
        );
    }

    fn lib() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        (dir, lib)
    }

    const DAY: u64 = 86_400;
    const NOW: u64 = 1_800_000_000;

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
            ..Settings::default()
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
            ..Settings::default()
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
        let preferences = Settings {
            asr_lang: "en".into(),
            mic_device: Some("Microphone".into()),
            ..Settings::default()
        };
        preferences.clone().save_preferences(&path).unwrap();
        let (settings, deleted) = lib
            .answer_retention_notice(&path, Retention::Days7, NOW)
            .unwrap();
        assert_eq!(
            settings,
            Settings {
                retention: Retention::Days7,
                retention_notice_answered: true,
                ..preferences
            }
        );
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
    fn unchanged_files_reuse_cached_values() {
        let (dir, _) = lib();
        let path = dir.path().join("cached.json");
        fs::write(&path, "value").unwrap();
        let cache: Mutex<HashMap<String, CachedFile<i32>>> = Mutex::new(HashMap::new());
        assert_eq!(
            read_cached(&cache, |m| m, "1", &path, || {
                assert!(cache.try_lock().is_ok(), "cache mutex held during disk I/O");
                Ok(23)
            })
            .unwrap(),
            23
        );
        assert_eq!(
            read_cached(&cache, |m| m, "1", &path, || panic!(
                "unchanged file was read"
            ))
            .unwrap(),
            23
        );
        fs::write(&path, "longer value").unwrap();
        assert_eq!(
            read_cached(&cache, |m| m, "1", &path, || Ok(24)).unwrap(),
            24
        );
    }

    #[test]
    fn cached_lists_follow_library_mutations_and_disk_edits() {
        let (_dir, lib) = lib();
        let meta = lib
            .create("Draft", Source::Recorded, "wav", None, Status::Recording)
            .unwrap();
        let id = &meta.id;
        assert_eq!(lib.list().unwrap(), std::slice::from_ref(&meta));
        assert_eq!(lib.annotation_mark_count(id).unwrap(), None);

        lib.rename(id, "Planning").unwrap();
        lib.set_tags(id, &["work".into()]).unwrap();
        let ready = lib
            .recording_ended(id, false, RecordingEnd::Recovered { duration_s: 1.0 })
            .unwrap();
        assert_eq!(lib.list().unwrap(), std::slice::from_ref(&ready));
        assert_eq!(ready.title, "Planning");
        assert_eq!(ready.tags, ["work"]);
        assert_eq!(ready.status, Status::Recovered);

        let annotation = MeetingAnnotations {
            scratchpad: "Agenda".into(),
            ..MeetingAnnotations::default()
        };
        lib.save_annotations(id, &annotation).unwrap();
        assert_eq!(lib.annotation_mark_count(id).unwrap(), Some(0));

        let mut external = ready.clone();
        external.title = "External".into();
        let folder = lib.dir(id).unwrap();
        let external_meta = serde_json::to_vec_pretty(&external).unwrap();
        write_atomic(&folder.join(META), &external_meta).unwrap();
        assert_eq!(lib.list().unwrap(), [external]);
        fs::write(
            folder.join(ANNOTATIONS),
            r#"{"liveMarkers":[{"id":"1","time":0,"tag":"key","label":"","createdAt":0}]}"#,
        )
        .unwrap();
        assert_eq!(lib.annotation_mark_count(id).unwrap(), Some(1));
        fs::remove_file(folder.join(ANNOTATIONS)).unwrap();
        assert_eq!(lib.annotation_mark_count(id).unwrap(), None);

        lib.delete(id).unwrap();
        assert!(lib.list().unwrap().is_empty());
        let cache = crate::lock(&lib.cache);
        assert!(cache.metadata.is_empty() && cache.annotation_counts.is_empty());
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
        assert_eq!(ids, vec![b.id.clone(), a.id.clone()]);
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
    fn rejects_a_metadata_id_that_differs_from_its_folder() {
        let (_dir, lib) = lib();
        let mut meta = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let id = std::mem::replace(&mut meta.id, "../elsewhere".into());
        fs::write(
            lib.dir(&id).unwrap().join(META),
            serde_json::to_vec(&meta).unwrap(),
        )
        .unwrap();
        assert!(lib.load(&id).is_err());
        assert!(lib.list().unwrap().is_empty());
    }

    #[test]
    fn staged_writes_have_unique_names_and_clean_up_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("data.json");
        let first = stage_atomic(&target, b"first").unwrap();
        let second = stage_atomic(&target, b"second").unwrap();
        assert_ne!(first.temp, second.temp);
        drop(first);
        second.commit().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"second");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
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
        assert_eq!(
            fs::read_to_string(lib.root().join(&m.id).join("meta.json.tmp")).unwrap(),
            "{broken"
        );
        std::fs::create_dir(lib.root().join("not-a-meeting")).unwrap();
        assert_eq!(lib.list().unwrap().len(), 1);
    }

    #[test]
    fn normalizes_tags_and_limits_unicode_length_and_count() {
        let long = "Å".repeat(40);
        let tags = [
            " # Product\tSync ",
            "product-sync",
            " # # ",
            "###Équipe",
            &long,
        ]
        .into_iter()
        .map(str::to_owned)
        .chain((0..15).map(|index| format!("tag-{index}")))
        .collect::<Vec<_>>();
        let expected = ["product-sync".into(), "équipe".into(), "å".repeat(32)]
            .into_iter()
            .chain((0..9).map(|index| format!("tag-{index}")))
            .collect::<Vec<_>>();
        assert_eq!(normalize_tags(&tags), expected);
        assert_eq!(normalize_tags(&expected), expected);
    }

    #[test]
    fn tags_default_for_legacy_metadata_and_persist_across_updates() {
        let (_dir, library) = lib();
        let meeting = library.create_recording("Planning", false, true).unwrap();
        let path = library.root().join(&meeting.id).join(META);
        let mut legacy = serde_json::to_value(&meeting).unwrap();
        legacy.as_object_mut().unwrap().remove("tags");
        fs::write(&path, legacy.to_string()).unwrap();
        assert!(library.load(&meeting.id).unwrap().tags.is_empty());

        let previous = fs::File::open(&path).unwrap();
        let tagged = library.set_tags(&meeting.id, &["#Standup".into()]).unwrap();
        assert_eq!(tagged.tags, ["standup"]);
        let old: serde_json::Value = serde_json::from_reader(previous).unwrap();
        assert!(old.get("tags").is_none());
        let reopened = Library::new(library.root());
        assert_eq!(reopened.load(&meeting.id).unwrap(), tagged);
        assert_eq!(
            reopened.rename(&meeting.id, "Weekly").unwrap().tags,
            tagged.tags
        );
        library.set_tags(&meeting.id, &[]).unwrap();
        let untagged = reopened.load(&meeting.id).unwrap();
        assert!(untagged.tags.is_empty());
        assert_eq!(untagged.title, "Weekly");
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
        use annotator_core::notes::{ActionItem, NoteTemplate, Notes, NotesLang};
        Notes {
            lang: NotesLang::Id,
            template: NoteTemplate::General,
            summary: "Ringkas.".into(),
            decisions: vec!["Mulai November".into()],
            decision_sources: vec![vec![]],
            action_items: vec![ActionItem {
                task: "Kirim deck".into(),
                assignee: Some("Budi".into()),
                due: None,
                sources: Vec::new(),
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
            redacted_items: 0,
            focus: Some("Budget risks".into()),
        };
        lib.save_notes(&m.id, &stored).unwrap();
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(stored.clone()));

        let mut changed = sample_notes();
        changed.summary = "Baru.".into();
        let edited = lib.edit_notes(&m.id, changed.clone()).unwrap();
        assert!(edited.edited);
        assert_eq!(edited.notes, changed);
        assert_eq!(edited.model, "m");
        assert_eq!(edited.focus, stored.focus);
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(edited));
    }

    #[test]
    fn manual_notes_can_start_from_a_transcript_without_generated_notes() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        assert!(lib.edit_notes(&m.id, sample_notes()).is_err());
        lib.save_transcript(&m.id, &transcript(&["spk0"])).unwrap();
        let mut notes = sample_notes();
        notes.decision_sources[0] = vec![0];
        let stored = lib.edit_notes(&m.id, notes.clone()).unwrap();
        assert!(stored.edited);
        assert_eq!(stored.notes, notes);
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(stored));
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
            notes: annotator_core::notes::Notes {
                decision_sources: vec![vec![0]],
                ..sample_notes()
            },
            model: "m".into(),
            created_at: 7,
            edited: true,
            outdated: false,
            redacted_items: 0,
            focus: None,
        };
        lib.save_notes(&m.id, &stored).unwrap();
        lib.final_pass_ended(&m.id, PassEnd::Done { duration_s: 1.0 })
            .unwrap();
        let loaded = lib.load_notes(&m.id).unwrap().unwrap();
        assert!(loaded.outdated);
        assert_eq!(loaded.notes, sample_notes());
        assert!(loaded.edited);
    }

    #[test]
    fn older_notes_default_to_current_with_zero_redactions_and_no_focus() {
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
            redacted_items: 0,
            focus: None,
        })
        .unwrap();
        old.as_object_mut().unwrap().remove("outdated");
        old.as_object_mut().unwrap().remove("redacted_items");
        old.as_object_mut().unwrap().remove("focus");
        fs::write(
            dir.path().join("meetings").join(&m.id).join("notes.json"),
            old.to_string(),
        )
        .unwrap();
        let stored = lib.load_notes(&m.id).unwrap().unwrap();
        assert!(!stored.outdated);
        assert_eq!(stored.redacted_items, 0);
        assert_eq!(stored.focus, None);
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
        let named = named(&m, t.clone());
        assert_eq!(named.segments[0].speaker, "Budi");
        assert_eq!(named.segments[1].speaker, "Speaker 1");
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
        let original = transcript(&["spk0", "spk1", "spk0"]);
        lib.save_transcript(&m.id, &original).unwrap();
        let cached = lib.load(&m.id).unwrap().speaker_strip.unwrap();
        assert_eq!(cached, speaker_strip(&original, STRIP_BUCKETS));
        assert!(cached.contains(&Some(1)));
        lib.edit_transcript(&m.id, |t| {
            move_segment(t, 1, Some("spk0"), &BTreeMap::new())
        })
        .unwrap();
        let moved = lib.load(&m.id).unwrap().speaker_strip.unwrap();
        assert_ne!(moved, cached);
        assert!(!moved.contains(&Some(1)));
        let t = lib
            .edit_transcript(&m.id, |t| set_text(t, 2, "  diperbaiki "))
            .unwrap();
        assert_eq!(lib.load_transcript(&m.id).unwrap().unwrap(), t);
        assert_eq!(lib.load(&m.id).unwrap().speaker_strip, Some(moved));
        assert_eq!(t.segments[1].speaker, "spk0");
        assert_eq!(t.segments[2].text, "diperbaiki");
    }

    fn cited_notes(sources: Vec<usize>) -> annotator_core::notes::Notes {
        let mut notes = sample_notes();
        notes.decision_sources[0] = sources.clone();
        notes.action_items[0].sources = sources.clone();
        notes.topics.push(annotator_core::notes::Topic {
            title: "Topic".into(),
            points: vec![],
            sources,
        });
        notes
    }

    fn bookmark(t: &Transcript, index: usize, note: &str) -> SegmentBookmark {
        SegmentBookmark {
            segment_index: index,
            start: t.segments[index].start,
            tag: AnnotationTag::Decision,
            note: note.into(),
            created_at: 42,
        }
    }

    #[test]
    fn split_uses_unicode_characters_and_remaps_evidence() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let mut before = transcript(&["spk0", "spk1", "spk2"]);
        before.segments[1].text = "é🦀   京都語".into();
        before.segments[1].start = 3.0;
        before.segments[1].end = 8.0;
        lib.save_transcript(&m.id, &before).unwrap();
        let annotations = MeetingAnnotations {
            bookmarks: vec![bookmark(&before, 1, "keep"), bookmark(&before, 2, "shift")],
            scratchpad: "Keep me".into(),
            ..Default::default()
        };
        lib.save_annotations(&m.id, &annotations).unwrap();
        lib.edit_notes(&m.id, cited_notes(vec![0, 1, 2])).unwrap();

        lib.split_segment(&m.id, 1, 3).unwrap();
        let t = lib.load_transcript(&m.id).unwrap().unwrap();
        assert_eq!(t.segments.len(), 4);
        let (left, right) = (&t.segments[1], &t.segments[2]);
        assert_eq!((&*left.text, &*right.text), ("é🦀", "京都語"));
        assert_eq!(
            (left.start, left.end, right.start, right.end),
            (3.0, 5.0, 5.0, 8.0)
        );
        assert_eq!((&*left.speaker, &*right.speaker), ("spk1", "spk1"));
        assert!(!left.failed && !right.failed);
        assert_eq!(t.segments[3], before.segments[2]);
        let mut expected = annotations;
        expected.bookmarks[1].segment_index = 3;
        assert_eq!(lib.load_annotations(&m.id).unwrap(), expected);
        let notes = lib.load_notes(&m.id).unwrap().unwrap();
        assert!(notes.outdated);
        assert_eq!(notes.notes, cited_notes(vec![0, 1, 3]));
        assert_eq!(
            lib.load(&m.id).unwrap().speaker_strip,
            Some(speaker_strip(&t, STRIP_BUCKETS))
        );
    }

    #[test]
    fn split_rejects_empty_halves_and_guards_reversed_timestamps() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let mut before = transcript(&["spk0"]);
        before.segments[0] = Segment::failed("spk0".into(), 3.0, 1.0);
        before.segments[0].text = " [not transcribed] ".into();
        lib.save_transcript(&m.id, &before).unwrap();
        for (index, split_at) in [(0, 0), (0, 1), (0, 18), (0, usize::MAX), (1, 4)] {
            assert!(lib.split_segment(&m.id, index, split_at).is_err());
        }
        assert_eq!(lib.load_transcript(&m.id).unwrap(), Some(before));
        lib.split_segment(&m.id, 0, 5).unwrap();
        let after = lib.load_transcript(&m.id).unwrap().unwrap();
        assert!(
            after
                .segments
                .iter()
                .all(|s| s.start == 3.0 && s.end == 3.0 && s.failed)
        );
        assert!(lib.load_notes(&m.id).unwrap().is_none());
    }

    #[test]
    fn merge_combines_bookmarks_and_deduplicates_evidence() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let mut t = transcript(&["spk0", "spk1", "spk2", "spk3"]);
        t.segments[1].text = " Confirm ".into();
        t.segments[1].end = 8.0;
        t.segments[2].text = " Thursday ".into();
        t.segments[2].end = 6.0;
        lib.save_transcript(&m.id, &t).unwrap();
        let second = bookmark(&t, 2, "second");
        let first = bookmark(&t, 1, "first");
        let after = bookmark(&t, 3, "after");
        lib.save_annotations(
            &m.id,
            &MeetingAnnotations {
                bookmarks: vec![second, first.clone(), after.clone()],
                ..Default::default()
            },
        )
        .unwrap();
        lib.edit_notes(&m.id, cited_notes(vec![3, 2, 1, 0, 2]))
            .unwrap();

        lib.merge_segment(&m.id, 1).unwrap();
        let updated = lib.load_transcript(&m.id).unwrap().unwrap();
        assert_eq!(updated.segments.len(), 3);
        assert_eq!(
            updated.segments[1],
            Segment {
                text: "Confirm Thursday".into(),
                ..t.segments[1].clone()
            }
        );
        assert_eq!(updated.segments[2], t.segments[3]);
        assert_eq!(
            lib.load_annotations(&m.id).unwrap().bookmarks,
            [
                SegmentBookmark {
                    note: "first\nsecond".into(),
                    ..first
                },
                SegmentBookmark {
                    segment_index: 2,
                    ..after
                },
            ]
        );
        let notes = lib.load_notes(&m.id).unwrap().unwrap();
        assert!(notes.outdated);
        assert_eq!(notes.notes, cited_notes(vec![0, 1, 2]));
        assert_eq!(
            lib.load(&m.id).unwrap().speaker_strip,
            Some(speaker_strip(&updated, STRIP_BUCKETS))
        );
        assert!(lib.merge_segment(&m.id, 2).is_err());
        assert!(lib.merge_segment(&m.id, usize::MAX).is_err());
    }

    #[test]
    fn merge_moves_a_later_bookmark_and_handles_failed_clips() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        for (left_failed, right_failed, expected) in [
            (false, true, "left"),
            (true, false, "right"),
            (true, true, FAILED_CLIP_TEXT),
        ] {
            let mut t = transcript(&["spk0", "spk1"]);
            t.segments[0].failed = left_failed;
            t.segments[0].text = " left ".into();
            t.segments[1].failed = right_failed;
            t.segments[1].text = " right ".into();
            lib.save_transcript(&m.id, &t).unwrap();
            let second = bookmark(&t, 1, "Second only");
            lib.save_annotations(
                &m.id,
                &MeetingAnnotations {
                    bookmarks: vec![second.clone()],
                    ..Default::default()
                },
            )
            .unwrap();
            lib.merge_segment(&m.id, 0).unwrap();
            assert_eq!(
                lib.load_annotations(&m.id).unwrap().bookmarks,
                [SegmentBookmark {
                    segment_index: 0,
                    start: t.segments[0].start,
                    ..second
                }]
            );
            let result = lib.load_transcript(&m.id).unwrap().unwrap();
            assert_eq!(
                result.segments[0],
                Segment {
                    end: t.segments[1].end,
                    text: expected.into(),
                    failed: left_failed && right_failed,
                    ..t.segments[0].clone()
                }
            );
        }
    }

    #[test]
    fn split_leaves_transcript_and_bookmarks_intact_if_notes_cannot_be_staged() {
        let (_dir, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let mut t = transcript(&["spk0", "spk1"]);
        t.segments[0].text = "first second".into();
        lib.save_transcript(&m.id, &t).unwrap();
        let annotations = MeetingAnnotations {
            bookmarks: vec![bookmark(&t, 1, "keep")],
            ..Default::default()
        };
        lib.save_annotations(&m.id, &annotations).unwrap();
        let notes = lib.edit_notes(&m.id, cited_notes(vec![1])).unwrap();
        FAIL_STAGE.with(|fail| fail.replace(Some(lib.dir(&m.id).unwrap().join(NOTES))));

        assert!(lib.split_segment(&m.id, 0, 5).is_err());
        assert_eq!(lib.load_transcript(&m.id).unwrap(), Some(t));
        assert_eq!(lib.load_annotations(&m.id).unwrap(), annotations);
        assert_eq!(lib.load_notes(&m.id).unwrap(), Some(notes));
    }

    #[test]
    fn failed_transcript_replacement_leaves_no_stale_strip() {
        let (_d, lib) = lib();
        let meta = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let before = transcript(&["spk0", "spk1"]);
        lib.save_transcript(&meta.id, &before).unwrap();
        FAIL_STAGE.with(|fail| fail.replace(Some(lib.dir(&meta.id).unwrap().join(TRANSCRIPT))));

        let replacement = transcript(&["spk0", "spk0"]);
        assert!(lib.save_transcript(&meta.id, &replacement).is_err());
        assert_eq!(lib.load_transcript(&meta.id).unwrap(), Some(before.clone()));
        assert_eq!(lib.load(&meta.id).unwrap().speaker_strip, None);
        assert_eq!(
            lib.backfill_speaker_strip(&meta.id).unwrap(),
            Some(speaker_strip(&before, STRIP_BUCKETS))
        );
    }

    #[test]
    fn cancelling_a_final_pass_recovers_the_strip_for_a_legacy_transcript() {
        let (_d, lib) = lib();
        let meta = lib
            .create("T", Source::Recorded, "wav", None, Status::Transcribing)
            .unwrap();
        let transcript = transcript(&["spk0", "spk1"]);
        let path = lib.root().join(&meta.id).join(TRANSCRIPT);
        fs::write(path, transcript.to_json()).unwrap();

        let updated = lib.final_pass_ended(&meta.id, PassEnd::Cancelled).unwrap();
        assert_eq!(updated.status, Status::Ready);
        assert_eq!(
            updated.speaker_strip,
            Some(speaker_strip(&transcript, STRIP_BUCKETS))
        );
        assert_eq!(lib.load(&meta.id).unwrap(), updated);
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
        let broken = lib.load(&broken.id).unwrap();
        assert_eq!(broken.status, Status::Recovered);
        assert_eq!(broken.system_audio_file, None);
        let empty = lib.load(&empty.id).unwrap();
        assert_eq!(empty.status, Status::Recovered);
        assert_eq!(empty.system_audio_file, None);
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
        let m = lib.load(&m.id).unwrap();
        let notes = StoredNotes {
            notes: sample_notes(),
            model: "m".into(),
            created_at: 7,
            edited: false,
            outdated: false,
            redacted_items: 0,
            focus: None,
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
    fn a_meeting_about_to_be_recorded_has_a_system_track_only_when_online() {
        let (_d, lib) = lib();
        let in_person = lib.create_recording("T", false, false).unwrap();
        assert_eq!(in_person.consent_confirmed_at, None);
        assert_eq!(in_person.system_audio_file, None);
        assert_eq!(in_person.status, Status::Recording);
        assert_eq!(lib.load(&in_person.id).unwrap(), in_person);

        let online = lib.create_recording("T", true, false).unwrap();
        assert_eq!(online.system_audio_file.as_deref(), Some(SYSTEM_AUDIO));
        assert_eq!(lib.load(&online.id).unwrap(), online);
    }

    #[test]
    fn confirmed_recordings_store_the_consent_timestamp() {
        let (_dir, lib) = lib();
        for online in [false, true] {
            let m = lib.create_recording("T", online, true).unwrap();
            let persisted = lib.load(&m.id).unwrap();
            assert_eq!(persisted.consent_confirmed_at, Some(m.created_at));
            assert!(m.created_at > 0);
        }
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
        let new = || lib.create_recording("T", true, false).unwrap();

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
            let m = lib.create_recording("T", true, false).unwrap();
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
                redacted_items: 0,
                focus: None,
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
        let m = lib.create_recording("T", true, false).unwrap();
        let sent = serde_json::to_value(MeetingView::from(m.clone())).unwrap();
        assert_eq!(sent["id"], m.id);
        assert_eq!(sent["online"], true);
        assert_eq!(sent["can_transcribe"], true);

        let in_person = lib.create_recording("T", false, false).unwrap();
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

        let mut max_time = m.clone();
        max_time.created_at = u64::MAX;
        assert_eq!(audio_due_at(&max_time, Retention::Days7), None);
    }

    #[test]
    fn audio_due_counts_ignores_unreadable_transcripts() {
        let (_d, lib) = lib();
        let unreadable = aged(&lib, Status::Ready, 40, true);
        fs::write(lib.root().join(&unreadable.id).join(TRANSCRIPT), "{").unwrap();
        let counts = lib.audio_due_counts(NOW);
        assert!(counts.values().all(|&count| count == 0));
    }

    #[test]
    fn save_annotations_preserves_toggled_actions_after_initial_file_exists() {
        let (_d, lib) = lib();
        let m = lib
            .create("T", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let initial = MeetingAnnotations {
            completed_actions: vec!["legacy".into()],
            scratchpad: "Initial".into(),
            ..Default::default()
        };
        assert_eq!(lib.save_annotations(&m.id, &initial).unwrap(), initial);
        lib.toggle_meeting_action(&m.id, "toggled".into()).unwrap();

        let stale = MeetingAnnotations {
            completed_actions: vec![],
            scratchpad: "Updated scratchpad".into(),
            ..Default::default()
        };
        let saved = lib.save_annotations(&m.id, &stale).unwrap();
        assert_eq!(saved.scratchpad, "Updated scratchpad");
        assert_eq!(saved.completed_actions, ["legacy", "toggled"]);
        assert_eq!(lib.load_annotations(&m.id).unwrap(), saved);
    }

    #[test]
    fn library_mutations_invalidate_cache_entries() {
        let (_d, lib) = lib();
        let m = lib.create_recording("One", false, true).unwrap();
        let _ = lib.load(&m.id).unwrap();
        let _ = lib.annotation_mark_count(&m.id).unwrap();
        assert!(crate::lock(&lib.cache).metadata.contains_key(&m.id));
        assert!(
            crate::lock(&lib.cache)
                .annotation_counts
                .contains_key(&m.id)
        );

        lib.rename(&m.id, "Two").unwrap();
        assert!(!crate::lock(&lib.cache).metadata.contains_key(&m.id));
        assert_eq!(lib.load(&m.id).unwrap().title, "Two");

        lib.save_annotations(
            &m.id,
            &MeetingAnnotations {
                scratchpad: "Note".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            !crate::lock(&lib.cache)
                .annotation_counts
                .contains_key(&m.id)
        );
        assert_eq!(lib.annotation_mark_count(&m.id).unwrap(), Some(0));

        lib.delete(&m.id).unwrap();
        assert!(!crate::lock(&lib.cache).metadata.contains_key(&m.id));
        assert!(
            !crate::lock(&lib.cache)
                .annotation_counts
                .contains_key(&m.id)
        );

        let empty = lib.create_recording("Empty", false, true).unwrap();
        let _ = lib.load(&empty.id).unwrap();
        let _ = lib.annotation_mark_count(&empty.id).unwrap();
        assert!(lib.discard_empty_recording(&empty.id).unwrap());
        assert!(!crate::lock(&lib.cache).metadata.contains_key(&empty.id));
        assert!(
            !crate::lock(&lib.cache)
                .annotation_counts
                .contains_key(&empty.id)
        );
    }

    #[test]
    fn crash_recovery_uses_max_of_mic_and_kept_system_duration() {
        let (_d, lib) = lib();
        let m = lib.create_recording("Online", true, true).unwrap();
        let mic = lib.audio_path(&m);
        let sys = lib.system_audio_path(&m).unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        for path in [&mic, &sys] {
            let mut w = hound::WavWriter::create(path, spec).unwrap();
            w.write_sample(100i16).unwrap();
            w.finalize().unwrap();
        }
        lib.recover_after_crash(|path| Ok(if path == sys { 9.5 } else { 3.0 }))
            .unwrap();
        let recovered = lib.load(&m.id).unwrap();
        assert_eq!(recovered.status, Status::Recovered);
        assert_eq!(recovered.duration_s, 9.5);
    }

    #[test]
    fn transcripts_are_persisted_as_compact_valid_json() {
        let (_d, lib) = lib();
        let t = transcript(&["spk0", "spk1"]);

        let saved = lib
            .create("Saved", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&saved.id, &t).unwrap();
        let raw = fs::read_to_string(lib.root().join(&saved.id).join(TRANSCRIPT)).unwrap();
        assert!(!raw.contains('\n'));
        assert_eq!(serde_json::from_str::<Transcript>(&raw).unwrap(), t);

        let final_pass = lib
            .create("Final", Source::Recorded, "wav", None, Status::Transcribing)
            .unwrap();
        lib.save_final_transcript(&final_pass.id, &t).unwrap();
        let raw = fs::read_to_string(lib.root().join(&final_pass.id).join(TRANSCRIPT)).unwrap();
        assert!(!raw.contains('\n'));
        assert_eq!(serde_json::from_str::<Transcript>(&raw).unwrap(), t);

        let imported = lib
            .import_transcript("Imported", None, &t, BTreeMap::new())
            .unwrap();
        let raw = fs::read_to_string(lib.root().join(&imported.id).join(TRANSCRIPT)).unwrap();
        assert!(!raw.contains('\n'));
        assert_eq!(serde_json::from_str::<Transcript>(&raw).unwrap(), t);
    }

    #[test]
    fn retention_validity_cache_hits_and_invalidates_on_disk_changes_and_deletion() {
        let (_d, lib) = lib();
        let due = aged(&lib, Status::Ready, 40, true);
        let missing = aged(&lib, Status::Ready, 40, false);

        assert_eq!(
            due_ids(&lib, Retention::Days30),
            std::slice::from_ref(&due.id)
        );
        assert_eq!(lib.audio_due_counts(NOW)[&Retention::Days30], 1);
        {
            let cache = crate::lock(&lib.cache);
            assert!(cache.transcript_valid[&due.id].value);
            assert!(!cache.transcript_valid[&missing.id].value);
        }

        let due_transcript = lib.root().join(&due.id).join(TRANSCRIPT);
        write_atomic(&due_transcript, b"{").unwrap();
        assert!(due_ids(&lib, Retention::Days30).is_empty());
        assert_eq!(lib.audio_due_counts(NOW)[&Retention::Days30], 0);
        assert!(!crate::lock(&lib.cache).transcript_valid[&due.id].value);

        let repaired = serde_json::to_vec(&transcript(&["spk0"])).unwrap();
        write_atomic(&due_transcript, &repaired).unwrap();
        assert_eq!(
            due_ids(&lib, Retention::Days30),
            std::slice::from_ref(&due.id)
        );
        assert!(crate::lock(&lib.cache).transcript_valid[&due.id].value);

        fs::remove_file(&due_transcript).unwrap();
        assert!(due_ids(&lib, Retention::Days30).is_empty());
        assert!(!crate::lock(&lib.cache).transcript_valid[&due.id].value);

        let missing_transcript = lib.root().join(&missing.id).join(TRANSCRIPT);
        write_atomic(&missing_transcript, &repaired).unwrap();
        assert_eq!(
            due_ids(&lib, Retention::Days30),
            std::slice::from_ref(&missing.id)
        );

        lib.delete(&missing.id).unwrap();
        assert!(due_ids(&lib, Retention::Days30).is_empty());
        assert!(!crate::lock(&lib.cache).transcript_valid.contains_key(&missing.id));
    }

    #[test]
    fn single_pass_speaker_strip_matches_reference_bucket_semantics() {
        fn reference_strip(t: &Transcript, buckets: usize) -> Vec<Option<u8>> {
            let duration = if t.audio.duration_s > 0.0 {
                t.audio.duration_s
            } else {
                t.segments.iter().map(|s| s.end).fold(0.0, f64::max)
            };
            if duration <= 0.0 {
                return vec![None; buckets];
            }
            let mut order = HashMap::new();
            let segments: Vec<_> = t
                .segments
                .iter()
                .map(|segment| {
                    let next = order.len();
                    let index = *order.entry(segment.speaker.as_str()).or_insert(next);
                    (segment, index)
                })
                .collect();
            let width = duration / buckets as f64;
            (0..buckets)
                .map(|b| {
                    let (lo, hi) = (b as f64 * width, (b + 1) as f64 * width);
                    let mut talk = vec![0.0_f64; order.len()];
                    for (seg, index) in &segments {
                        let overlap = seg.end.min(hi) - seg.start.max(lo);
                        if overlap > 0.0 {
                            talk[*index] += overlap;
                        }
                    }
                    talk.iter()
                        .enumerate()
                        .filter(|(_, talk_s)| **talk_s > 0.0)
                        .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(&a.0)))
                        .map(|(i, _)| u8::try_from(i).unwrap_or(u8::MAX))
                })
                .collect()
        }

        let mut t = transcript(&[]);
        t.audio.duration_s = 100.0;
        t.segments = vec![
            Segment {
                speaker: "spk_silent".into(),
                start: 5.0,
                end: 5.0,
                text: String::new(),
                failed: false,
            },
            Segment {
                speaker: "spk_b".into(),
                start: -2.0,
                end: 3.5,
                text: "a".into(),
                failed: false,
            },
            Segment {
                speaker: "spk_a".into(),
                start: 1.0,
                end: 4.5,
                text: "b".into(),
                failed: false,
            },
            Segment {
                speaker: "spk_c".into(),
                start: 25.0,
                end: 50.0,
                text: "c".into(),
                failed: false,
            },
            Segment {
                speaker: "spk_b".into(),
                start: 49.5,
                end: 50.5,
                text: "d".into(),
                failed: false,
            },
            Segment {
                speaker: "spk_a".into(),
                start: 98.0,
                end: 105.0,
                text: "e".into(),
                failed: false,
            },
            Segment {
                speaker: "spk_reversed".into(),
                start: 80.0,
                end: 70.0,
                text: "f".into(),
                failed: false,
            },
        ];

        for buckets in [0, 1, 3, 17, STRIP_BUCKETS, 96] {
            assert_eq!(
                speaker_strip(&t, buckets),
                reference_strip(&t, buckets),
                "buckets={buckets}"
            );
        }
    }
}
