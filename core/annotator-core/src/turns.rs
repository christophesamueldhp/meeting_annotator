use crate::diarize::Turn;
use crate::vad::Speech;

/// A span of audio from one speaker that is sent to ASR as one request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clip {
    pub speaker: usize,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct ClipConfig {
    pub merge_gap_s: f64,
    pub max_len_s: f64,
    pub pad_s: f64,
    pub min_speech_s: f64,
}

impl Default for ClipConfig {
    fn default() -> Self {
        Self { merge_gap_s: 1.0, max_len_s: 30.0, pad_s: 0.2, min_speech_s: 0.3 }
    }
}

/// Merge same-speaker turns separated by short gaps, split clips longer than `max_len_s`,
/// pad both sides and drop clips with too little VAD speech. `speech` must be sorted.
pub fn build_clips(turns: &[Turn], speech: &[Speech], total_s: f64, cfg: &ClipConfig) -> Vec<Clip> {
    let mut sorted = turns.to_vec();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut merged: Vec<Clip> = Vec::new();
    for t in sorted {
        match merged.last_mut() {
            Some(last) if last.speaker == t.speaker && t.start - last.end < cfg.merge_gap_s => {
                last.end = last.end.max(t.end);
            }
            _ => merged.push(Clip { speaker: t.speaker, start: t.start, end: t.end }),
        }
    }
    merged
        .into_iter()
        .flat_map(|c| split_long(c, speech, cfg.max_len_s))
        .map(|c| Clip { start: (c.start - cfg.pad_s).max(0.0), end: (c.end + cfg.pad_s).min(total_s), ..c })
        .filter(|c| speech_within(speech, c.start, c.end) >= cfg.min_speech_s)
        .collect()
}

/// Seconds of VAD speech inside `[start, end]`.
pub fn speech_within(speech: &[Speech], start: f64, end: f64) -> f64 {
    speech.iter().map(|s| (s.end.min(end) - s.start.max(start)).max(0.0)).sum()
}

/// Split at the middle of the longest silence inside the clip (at least 1 s from either edge),
/// or at `max_len` when there is none, until every piece is at most `max_len` long.
fn split_long(clip: Clip, speech: &[Speech], max_len: f64) -> Vec<Clip> {
    if clip.end - clip.start <= max_len {
        return vec![clip];
    }
    let inside: Vec<&Speech> = speech.iter().filter(|s| s.end > clip.start && s.start < clip.end).collect();
    let mut best: Option<(f64, f64)> = None; // (silence length, split point)
    for pair in inside.windows(2) {
        let (gap_start, gap_end) = (pair[0].end, pair[1].start);
        let point = (gap_start + gap_end) / 2.0;
        let length = gap_end - gap_start;
        if length > 0.0 && point > clip.start + 1.0 && point < clip.end - 1.0 && best.is_none_or(|(l, _)| length > l) {
            best = Some((length, point));
        }
    }
    let point = best.map(|(_, p)| p).unwrap_or(clip.start + max_len);
    let mut out = split_long(Clip { end: point, ..clip }, speech, max_len);
    out.extend(split_long(Clip { start: point, ..clip }, speech, max_len));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(speaker: usize, start: f64, end: f64) -> Turn {
        Turn { speaker, start, end }
    }
    fn s(start: f64, end: f64) -> Speech {
        Speech { start, end }
    }
    fn no_pad() -> ClipConfig {
        ClipConfig { pad_s: 0.0, ..ClipConfig::default() }
    }
    fn spans(clips: &[Clip]) -> Vec<(usize, f64, f64)> {
        clips.iter().map(|c| (c.speaker, c.start, c.end)).collect()
    }

    #[test]
    fn merges_same_speaker_across_short_gaps_only() {
        let speech = [s(0.0, 10.0)];
        let clips = build_clips(&[t(0, 0.0, 2.0), t(0, 2.5, 4.0), t(1, 4.2, 6.0)], &speech, 10.0, &no_pad());
        assert_eq!(spans(&clips), vec![(0, 0.0, 4.0), (1, 4.2, 6.0)]);
        let clips = build_clips(&[t(0, 0.0, 2.0), t(1, 2.2, 3.0), t(0, 3.2, 5.0)], &speech, 10.0, &no_pad());
        assert_eq!(clips.len(), 3);
    }

    #[test]
    fn long_clips_split_at_the_longest_silence() {
        let speech = [s(0.0, 20.0), s(22.0, 45.0), s(45.5, 70.0)];
        let clips = build_clips(&[t(0, 0.0, 70.0)], &speech, 70.0, &no_pad());
        assert_eq!(spans(&clips), vec![(0, 0.0, 21.0), (0, 21.0, 45.25), (0, 45.25, 70.0)]);
    }

    #[test]
    fn long_clips_without_silence_split_at_max_length() {
        let clips = build_clips(&[t(0, 0.0, 65.0)], &[s(0.0, 65.0)], 65.0, &no_pad());
        assert_eq!(spans(&clips), vec![(0, 0.0, 30.0), (0, 30.0, 60.0), (0, 60.0, 65.0)]);
    }

    #[test]
    fn padding_is_clamped_to_the_recording() {
        let clips = build_clips(&[t(0, 0.1, 3.0)], &[s(0.1, 3.0)], 3.1, &ClipConfig::default());
        assert_eq!(spans(&clips), vec![(0, 0.0, 3.1)]);
    }

    #[test]
    fn clips_without_speech_are_dropped() {
        let clips = build_clips(&[t(0, 10.0, 11.0)], &[s(0.0, 5.0)], 20.0, &no_pad());
        assert!(clips.is_empty());
    }
}
