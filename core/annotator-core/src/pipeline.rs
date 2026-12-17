use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use crate::aec::EchoCancel;
use crate::asr::{AsrEngine, AsrOptions};
use crate::audio;
use crate::diarize::{Diarizer, Turn};
use crate::dual;
use crate::filters::clean_transcription;
use crate::transcript::{
    AudioInfo, EngineInfo, FAILED_CLIP_TEXT, SCHEMA_VERSION, Segment, Transcript,
};
use crate::turns::{Clip, ClipConfig, build_clips};
use crate::vad::{Speech, VoiceDetector};
use crate::{Error, Result};

/// Speaker label for the device owner's microphone track in dual-track recordings.
pub const OWNER_LABEL: &str = "Saya";

#[derive(Clone, Default)]
pub struct CancelToken(Arc<Cancellation>);

#[derive(Default)]
struct Cancellation {
    flag: AtomicBool,
    notify: tokio::sync::Notify,
    children: Mutex<Vec<Weak<Cancellation>>>,
}

impl CancelToken {
    pub fn cancel(&self) {
        self.0.flag.store(true, Ordering::SeqCst);
        self.0.notify.notify_waiters();
        let children: Vec<_> = {
            let mut guard = self.0.children.lock().unwrap_or_else(|e| e.into_inner());
            guard.retain(|w| w.strong_count() > 0);
            guard.iter().filter_map(Weak::upgrade).collect()
        };
        for child in children {
            CancelToken(child).cancel();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.flag.load(Ordering::SeqCst)
    }

    pub(crate) fn child(&self) -> Self {
        let child = Self::default();
        {
            let mut guard = self.0.children.lock().unwrap_or_else(|e| e.into_inner());
            guard.retain(|w| w.strong_count() > 0);
            guard.push(Arc::downgrade(&child.0));
        }
        if self.is_cancelled() {
            child.cancel();
        }
        child
    }

    pub(crate) fn flag(&self) -> &AtomicBool {
        &self.0.flag
    }

    pub(crate) async fn cancelled(&self) {
        let notified = self.0.notify.notified();
        if !self.is_cancelled() {
            notified.await;
        }
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(crate) fn sleep(&self, duration: Duration) -> Result<()> {
        let end = Instant::now() + duration;
        loop {
            self.check()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(CANCEL_POLL));
        }
    }
}

pub(crate) const CANCEL_POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Stage(&'static str),
    Clips { done: usize, total: usize },
    Warning(String),
}

pub struct Inputs {
    /// Single-track recording, or the microphone track when `system` is set.
    pub main: PathBuf,
    /// System-audio track of an online meeting.
    pub system: Option<PathBuf>,
}

#[derive(Clone)]
pub struct Options {
    pub asr: AsrOptions,
    pub num_speakers: Option<usize>,
    /// Parallel ASR requests (useful for cloud engines; local Whisper serializes anyway).
    pub concurrency: usize,
    pub clips: ClipConfig,
    /// Echo cancellation of the microphone track in dual-track runs.
    pub echo: EchoCancel,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            asr: AsrOptions::default(),
            num_speakers: None,
            concurrency: 1,
            clips: ClipConfig::default(),
            echo: EchoCancel::Full,
        }
    }
}

pub struct Engines<'a> {
    pub asr: &'a dyn AsrEngine,
    pub diarizer: &'a dyn Diarizer,
    pub vad: &'a dyn VoiceDetector,
}

type OnEvent<'a> = &'a (dyn Fn(Event) + Sync);

const LONG_AUDIO_WARNING_S: f64 = 2.0 * 3600.0;

fn warn_if_too_long(duration_s: f64, on_event: OnEvent) {
    if duration_s > LONG_AUDIO_WARNING_S {
        on_event(Event::Warning(format!(
            "{duration_s:.0} s of decoded audio (over 2 h); memory use may be high"
        )));
    }
}

