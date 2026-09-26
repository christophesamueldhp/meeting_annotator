use std::collections::HashMap;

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
        Self {
            merge_gap_s: 1.0,
            max_len_s: 30.0,
            pad_s: 0.2,
            min_speech_s: 0.3,
        }
    }
}

/// Merge same-speaker turns separated by short gaps, split clips longer than `max_len_s` minus
/// padding (so the padded clip still fits one Whisper window), pad both sides and drop clips
/// with too little VAD speech. `speech` must be sorted.
pub fn build_clips(turns: &[Turn], speech: &[Speech], total_s: f64, cfg: &ClipConfig) -> Vec<Clip> {
    let effective_max = cfg.max_len_s - 2.0 * cfg.pad_s;
    assert!(
        effective_max > 0.0,
        "max_len_s must be greater than 2 * pad_s"
    );

    let mut sorted = turns.to_vec();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    // Track each speaker's most recently produced clip by index: merge into it when this turn
    // is consecutive (no other speaker's turn came between) and within the gap, or when it
    // overlaps that clip outright (diarization can nest a same-speaker turn inside another).
    // A different speaker's turn in between -- e.g. a backchannel -- must not bridge the merge.
    let mut merged: Vec<Clip> = Vec::new();
    let mut last_by_speaker: HashMap<usize, usize> = HashMap::new();
    for t in sorted {
        if let Some(&idx) = last_by_speaker.get(&t.speaker) {
            let is_consecutive = idx == merged.len() - 1;
            let last_end = merged[idx].end;
            if (is_consecutive && t.start - last_end < cfg.merge_gap_s) || t.start < last_end {
                merged[idx].end = last_end.max(t.end);
                continue;
            }
        }
        merged.push(Clip {
            speaker: t.speaker,
            start: t.start,
            end: t.end,
        });
        last_by_speaker.insert(t.speaker, merged.len() - 1);
    }

    merged
        .into_iter()
        .flat_map(|c| split_long(c, speech, effective_max))
        .map(|c| Clip {
            start: (c.start - cfg.pad_s).max(0.0),
            end: (c.end + cfg.pad_s).min(total_s),
            ..c
        })
        .filter(|c| speech_within(speech, c.start, c.end) >= cfg.min_speech_s)
        .collect()
}

/// Seconds of VAD speech inside `[start, end]`.
pub fn speech_within(speech: &[Speech], start: f64, end: f64) -> f64 {
    speech
        .iter()
        .map(|s| (s.end.min(end) - s.start.max(start)).max(0.0))
        .sum()
}

/// Split at the middle of the longest silence inside the clip (at least 1 s from either edge),
/// or into equal pieces of at most `max_len` when there is none, until every piece fits.
fn split_long(clip: Clip, speech: &[Speech], max_len: f64) -> Vec<Clip> {
    // A small tolerance avoids re-splitting a child whose length rounds a hair above max_len.
    if clip.end - clip.start <= max_len + 1e-6 {
        return vec![clip];
    }
    let inside: Vec<&Speech> = speech
        .iter()
        .filter(|s| s.end > clip.start && s.start < clip.end)
        .collect();
    let mut best: Option<(f64, f64)> = None; // (silence length, split point)
    for pair in inside.windows(2) {
        let (gap_start, gap_end) = (pair[0].end, pair[1].start);
        let point = (gap_start + gap_end) / 2.0;
        let length = gap_end - gap_start;
        if length > 0.0
            && point > clip.start + 1.0
            && point < clip.end - 1.0
            && best.is_none_or(|(l, _)| length > l)
        {
            best = Some((length, point));
        }
    }
    match best {
        Some((_, point)) => {
            let mut out = split_long(Clip { end: point, ..clip }, speech, max_len);
            out.extend(split_long(
                Clip {
                    start: point,
                    ..clip
                },
                speech,
                max_len,
            ));
            out
        }
        // No usable silence: cut directly into equal pieces instead of recursing on a
        // `clip.start + max_len` fallback point, which can float-round to just over max_len
        // and re-split at the same point forever.
        None => split_equal(clip, max_len),
    }
}

