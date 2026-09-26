use crate::Result;
use crate::asr::{AsrEngine, AsrOptions};
use crate::audio;
use crate::filters::is_hallucination;
use crate::vad::{StreamingVad, Utterance};

/// A provisional draft line. Live events carry no speaker labels; the final pass over the full
/// recording is the transcript of record.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveEvent {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Streams audio through VAD endpointing and transcribes each finished utterance.
/// `push` blocks while it transcribes; callers run it on a worker thread.
pub struct LiveSession<'a> {
    asr: &'a dyn AsrEngine,
    vad: Box<dyn StreamingVad + 'a>,
    opts: AsrOptions,
}

impl<'a> LiveSession<'a> {
    pub fn new(asr: &'a dyn AsrEngine, vad: Box<dyn StreamingVad + 'a>, opts: AsrOptions) -> Self {
        Self { asr, vad, opts }
    }

    /// Feed 16 kHz mono audio of any chunk size; returns events for utterances that ended.
    pub fn push(&mut self, pcm: &[f32]) -> Result<Vec<LiveEvent>> {
        let utterances = self.vad.push(pcm);
        self.transcribe(utterances)
    }

    /// Flush the last utterance.
    pub fn finish(mut self) -> Result<Vec<LiveEvent>> {
        let utterances = self.vad.flush();
        self.transcribe(utterances)
    }

    fn transcribe(&self, utterances: Vec<Utterance>) -> Result<Vec<LiveEvent>> {
        let mut events = Vec::new();
        for (start, samples) in utterances {
            let text = self.asr.transcribe(&samples, &self.opts)?.trim().to_owned();
            if !is_hallucination(&text) {
                events.push(LiveEvent { start, end: start + audio::seconds(samples.len()), text });
            }
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asr::AsrOptions;
    use crate::vad::Utterance;

    /// Emits one utterance per second of audio; flush emits the remainder.
    struct EverySecond {
        buf: Vec<f32>,
        t: f64,
    }
    impl StreamingVad for EverySecond {
        fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
            self.buf.extend_from_slice(pcm);
            let mut out = Vec::new();
            while self.buf.len() >= 16_000 {
                out.push((self.t, self.buf.drain(..16_000).collect()));
                self.t += 1.0;
            }
            out
        }
        fn flush(&mut self) -> Vec<Utterance> {
            if self.buf.is_empty() {
                return Vec::new();
            }
            let rest = std::mem::take(&mut self.buf);
            vec![(self.t, rest)]
        }
    }

    struct Words(&'static str);
    impl AsrEngine for Words {
        fn transcribe(&self, _clip: &[f32], _opts: &AsrOptions) -> Result<String> {
            Ok(self.0.into())
        }
        fn name(&self) -> String {
            "words".into()
        }
    }

    fn feed(session: &mut LiveSession, seconds: f64) -> Vec<LiveEvent> {
        let pcm = vec![0.0f32; (seconds * 16_000.0) as usize];
        pcm.chunks(1_600).flat_map(|c| session.push(c).unwrap()).collect()
    }

    #[test]
    fn emits_events_as_utterances_finish_and_flushes_at_the_end() {
        let asr = Words("kata");
        let mut session = LiveSession::new(&asr, Box::new(EverySecond { buf: Vec::new(), t: 0.0 }), AsrOptions::default());
        let events = feed(&mut session, 2.5);
        assert_eq!(events, vec![
            LiveEvent { start: 0.0, end: 1.0, text: "kata".into() },
            LiveEvent { start: 1.0, end: 2.0, text: "kata".into() },
        ]);
        assert_eq!(session.finish().unwrap(), vec![LiveEvent { start: 2.0, end: 2.5, text: "kata".into() }]);
    }

    #[test]
    fn hallucinations_are_not_emitted() {
        let asr = Words("Thanks for watching!");
        let mut session = LiveSession::new(&asr, Box::new(EverySecond { buf: Vec::new(), t: 0.0 }), AsrOptions::default());
        assert!(feed(&mut session, 2.0).is_empty());
    }
}
