use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::aec::{self, EchoCancel};
use crate::asr::{AsrEngine, AsrOptions};
use crate::audio;
use crate::diarize::{Diarizer, Turn};
use crate::dual;
use crate::filters::is_hallucination;
use crate::transcript::{AudioInfo, EngineInfo, SCHEMA_VERSION, Segment, Transcript};
use crate::turns::{Clip, ClipConfig, build_clips};
use crate::vad::VoiceDetector;
use crate::{Error, Result};

/// Speaker label for the device owner's microphone track in dual-track recordings.
pub const OWNER_LABEL: &str = "Saya";

#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}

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

/// Decoded audio longer than this warns about memory use (~460 MB of f32 PCM at 16 kHz).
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
    let main = audio::load_16k(&inputs.main)?;
    let mut names = vec![inputs.main.display().to_string()];
    let (segments, duration_s) = match &inputs.system {
        None => {
            let duration = audio::seconds(main.len());
            warn_if_too_long(duration, on_event);
            (
                diarized_segments(&main, engines, opts, cancel, on_event)?,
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
            let cleaned = if opts.echo == EchoCancel::Off {
                None
            } else {
                on_event(Event::Stage("echo"));
                Some(aec::cancel_echo(&mic, &system, opts.echo, cancel)?)
            };
            let from_system = diarized_segments(&system, engines, opts, cancel, on_event)?;
            let from_mic = owner_segments(
                cleaned.as_deref().unwrap_or(&mic),
                &mic,
                engines,
                opts,
                cancel,
                on_event,
            )?;
            (
                dual::merge(dual::remove_echo(from_mic, &from_system), from_system),
                audio::seconds(len),
            )
        }
    };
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

fn diarized_segments(
    pcm: &[f32],
    engines: &Engines,
    opts: &Options,
    cancel: &CancelToken,
    on_event: OnEvent,
) -> Result<Vec<Segment>> {
    on_event(Event::Stage("vad"));
    let speech = engines.vad.regions(pcm)?;
    cancel.check()?;
    on_event(Event::Stage("diarize"));
    let mut turns = engines.diarizer.diarize(pcm, opts.num_speakers)?;
    if turns.is_empty() {
        // very short recordings can yield no turns; treat all speech as one speaker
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
    let clips = build_clips(&turns, &speech, audio::seconds(pcm.len()), &opts.clips);
    transcribe(
        pcm,
        &clips,
        |c| format!("spk{}", c.speaker),
        engines.asr,
        opts,
        cancel,
        on_event,
    )
}

/// Finds the owner's speech in `speech_pcm` (the mic after AEC) but transcribes `asr_pcm` (the raw
/// mic): AEC also suppresses the owner while the far end talks, which costs Whisper words.
fn owner_segments(
    speech_pcm: &[f32],
    asr_pcm: &[f32],
    engines: &Engines,
    opts: &Options,
    cancel: &CancelToken,
    on_event: OnEvent,
) -> Result<Vec<Segment>> {
    on_event(Event::Stage("vad"));
    let speech = engines.vad.regions(speech_pcm)?;
    cancel.check()?;
    let turns: Vec<Turn> = speech
        .iter()
        .map(|s| Turn {
            speaker: 0,
            start: s.start,
            end: s.end,
        })
        .collect();
    let clips = build_clips(
        &turns,
        &speech,
        audio::seconds(speech_pcm.len()),
        &opts.clips,
    );
    transcribe(
        asr_pcm,
        &clips,
        |_| OWNER_LABEL.to_owned(),
        engines.asr,
        opts,
        cancel,
        on_event,
    )
}

/// Transcribe clips with up to `opts.concurrency` workers; empty and hallucinated text is dropped.
fn transcribe(
    pcm: &[f32],
    clips: &[Clip],
    label: impl Fn(&Clip) -> String,
    asr: &dyn AsrEngine,
    opts: &Options,
    cancel: &CancelToken,
    on_event: OnEvent,
) -> Result<Vec<Segment>> {
    on_event(Event::Stage("transcribe"));
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let texts: Mutex<Vec<Option<String>>> = Mutex::new(vec![None; clips.len()]);
    let failure: Mutex<Option<Error>> = Mutex::new(None);
    let workers = opts.concurrency.clamp(1, clips.len().max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if cancel.is_cancelled() || failure.lock().unwrap().is_some() {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(clip) = clips.get(i) else { return };
                    match asr.transcribe(audio::slice(pcm, clip.start, clip.end), &opts.asr) {
                        Ok(text) => {
                            // Hold the lock while emitting so `done` values reach on_event in order.
                            let mut slots = texts.lock().unwrap();
                            slots[i] = Some(text);
                            let finished = done.fetch_add(1, Ordering::SeqCst) + 1;
                            on_event(Event::Clips {
                                done: finished,
                                total: clips.len(),
                            });
                        }
                        Err(e) => {
                            failure.lock().unwrap().get_or_insert(e);
                            return;
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = failure.into_inner().unwrap() {
        return Err(e);
    }
    cancel.check()?;
    Ok(clips
        .iter()
        .zip(texts.into_inner().unwrap())
        .filter_map(|(clip, text)| {
            let text = text?.trim().to_owned();
            (!is_hallucination(&text)).then(|| Segment {
                speaker: label(clip),
                start: clip.start,
                end: clip.end,
                text,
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
        fn transcribe(&self, clip: &[f32], _opts: &AsrOptions) -> Result<String> {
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
            // These fixtures are DC levels, not audio; AEC is covered by its own test.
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
            // These fixtures are DC levels, not audio; AEC is covered by its own test.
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

    /// Finds speech only in audio without a DC offset, i.e. after the high-pass filter of AEC.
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
}