/// Split a clip with no usable silence into `ceil(len / max_len)` equal pieces, each `<= max_len`.
fn split_equal(clip: Clip, max_len: f64) -> Vec<Clip> {
    let len = clip.end - clip.start;
    let n = (len / max_len).ceil() as usize;
    let piece = len / n as f64;
    (0..n)
        .map(|i| Clip {
            start: clip.start + piece * i as f64,
            end: if i + 1 == n {
                clip.end
            } else {
                clip.start + piece * (i + 1) as f64
            },
            ..clip
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(speaker: usize, start: f64, end: f64) -> Turn {
        Turn {
            speaker,
            start,
            end,
        }
    }
    fn s(start: f64, end: f64) -> Speech {
        Speech { start, end }
    }
    fn no_pad() -> ClipConfig {
        ClipConfig {
            pad_s: 0.0,
            ..ClipConfig::default()
        }
    }
    fn spans(clips: &[Clip]) -> Vec<(usize, f64, f64)> {
        clips.iter().map(|c| (c.speaker, c.start, c.end)).collect()
    }

    #[test]
    fn merges_same_speaker_across_short_gaps_only() {
        let speech = [s(0.0, 10.0)];
        let clips = build_clips(
            &[t(0, 0.0, 2.0), t(0, 2.5, 4.0), t(1, 4.2, 6.0)],
            &speech,
            10.0,
            &no_pad(),
        );
        assert_eq!(spans(&clips), vec![(0, 0.0, 4.0), (1, 4.2, 6.0)]);
        let clips = build_clips(
            &[t(0, 0.0, 2.0), t(1, 2.2, 3.0), t(0, 3.2, 5.0)],
            &speech,
            10.0,
            &no_pad(),
        );
        assert_eq!(clips.len(), 3);
    }

    #[test]
    fn long_clips_split_at_the_longest_silence() {
        let speech = [s(0.0, 20.0), s(22.0, 45.0), s(45.5, 70.0)];
        let clips = build_clips(&[t(0, 0.0, 70.0)], &speech, 70.0, &no_pad());
        assert_eq!(
            spans(&clips),
            vec![(0, 0.0, 21.0), (0, 21.0, 45.25), (0, 45.25, 70.0)]
        );
    }

    // With the fixed fallback, a clip with no usable silence splits into equal pieces
    // (ceil(65/30) = 3 pieces of 65/3 s each) rather than greedy 30/30/5 s chunks, so there's
    // no tiny tail clip.
    #[test]
    fn long_clips_without_silence_split_at_max_length() {
        let clips = build_clips(&[t(0, 0.0, 65.0)], &[s(0.0, 65.0)], 65.0, &no_pad());
        let piece = 65.0 / 3.0;
        assert_eq!(
            spans(&clips),
            vec![
                (0, 0.0, piece),
                (0, piece, 2.0 * piece),
                (0, 2.0 * piece, 65.0)
            ]
        );
    }

    #[test]
    fn padding_is_clamped_to_the_recording() {
        let clips = build_clips(
            &[t(0, 0.1, 3.0)],
            &[s(0.1, 3.0)],
            3.1,
            &ClipConfig::default(),
        );
        assert_eq!(spans(&clips), vec![(0, 0.0, 3.1)]);
    }

    #[test]
    fn clips_without_speech_are_dropped() {
        let clips = build_clips(&[t(0, 10.0, 11.0)], &[s(0.0, 5.0)], 20.0, &no_pad());
        assert!(clips.is_empty());
    }

    // Regression: for a start like 2.023, `start + max_len` rounds to 30.000000000000004,
    // so the old fallback split point recreated a child that was still (barely) over max_len
    // and re-split at the same point forever. With the old code, this test crashes the test
    // binary with a stack overflow instead of failing an assertion.
    #[test]
    fn split_terminates_at_a_float_boundary_that_overflowed_the_old_fallback() {
        let clips = build_clips(
            &[t(0, 2.023, 62.0)],
            &[s(2.023, 62.0)],
            70.0,
            &ClipConfig::default(),
        );
        assert!(clips.iter().all(|c| c.end - c.start <= 30.0 + 1e-6));
    }

    // Regression: padding was applied after splitting at max_len_s, so a padded clip could
    // reach max_len_s + 2*pad_s (30.4 s) -- more than one Whisper window.
    #[test]
    fn padded_clips_fit_within_one_whisper_window() {
        let clips = build_clips(
            &[t(0, 0.0, 65.0)],
            &[s(0.0, 65.0)],
            65.0,
            &ClipConfig::default(),
        );
        assert!(clips.iter().all(|c| c.end - c.start <= 30.0));
    }

    // Regression: merging only checked merged.last(), so an interrupting different-speaker
    // turn broke the merge and the same speaker got two overlapping clips.
    #[test]
    fn merge_considers_the_speakers_last_clip_not_just_the_previous_turn() {
        let speech = [s(0.0, 12.0)];
        let clips = build_clips(
            &[t(0, 0.0, 10.0), t(1, 5.0, 6.0), t(0, 8.0, 12.0)],
            &speech,
            12.0,
            &no_pad(),
        );
        assert_eq!(spans(&clips), vec![(0, 0.0, 12.0), (1, 5.0, 6.0)]);
    }

    #[test]
    #[should_panic(expected = "max_len_s")]
    fn effective_max_len_is_guarded() {
        let cfg = ClipConfig {
            max_len_s: 0.4,
            pad_s: 0.2,
            ..ClipConfig::default()
        };
        build_clips(&[t(0, 0.0, 1.0)], &[s(0.0, 1.0)], 1.0, &cfg);
    }

    // Regression: merging must only bridge *consecutive* same-speaker turns (or ones that
    // truly overlap). A different speaker's backchannel between two A turns must not glue
    // them into one clip -- that would transcribe the backchannel's time range twice.
    #[test]
    fn merge_does_not_bridge_a_different_speakers_backchannel() {
        let speech = [s(0.0, 5.0)];
        let clips = build_clips(
            &[t(0, 0.0, 2.0), t(1, 2.1, 2.6), t(0, 2.8, 5.0)],
            &speech,
            5.0,
            &no_pad(),
        );
        assert_eq!(clips.len(), 3);
    }
}
