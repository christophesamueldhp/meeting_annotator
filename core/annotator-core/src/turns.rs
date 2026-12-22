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

    let mut clips: Vec<Clip> = merged
        .into_iter()
        .flat_map(|c| split_long(c, speech, effective_max))
        .filter(|c| speech_within(speech, c.start, c.end) >= cfg.min_speech_s)
        .map(|clip| pad_clip(clip, total_s, cfg.pad_s))
        .collect();
    clips.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });
    clips
}

pub fn clips_for_span(start: f64, end: f64, total_s: f64, cfg: &ClipConfig) -> Vec<Clip> {
    let effective_max = cfg.max_len_s - 2.0 * cfg.pad_s;
    assert!(
        effective_max > 0.0,
        "max_len_s must be greater than 2 * pad_s"
    );
    if !total_s.is_finite() || total_s <= 0.0 || start.is_nan() || end.is_nan() {
        return Vec::new();
    }
    let start = start.clamp(0.0, total_s);
    let end = end.clamp(0.0, total_s);
    if end <= start {
        return Vec::new();
    }
    let clip = Clip {
        speaker: 0,
        start,
        end,
    };
    split_equal(clip, effective_max)
        .into_iter()
        .map(|clip| pad_clip(clip, total_s, cfg.pad_s))
        .collect()
}

fn pad_clip(clip: Clip, total_s: f64, pad_s: f64) -> Clip {
    Clip {
        start: (clip.start - pad_s).max(0.0),
        end: (clip.end + pad_s).min(total_s),
        ..clip
    }
}

/// Seconds of VAD speech inside `[start, end]`.
pub fn speech_within(speech: &[Speech], start: f64, end: f64) -> f64 {
    if end <= start {
        return 0.0;
    }
    let first = speech.partition_point(|s| s.end <= start);
    let last = speech.partition_point(|s| s.start < end);
    if first >= last {
        return 0.0;
    }
    speech[first..last]
        .iter()
        .map(|s| (s.end.min(end) - s.start.max(start)).max(0.0))
        .sum()
}

fn split_long(clip: Clip, speech: &[Speech], max_len: f64) -> Vec<Clip> {
    if clip.end - clip.start <= max_len + 1e-6 {
        return vec![clip];
    }
    let first = speech.partition_point(|s| s.end <= clip.start);
    let last = speech.partition_point(|s| s.start < clip.end);
    let inside = if first < last {
        &speech[first..last]
    } else {
        &[]
    };
    let mut best: Option<(f64, f64)> = None;
    let midpoint = (clip.start + clip.end) / 2.0;
    let min_piece = (clip.end - clip.start).min(max_len) / 4.0;
    for pair in inside.windows(2) {
        let (gap_start, gap_end) = (pair[0].end, pair[1].start);
        let point = (gap_start + gap_end) / 2.0;
        let length = gap_end - gap_start;
        let distance = (point - midpoint).abs();
        if length > 0.0
            && point >= clip.start + min_piece
            && point <= clip.end - min_piece
            && best.is_none_or(|(best_distance, _)| distance < best_distance)
        {
            best = Some((distance, point));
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
        None => split_equal(clip, max_len),
    }
}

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

    #[test]
    fn a_turn_cannot_borrow_qualifying_speech_from_its_padding() {
        let config = ClipConfig {
            pad_s: 0.5,
            ..Default::default()
        };
        assert!(
            build_clips(
                &[Turn {
                    speaker: 0,
                    start: 1.0,
                    end: 1.1
                }],
                &[Speech {
                    start: 0.5,
                    end: 0.95
                }],
                2.0,
                &config,
            )
            .is_empty()
        );
    }

    #[test]
    fn picks_a_central_silence_instead_of_a_wider_gap_near_the_edge() {
        let clip = Clip {
            speaker: 0,
            start: 0.0,
            end: 40.0,
        };
        let speech = [
            Speech {
                start: 0.0,
                end: 1.0,
            },
            Speech {
                start: 4.0,
                end: 19.5,
            },
            Speech {
                start: 20.5,
                end: 40.0,
            },
        ];
        let parts = split_long(clip, &speech, 30.0);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].end, 20.0);
        assert_eq!(parts[1].start, 20.0);
    }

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

    #[test]
    fn build_clips_sorts_split_overlapping_turns_chronologically() {
        let speech = [s(0.0, 50.0)];
        let clips = build_clips(&[t(0, 0.0, 50.0), t(1, 5.0, 6.0)], &speech, 50.0, &no_pad());
        assert_eq!(
            spans(&clips),
            vec![(0, 0.0, 25.0), (1, 5.0, 6.0), (0, 25.0, 50.0)]
        );
    }

    #[test]
    fn clips_for_span_returns_empty_on_non_finite_or_non_positive_total() {
        let cfg = ClipConfig::default();
        for total in [0.0, -5.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(clips_for_span(0.0, 1.0, total, &cfg).is_empty(), "{total}");
        }
        assert!(clips_for_span(f64::NAN, 1.0, 10.0, &cfg).is_empty());
        assert!(clips_for_span(0.0, f64::NAN, 10.0, &cfg).is_empty());
    }
}