/// Final pass: decode, diarize, transcribe per-speaker clips and export-ready segments.
pub fn run(
    inputs: &Inputs,
    engines: &Engines,
    opts: &Options,
    cancel: &CancelToken,
    on_event: OnEvent,
) -> Result<Transcript> {
    cancel.check()?;
    on_event(Event::Stage("decode"));
    let tally = Tally::default();
    let main = audio::load_16k(&inputs.main)?;
    let mut names = vec![inputs.main.display().to_string()];
    let (segments, duration_s) = match &inputs.system {
        None => {
            let duration = audio::seconds(main.len());
            warn_if_too_long(duration, on_event);
            let clips = diarized_clips(&main, engines, opts, cancel, on_event)?;
            let progress = ClipProgress::new(clips.len(), on_event);
            (
                transcribe(
                    &tasks(&main, &clips, false).collect::<Vec<_>>(),
                    engines.asr,
                    opts,
                    cancel,
                    &tally,
                    &progress,
                )?,
                duration,
            )
        }
        Some(system_path) => {
            names.push(system_path.display().to_string());
            let mut system = audio::load_16k(system_path)?;
            let mut mic = main;
            let diff = (audio::seconds(mic.len()) - audio::seconds(system.len())).abs();
            if diff > 2.0 {
                on_event(Event::Warning(format!(
                    "mic and system tracks differ by {diff:.1} s; padding the shorter one"
                )));
            }
            let len = mic.len().max(system.len());
            mic.resize(len, 0.0);
            system.resize(len, 0.0);
            warn_if_too_long(audio::seconds(len), on_event);
            let owner_speech = if opts.echo == EchoCancel::Off {
                on_event(Event::Stage("vad"));
                engines.vad.regions(&mic)?
            } else {
                on_event(Event::Stage("echo"));
                engines
                    .vad
                    .regions_with_echo(&mic, &system, opts.echo, cancel)?
            };
            cancel.check()?;
            let system_clips = diarized_clips(&system, engines, opts, cancel, on_event)?;
            let mic_clips = owner_clips(&owner_speech, &mic, opts);
            let progress = ClipProgress::new(system_clips.len() + mic_clips.len(), on_event);
            let transcribe = |work: &[ClipTask<'_>]| {
                transcribe(work, engines.asr, opts, cancel, &tally, &progress)
            };
            let (from_mic, from_system) = if opts.concurrency <= 1 {
                let from_system =
                    transcribe(&tasks(&system, &system_clips, false).collect::<Vec<_>>())?;
                drop(system);
                let from_mic = transcribe(&tasks(&mic, &mic_clips, true).collect::<Vec<_>>())?;
                (from_mic, from_system)
            } else {
                let mut work: Vec<_> = tasks(&system, &system_clips, false)
                    .chain(tasks(&mic, &mic_clips, true))
                    .collect();
                work.sort_by(|a, b| a.clip.start.total_cmp(&b.clip.start));
                transcribe(&work)?
                    .into_iter()
                    .partition(|segment| segment.speaker == OWNER_LABEL)
            };
            (
                dual::merge(dual::remove_echo(from_mic, &from_system), from_system),
                audio::seconds(len),
            )
        }
    };
    let failed = tally.failed.load(Ordering::SeqCst);
    if failed > 0 {
        if tally.succeeded.load(Ordering::SeqCst) == 0 {
            return Err(tally.take_error());
        }
        on_event(Event::Warning(format!(
            "{failed} clip(s) could not be transcribed; they are marked {FAILED_CLIP_TEXT}"
        )));
    }
    Ok(Transcript {
        version: SCHEMA_VERSION,
        audio: AudioInfo {
            inputs: names,
            duration_s,
        },
        engine: EngineInfo {
            asr: engines.asr.name(),
            diarizer: engines.diarizer.name(),
        },
        segments,
    })
}

fn diarized_clips(
    pcm: &[f32],
    engines: &Engines,
    opts: &Options,
    cancel: &CancelToken,
    on_event: OnEvent,
) -> Result<Vec<Clip>> {
    on_event(Event::Stage("vad"));
    let speech = engines.vad.regions(pcm)?;
    cancel.check()?;
    on_event(Event::Stage("diarize"));
    let mut turns = engines.diarizer.diarize(pcm, opts.num_speakers)?;
    if turns.is_empty() {
        turns = speech
            .iter()
            .map(|s| Turn {
                speaker: 0,
                start: s.start,
                end: s.end,
            })
            .collect();
    }
    cancel.check()?;
    Ok(build_clips(
        &turns,
        &speech,
        audio::seconds(pcm.len()),
        &opts.clips,
    ))
}

struct ClipTask<'a> {
    clip: Clip,
    samples: &'a [f32],
    owner: bool,
}

