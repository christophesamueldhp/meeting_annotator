use crate::filters::word_containment;
use crate::transcript::Segment;

/// A mic segment is echo when at least this share of it overlaps system speech ...
pub const ECHO_MIN_OVERLAP: f64 = 0.5;
/// ... and at least this share of its words appear in the overlapping system text.
pub const ECHO_MIN_SIMILARITY: f64 = 0.6;

/// Drop mic segments that repeat system-audio speech picked up by the microphone (no headphones).
pub fn remove_echo(mic: Vec<Segment>, system: &[Segment]) -> Vec<Segment> {
    mic.into_iter().filter(|m| !is_echo(m, system)).collect()
}

fn is_echo(m: &Segment, system: &[Segment]) -> bool {
    let duration = m.end - m.start;
    if duration <= 0.0 {
        return false;
    }
    let overlapping: Vec<&Segment> = system.iter().filter(|s| s.end > m.start && s.start < m.end).collect();
    let overlap: f64 = overlapping.iter().map(|s| s.end.min(m.end) - s.start.max(m.start)).sum();
    if overlap / duration < ECHO_MIN_OVERLAP {
        return false;
    }
    let system_text: Vec<&str> = overlapping.iter().map(|s| s.text.as_str()).collect();
    word_containment(&m.text, &system_text.join(" ")) >= ECHO_MIN_SIMILARITY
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
        Segment { speaker: speaker.into(), start, end, text: text.into() }
    }

    #[test]
    fn echoed_mic_speech_is_removed() {
        let system = vec![seg("spk0", 5.0, 9.0, "kita mulai rapat hari ini")];
        let mic = vec![seg("Saya", 5.2, 8.8, "kita mulai rapat hari ini"), seg("Saya", 10.0, 12.0, "oke setuju")];
        assert_eq!(remove_echo(mic, &system), vec![seg("Saya", 10.0, 12.0, "oke setuju")]);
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
        let merged = merge(vec![seg("Saya", 3.0, 4.0, "b")], vec![seg("spk0", 1.0, 2.0, "a")]);
        assert_eq!(merged.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), vec!["a", "b"]);
    }
}
