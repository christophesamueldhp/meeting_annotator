use crate::filters::{bigram_containment_words, normalize_words};
use crate::transcript::Segment;

/// A mic segment is echo when at least this share of it overlaps system speech ...
pub const ECHO_MIN_OVERLAP: f64 = 0.5;
/// ... and at least this share of its word bigrams appear in the overlapping system text.
pub const ECHO_MIN_SIMILARITY: f64 = 0.6;
/// Mic segments shorter than this many words are never treated as echo: bigram evidence is too
/// weak to trust, and keeping a short duplicate is cheaper than losing the owner's real words.
pub const ECHO_MIN_WORDS: usize = 3;

/// Drop mic segments that repeat system-audio speech picked up by the microphone (no headphones).
pub fn remove_echo(mic: Vec<Segment>, system: &[Segment]) -> Vec<Segment> {
    mic.into_iter().filter(|m| !is_echo(m, system)).collect()
}

fn is_echo(m: &Segment, system: &[Segment]) -> bool {
    let duration = m.end - m.start;
    if duration <= 0.0 {
        return false;
    }
    let mic_words = normalize_words(&m.text);
    if mic_words.len() < ECHO_MIN_WORDS {
        return false;
    }
    let mut overlapping: Vec<&Segment> = system
        .iter()
        .filter(|s| !s.failed && s.end > m.start && s.start < m.end)
        .collect();
    if overlap_share(m, &overlapping) < ECHO_MIN_OVERLAP {
        return false;
    }
    overlapping.sort_by(|a, b| a.start.total_cmp(&b.start));
    let system_text: Vec<&str> = overlapping.iter().map(|s| s.text.as_str()).collect();
    bigram_containment_words(&mic_words, &system_text.join(" ")) >= ECHO_MIN_SIMILARITY
}

fn overlap_share(m: &Segment, overlapping: &[&Segment]) -> f64 {
    let duration = m.end - m.start;
    let mut intervals: Vec<(f64, f64)> = overlapping
        .iter()
        .map(|s| (s.start.max(m.start), s.end.min(m.end)))
        .collect();
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut covered = 0.0;
    let mut current: Option<(f64, f64)> = None;
    for (start, end) in intervals {
        current = Some(match current {
            Some((cs, ce)) if start <= ce => (cs, ce.max(end)),
            Some((cs, ce)) => {
                covered += ce - cs;
                (start, end)
            }
            None => (start, end),
        });
    }
    if let Some((cs, ce)) = current {
        covered += ce - cs;
    }
    covered / duration
}

/// All segments of both tracks in time order (stable for equal start times).
pub fn merge(mut a: Vec<Segment>, b: Vec<Segment>) -> Vec<Segment> {
    a.extend(b);
    a.sort_by(|x, y| x.start.total_cmp(&y.start));
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(speaker: &str, start: f64, end: f64, text: &str) -> Segment {
        Segment {
            speaker: speaker.into(),
            start,
            end,
            text: text.into(),
            failed: false,
        }
    }

    #[test]
    fn echoed_mic_speech_is_removed() {
        let system = vec![seg("spk0", 5.0, 9.0, "kita mulai rapat hari ini")];
        let mic = vec![
            seg("Saya", 5.2, 8.8, "kita mulai rapat hari ini"),
            seg("Saya", 10.0, 12.0, "oke setuju"),
        ];
        assert_eq!(
            remove_echo(mic, &system),
            vec![seg("Saya", 10.0, 12.0, "oke setuju")]
        );
    }

    #[test]
    fn a_failed_system_clip_does_not_contribute_echo_evidence() {
        let mic = seg("Saya", 5.0, 9.0, "kita mulai rapat hari ini");
        let system = Segment {
            failed: true,
            ..seg("spk0", 5.0, 9.0, &mic.text)
        };
        assert_eq!(remove_echo(vec![mic.clone()], &[system]), vec![mic]);
    }

    #[test]
    fn overlapping_but_different_speech_is_kept() {
        let system = vec![seg("spk0", 5.0, 9.0, "kita mulai rapat hari ini")];
        let mic = vec![seg("Saya", 5.0, 9.0, "maaf saya potong sebentar")];
        assert_eq!(remove_echo(mic.clone(), &system), mic);
    }

    #[test]
    fn same_text_at_another_time_is_kept() {
        let system = vec![seg("spk0", 0.0, 2.0, "oke")];
        let mic = vec![seg("Saya", 10.0, 12.0, "oke")];
        assert_eq!(remove_echo(mic.clone(), &system), mic);
    }

    #[test]
    fn merge_sorts_by_start_time() {
        let merged = merge(
            vec![seg("Saya", 3.0, 4.0, "b")],
            vec![seg("spk0", 1.0, 2.0, "a")],
        );
        assert_eq!(
            merged.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            vec!["a", "b"]
        );
    }

    #[test]
    fn crosstalk_over_a_long_system_clip_is_kept() {
        let system = vec![seg(
            "spk0",
            0.0,
            30.0,
            "jadi menurut saya kita harus setuju dengan rencana itu karena begitu",
        )];
        let mic = vec![seg("Saya", 10.0, 12.0, "saya setuju dengan itu")];
        assert_eq!(remove_echo(mic.clone(), &system), mic);
    }

    #[test]
    fn partial_echo_is_removed() {
        let system = vec![seg(
            "spk0",
            5.0,
            9.0,
            "baik kita mulai rapat hari ini ya teman teman",
        )];
        let mic = vec![seg("Saya", 5.2, 8.8, "kita mulai rapat hari ini")];
        assert_eq!(remove_echo(mic, &system), vec![]);
    }

    #[test]
    fn echo_detection_sorts_out_of_order_system_segments() {
        let system = vec![
            seg("spk0", 7.0, 9.0, "rapat"),
            seg("spk0", 5.0, 7.0, "kita mulai"),
        ];
        let mic = vec![seg("Saya", 5.0, 9.0, "kita mulai rapat")];
        assert_eq!(remove_echo(mic, &system), vec![]);
    }

    #[test]
    fn echo_spanning_two_system_segments_is_removed() {
        let system = vec![
            seg("spk0", 5.0, 7.0, "kita mulai"),
            seg("spk0", 7.0, 9.0, "rapat hari ini"),
        ];
        let mic = vec![seg("Saya", 5.0, 9.0, "kita mulai rapat hari ini")];
        assert_eq!(remove_echo(mic, &system), vec![]);
    }

    #[test]
    fn zero_length_mic_segment_is_kept() {
        let system = vec![seg("spk0", 5.0, 9.0, "kita mulai rapat hari ini")];
        let mic = vec![seg("Saya", 5.0, 5.0, "kita mulai rapat hari ini")];
        assert_eq!(remove_echo(mic.clone(), &system), mic);
    }
}