impl ClipTask<'_> {
    fn label(&self) -> String {
        if self.owner {
            OWNER_LABEL.to_owned()
        } else {
            format!("spk{}", self.clip.speaker)
        }
    }
}

fn tasks<'a>(pcm: &'a [f32], clips: &'a [Clip], owner: bool) -> impl Iterator<Item = ClipTask<'a>> {
    clips.iter().map(move |&clip| ClipTask {
        clip,
        samples: audio::slice(pcm, clip.start, clip.end),
        owner,
    })
}

fn owner_clips(speech: &[Speech], pcm: &[f32], opts: &Options) -> Vec<Clip> {
    let turns: Vec<Turn> = speech
        .iter()
        .map(|s| Turn {
            speaker: 0,
            start: s.start,
            end: s.end,
        })
        .collect();
    build_clips(&turns, speech, audio::seconds(pcm.len()), &opts.clips)
}

struct ClipProgress<'a> {
    total: usize,
    done: AtomicUsize,
    emit: OnEvent<'a>,
}

impl<'a> ClipProgress<'a> {
    fn new(total: usize, emit: OnEvent<'a>) -> Self {
        emit(Event::Stage("transcribe"));
        Self {
            total,
            done: AtomicUsize::new(0),
            emit,
        }
    }
}

const GIVE_UP_AFTER: usize = 3;

#[derive(Default)]
struct Tally {
    succeeded: AtomicUsize,
    failed: AtomicUsize,
    last_error: Mutex<Option<Error>>,
}

impl Tally {
    fn fail(&self, e: Error) {
        self.failed.fetch_add(1, Ordering::SeqCst);
        *self.last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
    }

    fn hopeless(&self) -> bool {
        self.succeeded.load(Ordering::SeqCst) == 0
            && self.failed.load(Ordering::SeqCst) >= GIVE_UP_AFTER
    }

    fn take_error(&self) -> Error {
        self.last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_else(|| Error::Asr("no clip could be transcribed".into()))
    }
}

fn transcribe(
    clips: &[ClipTask<'_>],
    asr: &dyn AsrEngine,
    opts: &Options,
    cancel: &CancelToken,
    tally: &Tally,
    progress: &ClipProgress<'_>,
) -> Result<Vec<Segment>> {
    let run_cancel = cancel.child();
    let next = AtomicUsize::new(0);
    let texts: Mutex<Vec<Option<String>>> = Mutex::new(vec![None; clips.len()]);
    let stop: Mutex<Option<Error>> = Mutex::new(None);
    let workers = opts.concurrency.clamp(1, clips.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if run_cancel.is_cancelled()
                        || stop.lock().unwrap_or_else(|e| e.into_inner()).is_some()
                    {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(clip) = clips.get(i) else { return };
                    let text = match asr.transcribe(clip.samples, &opts.asr, &run_cancel) {
                        Ok(text) => {
                            tally.succeeded.fetch_add(1, Ordering::SeqCst);
                            Some(text)
                        }
                        Err(e) if e.ends_run() => {
                            stop.lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .get_or_insert(e);
                            run_cancel.cancel();
                            return;
                        }
                        Err(e) => {
                            tally.fail(e);
                            if tally.hopeless() {
                                stop.lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .get_or_insert_with(|| tally.take_error());
                                run_cancel.cancel();
                                return;
                            }
                            None
                        }
                    };
                    let mut slots = texts.lock().unwrap_or_else(|e| e.into_inner());
                    slots[i] = text;
                    let finished = progress.done.fetch_add(1, Ordering::SeqCst) + 1;
                    (progress.emit)(Event::Clips {
                        done: finished,
                        total: progress.total,
                    });
                }
            });
        }
    });
    cancel.check()?;
    if let Some(e) = stop.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e);
    }
    run_cancel.check()?;
    let mut texts = texts.into_inner().unwrap_or_else(|e| e.into_inner());
    let mut failing = 0;
    for (clip, slot) in clips.iter().zip(&mut texts) {
        if slot.is_some() || failing >= GIVE_UP_AFTER {
            continue;
        }
        cancel.check()?;
        match asr.transcribe(clip.samples, &opts.asr, cancel) {
            Ok(text) => {
                failing = 0;
                tally.failed.fetch_sub(1, Ordering::SeqCst);
                tally.succeeded.fetch_add(1, Ordering::SeqCst);
                *slot = Some(text);
            }
            Err(e) if e.ends_run() => return Err(e),
            Err(e) => {
                failing += 1;
                *tally.last_error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
            }
        }
    }
    cancel.check()?;
    Ok(clips
        .iter()
        .zip(texts)
        .filter_map(|(task, text)| {
            let clip = task.clip;
            let Some(text) = text else {
                return Some(Segment::failed(task.label(), clip.start, clip.end));
            };
            clean_transcription(&text).map(|text| Segment {
                speaker: task.label(),
                start: clip.start,
                end: clip.end,
                text,
                failed: false,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::AsrOptions;
    use crate::diarize::{Diarizer, Turn};
    use crate::vad::{Speech, VoiceDetector};

    struct FakeVad(Vec<Speech>);
    impl VoiceDetector for FakeVad {
        fn regions(&self, _pcm: &[f32]) -> Result<Vec<Speech>> {
            Ok(self.0.clone())
        }
    }

    struct FakeDiarizer(Vec<Turn>);
    impl Diarizer for FakeDiarizer {
        fn diarize(&self, _pcm: &[f32], _n: Option<usize>) -> Result<Vec<Turn>> {
            Ok(self.0.clone())
        }
        fn name(&self) -> String {
            "fake-diarizer".into()
        }
    }

    struct FakeAsr(fn(&[f32]) -> Result<String>);
    impl AsrEngine for FakeAsr {
        fn transcribe(
            &self,
            clip: &[f32],
            _opts: &AsrOptions,
            _cancel: &CancelToken,
        ) -> Result<String> {
            (self.0)(clip)
        }
        fn name(&self) -> String {
            "fake-asr".into()
        }
    }

    fn duration_text(clip: &[f32]) -> Result<String> {
        Ok(format!("{:.1} detik", clip.len() as f64 / 16_000.0))
    }

    fn by_amplitude(clip: &[f32]) -> Result<String> {
        let mean = clip.iter().sum::<f32>() / clip.len().max(1) as f32;
        Ok(if mean > 0.2 {
            "sistem bicara".into()
        } else {
            "saya bicara".into()
        })
    }

    fn wav(dir: &std::path::Path, name: &str, value: f32, seconds: usize) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, audio::wav_bytes_16k(&vec![value; 16_000 * seconds])).unwrap();
        path
    }

    fn sp(start: f64, end: f64) -> Speech {
        Speech { start, end }
    }
    fn turn(speaker: usize, start: f64, end: f64) -> Turn {
        Turn {
            speaker,
            start,
            end,
        }
    }

    fn run_with(
        inputs: &Inputs,
        asr: &FakeAsr,
        turns: Vec<Turn>,
        opts: &Options,
    ) -> Result<Transcript> {
        let vad = FakeVad(vec![sp(1.0, 3.0), sp(5.0, 8.0)]);
        let diarizer = FakeDiarizer(turns);
        let engines = Engines {
            asr,
            diarizer: &diarizer,
            vad: &vad,
        };
        run(inputs, &engines, opts, &CancelToken::default(), &|_| {})
    }

    fn spans(t: &Transcript) -> Vec<(String, f64, f64, String)> {
        t.segments
            .iter()
            .map(|s| {
                (
                    s.speaker.clone(),
                    (s.start * 10.0).round() / 10.0,
                    (s.end * 10.0).round() / 10.0,
                    s.text.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn single_track_labels_speakers_and_pads_clips() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 10),
            system: None,
        };
        let t = run_with(
            &inputs,
            &FakeAsr(duration_text),
            vec![turn(0, 1.0, 3.0), turn(1, 5.0, 8.0)],
            &Options::default(),
        )
        .unwrap();
        assert_eq!(
            spans(&t),
            vec![
                ("spk0".into(), 0.8, 3.2, "2.4 detik".into()),
                ("spk1".into(), 4.8, 8.2, "3.4 detik".into()),
            ]
        );
        assert_eq!(t.engine.asr, "fake-asr");
        assert_eq!(t.audio.duration_s, 10.0);
    }

    #[test]
    fn empty_diarization_falls_back_to_one_speaker() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 10),
            system: None,
        };
        let t = run_with(
            &inputs,
            &FakeAsr(duration_text),
            vec![],
            &Options::default(),
        )
        .unwrap();
        assert_eq!(t.segments.len(), 2);
        assert!(t.segments.iter().all(|s| s.speaker == "spk0"));
    }

    #[test]
    fn dual_track_labels_owner_and_keeps_distinct_speech() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "mic.wav", 0.1, 10),
            system: Some(wav(dir.path(), "sys.wav", 0.3, 10)),
        };
        let t = run_with(
            &inputs,
            &FakeAsr(by_amplitude),
            vec![turn(0, 1.0, 3.0)],
            &Options {
                echo: EchoCancel::Off,
                ..Options::default()
            },
        )
        .unwrap();
        let labels: Vec<&str> = t.segments.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(labels, vec!["Saya", "spk0", "Saya"]);
        assert_eq!(t.audio.inputs.len(), 2);
    }

    #[test]
    fn dual_track_reports_one_strictly_increasing_clip_count() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "mic.wav", 0.1, 10),
            system: Some(wav(dir.path(), "sys.wav", 0.3, 10)),
        };
        let engines = Engines {
            asr: &FakeAsr(by_amplitude),
            vad: &FakeVad(vec![sp(1.0, 3.0), sp(5.0, 8.0)]),
            diarizer: &FakeDiarizer(vec![turn(0, 1.0, 3.0), turn(1, 5.0, 8.0)]),
        };
        let events = Mutex::new(Vec::new());
        run(
            &inputs,
            &engines,
            &Options {
                concurrency: 2,
                echo: EchoCancel::Off,
                ..Options::default()
            },
            &CancelToken::default(),
            &|event| {
                if matches!(event, Event::Clips { .. } | Event::Stage("transcribe")) {
                    events.lock().unwrap().push(event);
                }
            },
        )
        .unwrap();
        let mut expected = vec![Event::Stage("transcribe")];
        expected.extend((1..=4).map(|done| Event::Clips { done, total: 4 }));
        assert_eq!(events.into_inner().unwrap(), expected);
    }

    #[test]
    fn dual_track_drops_echoed_mic_speech() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "mic.wav", 0.1, 10),
            system: Some(wav(dir.path(), "sys.wav", 0.3, 10)),
        };
        let same = FakeAsr(|_| Ok("kita mulai rapat".into()));
        let t = run_with(
            &inputs,
            &same,
            vec![turn(0, 1.0, 3.0), turn(0, 5.0, 8.0)],
            &Options {
                echo: EchoCancel::Off,
                ..Options::default()
            },
        )
        .unwrap();
        assert!(
            t.segments.iter().all(|s| s.speaker == "spk0"),
            "{:?}",
            spans(&t)
        );
    }

    #[test]
    fn echo_stage_runs_only_on_dual_track_with_echo_cancel_on() {
        let dir = tempfile::tempdir().unwrap();
        let dual = Inputs {
            main: wav(dir.path(), "mic.wav", 0.1, 10),
            system: Some(wav(dir.path(), "sys.wav", 0.3, 10)),
        };
        let single = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 10),
            system: None,
        };
        let stages = |inputs: &Inputs, echo: EchoCancel| {
            let seen = Mutex::new(Vec::new());
            let vad = FakeVad(vec![sp(1.0, 3.0)]);
            let diarizer = FakeDiarizer(vec![turn(0, 1.0, 3.0)]);
            let asr = FakeAsr(duration_text);
            let engines = Engines {
                asr: &asr,
                diarizer: &diarizer,
                vad: &vad,
            };
            let opts = Options {
                echo,
                ..Options::default()
            };
            run(inputs, &engines, &opts, &CancelToken::default(), &|e| {
                if let Event::Stage(s) = e {
                    seen.lock().unwrap().push(s);
                }
            })
            .unwrap();
            seen.into_inner().unwrap()
        };
        assert!(stages(&dual, EchoCancel::Aec).contains(&"echo"));
        assert!(!stages(&dual, EchoCancel::Off).contains(&"echo"));
        assert!(!stages(&single, EchoCancel::Aec).contains(&"echo"));
        assert_eq!(Options::default().echo, EchoCancel::Full);
    }

    struct CleanedOnlyVad;
    impl VoiceDetector for CleanedOnlyVad {
        fn regions(&self, pcm: &[f32]) -> Result<Vec<Speech>> {
            let mean = pcm.iter().sum::<f32>() / pcm.len().max(1) as f32;
            Ok(if mean.abs() < 0.05 {
                vec![sp(1.0, 3.0)]
            } else {
                vec![]
            })
        }
    }

    #[test]
    fn dual_track_finds_owner_speech_after_aec_but_transcribes_the_raw_mic() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "mic.wav", 0.1, 10),
            system: Some(wav(dir.path(), "sys.wav", 0.3, 10)),
        };
        let asr = FakeAsr(|clip| {
            Ok(format!(
                "{:.2}",
                clip.iter().sum::<f32>() / clip.len() as f32
            ))
        });
        let diarizer = FakeDiarizer(vec![]);
        let engines = Engines {
            asr: &asr,
            diarizer: &diarizer,
            vad: &CleanedOnlyVad,
        };
        let opts = Options {
            echo: EchoCancel::Aec,
            ..Options::default()
        };
        let t = run(&inputs, &engines, &opts, &CancelToken::default(), &|_| {}).unwrap();
        assert_eq!(spans(&t), vec![("Saya".into(), 0.8, 3.2, "0.10".into())]);
    }

    #[test]
    fn hallucinations_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 10),
            system: None,
        };
        let t = run_with(
            &inputs,
            &FakeAsr(|_| Ok("Terima kasih telah menonton.".into())),
            vec![turn(0, 1.0, 3.0)],
            &Options::default(),
        )
        .unwrap();
        assert!(t.segments.is_empty());
    }

    #[test]
    fn engine_errors_propagate() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 10),
            system: None,
        };
        let err = run_with(
            &inputs,
            &FakeAsr(|_| Err(Error::Asr("boom".into()))),
            vec![turn(0, 1.0, 3.0)],
            &Options::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::Asr(_)));
    }

    fn ten_clips(
        asr: &dyn AsrEngine,
        concurrency: usize,
        cancel: &CancelToken,
    ) -> (Result<Transcript>, Vec<String>) {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 60),
            system: None,
        };
        let regions: Vec<Speech> = (0..10)
            .map(|i| sp(i as f64 * 5.0 + 1.0, i as f64 * 5.0 + 2.0 + i as f64 * 0.1))
            .collect();
        let turns: Vec<Turn> = regions.iter().map(|r| turn(0, r.start, r.end)).collect();
        let (vad, diarizer) = (FakeVad(regions), FakeDiarizer(turns));
        let engines = Engines {
            asr,
            diarizer: &diarizer,
            vad: &vad,
        };
        let opts = Options {
            concurrency,
            ..Options::default()
        };
        let warnings = Mutex::new(Vec::new());
        let result = run(&inputs, &engines, &opts, cancel, &|e| {
            if let Event::Warning(w) = e {
                warnings.lock().unwrap().push(w);
            }
        });
        (result, warnings.into_inner().unwrap())
    }

    fn is_fourth(clip: &[f32]) -> bool {
        clip.len() == 27_200
    }

    #[test]
    fn a_clip_that_keeps_failing_is_marked_and_the_rest_kept() {
        let asr = FakeAsr(|clip| {
            if is_fourth(clip) {
                Err(Error::Asr("boom".into()))
            } else {
                duration_text(clip)
            }
        });
        let (result, warnings) = ten_clips(&asr, 2, &CancelToken::default());
        let t = result.unwrap();
        assert_eq!(t.segments.len(), 10);
        let failed: Vec<usize> = (0..10).filter(|&i| t.segments[i].failed).collect();
        assert_eq!(failed, vec![3]);
        assert_eq!(t.segments[3].text, FAILED_CLIP_TEXT);
        assert_eq!((t.segments[3].start, t.segments[3].end), (15.8, 17.5));
        assert_eq!(t.segments[4].text, "1.8 detik");
        assert_eq!(
            warnings,
            vec!["1 clip(s) could not be transcribed; they are marked [not transcribed]"]
        );
    }

    struct FourthFailsOnce(AtomicBool);
    impl AsrEngine for FourthFailsOnce {
        fn transcribe(
            &self,
            clip: &[f32],
            _opts: &AsrOptions,
            _cancel: &CancelToken,
        ) -> Result<String> {
            if is_fourth(clip) && !self.0.swap(true, Ordering::SeqCst) {
                return Err(Error::Asr("flaky".into()));
            }
            duration_text(clip)
        }
        fn name(&self) -> String {
            "flaky".into()
        }
    }

    #[test]
    fn a_clip_that_fails_once_is_retried_at_the_end() {
        let asr = FourthFailsOnce(AtomicBool::new(false));
        let (result, warnings) = ten_clips(&asr, 2, &CancelToken::default());
        let t = result.unwrap();
        assert_eq!(t.segments.len(), 10);
        assert!(t.segments.iter().all(|s| !s.failed));
        assert_eq!(t.segments[3].text, "1.7 detik");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    struct Counting(AtomicUsize, fn(&CancelToken) -> Result<String>);
    impl AsrEngine for Counting {
        fn transcribe(
            &self,
            _clip: &[f32],
            _opts: &AsrOptions,
            cancel: &CancelToken,
        ) -> Result<String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            (self.1)(cancel)
        }
        fn name(&self) -> String {
            "counting".into()
        }
    }

    struct GoesOffline(AtomicUsize);
    impl AsrEngine for GoesOffline {
        fn transcribe(
            &self,
            clip: &[f32],
            _opts: &AsrOptions,
            _cancel: &CancelToken,
        ) -> Result<String> {
            if self.0.fetch_add(1, Ordering::SeqCst) < 3 {
                return duration_text(clip);
            }
            Err(Error::Asr("offline".into()))
        }
        fn name(&self) -> String {
            "offline".into()
        }
    }

    #[test]
    fn the_retry_pass_stops_after_three_failures_in_a_row() {
        let asr = GoesOffline(AtomicUsize::new(0));
        let (result, _) = ten_clips(&asr, 1, &CancelToken::default());
        let t = result.unwrap();
        assert_eq!(t.segments.iter().filter(|s| s.failed).count(), 7);
        assert_eq!(asr.0.load(Ordering::SeqCst), 10 + GIVE_UP_AFTER);
    }

    struct CancelledDuringRetry(AtomicUsize);
    impl AsrEngine for CancelledDuringRetry {
        fn transcribe(
            &self,
            _clip: &[f32],
            _opts: &AsrOptions,
            cancel: &CancelToken,
        ) -> Result<String> {
            match self.0.fetch_add(1, Ordering::SeqCst) {
                0 => Err(Error::Asr("boom".into())),
                10 => {
                    cancel.cancel();
                    Ok("halo".into())
                }
                _ => Ok("halo".into()),
            }
        }
        fn name(&self) -> String {
            "late-cancel".into()
        }
    }

    #[test]
    fn a_cancel_during_the_retry_pass_never_yields_a_transcript() {
        let asr = CancelledDuringRetry(AtomicUsize::new(0));
        let (result, _) = ten_clips(&asr, 1, &CancelToken::default());
        assert!(matches!(result, Err(Error::Cancelled)));
        assert_eq!(asr.0.load(Ordering::SeqCst), 11);
    }

    #[test]
    fn a_refused_key_fails_the_run_at_the_first_clip() {
        let asr = Counting(AtomicUsize::new(0), |_| {
            Err(Error::Refused("HTTP 401".into()))
        });
        let (result, _) = ten_clips(&asr, 1, &CancelToken::default());
        assert!(matches!(result, Err(Error::Refused(_))));
        assert_eq!(asr.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_run_without_any_transcribed_clip_gives_up_early() {
        let asr = Counting(AtomicUsize::new(0), |_| Err(Error::Asr("offline".into())));
        let (result, _) = ten_clips(&asr, 1, &CancelToken::default());
        assert!(matches!(result, Err(Error::Asr(m)) if m == "offline"));
        assert_eq!(asr.0.load(Ordering::SeqCst), GIVE_UP_AFTER);
    }

    #[test]
    fn a_cancel_during_a_request_never_yields_a_transcript() {
        let asr = Counting(AtomicUsize::new(0), |cancel| {
            cancel.cancel();
            Err(Error::Cancelled)
        });
        let (result, _) = ten_clips(&asr, 2, &CancelToken::default());
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn a_cancel_after_a_failed_clip_never_yields_a_transcript() {
        let asr = Counting(AtomicUsize::new(0), |cancel| {
            if cancel.is_cancelled() {
                return Ok("halo".into());
            }
            cancel.cancel();
            Err(Error::Asr("boom".into()))
        });
        let (result, _) = ten_clips(&asr, 1, &CancelToken::default());
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn cancelled_runs_stop_with_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 10),
            system: None,
        };
        let (vad, diarizer, asr) = (
            FakeVad(vec![sp(1.0, 3.0)]),
            FakeDiarizer(vec![turn(0, 1.0, 3.0)]),
            FakeAsr(duration_text),
        );
        let engines = Engines {
            asr: &asr,
            diarizer: &diarizer,
            vad: &vad,
        };
        let cancel = CancelToken::default();
        cancel.cancel();
        let err = run(&inputs, &engines, &Options::default(), &cancel, &|_| {}).unwrap_err();
        assert!(matches!(err, Error::Cancelled));
    }

    #[test]
    fn cancelled_runs_stop_before_decoding() {
        let inputs = Inputs {
            main: PathBuf::from("/nonexistent.wav"),
            system: None,
        };
        let (vad, diarizer, asr) = (
            FakeVad(vec![]),
            FakeDiarizer(vec![]),
            FakeAsr(duration_text),
        );
        let engines = Engines {
            asr: &asr,
            diarizer: &diarizer,
            vad: &vad,
        };
        let cancel = CancelToken::default();
        cancel.cancel();
        let err = run(&inputs, &engines, &Options::default(), &cancel, &|_| {}).unwrap_err();
        assert!(matches!(err, Error::Cancelled), "{err}");
    }

    #[test]
    fn warns_when_decoded_audio_exceeds_two_hours() {
        let events: Mutex<Vec<Event>> = Mutex::new(Vec::new());
        warn_if_too_long(LONG_AUDIO_WARNING_S + 1.0, &|e| {
            events.lock().unwrap().push(e)
        });
        assert_eq!(
            events.into_inner().unwrap(),
            vec![Event::Warning(
                "7201 s of decoded audio (over 2 h); memory use may be high".into()
            )]
        );
    }

    #[test]
    fn does_not_warn_at_or_under_two_hours() {
        let events: Mutex<Vec<Event>> = Mutex::new(Vec::new());
        warn_if_too_long(LONG_AUDIO_WARNING_S, &|e| events.lock().unwrap().push(e));
        assert!(events.into_inner().unwrap().is_empty());
    }

    #[test]
    fn parallel_transcription_keeps_clip_order() {
        let dir = tempfile::tempdir().unwrap();
        let inputs = Inputs {
            main: wav(dir.path(), "m.wav", 0.1, 60),
            system: None,
        };
        let regions: Vec<Speech> = (0..10)
            .map(|i| sp(i as f64 * 5.0 + 1.0, i as f64 * 5.0 + 2.0 + i as f64 * 0.1))
            .collect();
        let turns: Vec<Turn> = regions
            .iter()
            .enumerate()
            .map(|(i, r)| turn(i % 2, r.start, r.end))
            .collect();
        let (vad, diarizer, asr) = (
            FakeVad(regions),
            FakeDiarizer(turns),
            FakeAsr(duration_text),
        );
        let engines = Engines {
            asr: &asr,
            diarizer: &diarizer,
            vad: &vad,
        };
        let serial = run(
            &inputs,
            &engines,
            &Options::default(),
            &CancelToken::default(),
            &|_| {},
        )
        .unwrap();
        let parallel = run(
            &inputs,
            &engines,
            &Options {
                concurrency: 4,
                ..Options::default()
            },
            &CancelToken::default(),
            &|_| {},
        )
        .unwrap();
        assert_eq!(serial.segments, parallel.segments);
        assert_eq!(serial.segments.len(), 10);
    }

    #[test]
    fn fatal_error_cancels_sibling_workers_without_cancelling_caller_token() {
        let asr = Counting(AtomicUsize::new(0), |cancel| {
            static ENTERED: AtomicUsize = AtomicUsize::new(0);
            if ENTERED.fetch_add(1, Ordering::SeqCst) == 0 {
                cancel.sleep(Duration::from_secs(10))?;
                Ok("slow".into())
            } else {
                Err(Error::Refused("HTTP 401".into()))
            }
        });
        let caller = CancelToken::default();
        let started = Instant::now();
        let (result, _) = ten_clips(&asr, 2, &caller);
        assert!(matches!(result, Err(Error::Refused(_))), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(!caller.is_cancelled());
    }
}
