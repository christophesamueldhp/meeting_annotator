use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;

/// Text of a clip that could not be transcribed, so the gap shows wherever the text is shown.
pub const FAILED_CLIP_TEXT: &str = "[not transcribed]";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub speaker: String,
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// The clip could not be transcribed; `text` is `FAILED_CLIP_TEXT` until someone edits it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
}

impl Segment {
    pub fn failed(speaker: String, start: f64, end: f64) -> Self {
        Self {
            speaker,
            start,
            end,
            text: FAILED_CLIP_TEXT.into(),
            failed: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioInfo {
    pub inputs: Vec<String>,
    pub duration_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EngineInfo {
    pub asr: String,
    pub diarizer: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub version: u32,
    pub audio: AudioInfo,
    pub engine: EngineInfo,
    pub segments: Vec<Segment>,
}

impl Transcript {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("transcript is always serializable")
    }

    pub fn from_json(text: &str) -> serde_json::Result<Self> {
        serde_json::from_str(text)
    }

    /// Consecutive segments of the same speaker are grouped under one heading.
    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        let mut current: Option<&str> = None;
        for seg in &self.segments {
            if current != Some(seg.speaker.as_str()) {
                if current.is_some() {
                    out.push_str("\n\n");
                }
                out.push_str(&format!(
                    "**{}** [{}]\n\n",
                    seg.speaker,
                    format_timestamp(seg.start)
                ));
                current = Some(seg.speaker.as_str());
            } else {
                out.push(' ');
            }
            out.push_str(seg.text.trim());
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out
    }
}

pub fn format_timestamp(seconds: f64) -> String {
    let total = seconds.max(0.0) as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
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

    fn transcript(segments: Vec<Segment>) -> Transcript {
        Transcript {
            version: SCHEMA_VERSION,
            audio: AudioInfo {
                inputs: vec!["m.wav".into()],
                duration_s: 10.0,
            },
            engine: EngineInfo {
                asr: "local:x".into(),
                diarizer: "sherpa:y".into(),
            },
            segments,
        }
    }

    #[test]
    fn timestamps() {
        assert_eq!(format_timestamp(0.0), "00:00");
        assert_eq!(format_timestamp(61.9), "01:01");
        assert_eq!(format_timestamp(3725.0), "1:02:05");
    }

    #[test]
    fn markdown_groups_consecutive_speakers() {
        let t = transcript(vec![
            seg("Saya", 0.0, 1.0, "Halo."),
            seg("Saya", 1.0, 2.0, " Apa kabar?"),
            seg("spk0", 2.5, 4.0, "Baik."),
        ]);
        assert_eq!(
            t.to_markdown(),
            "**Saya** [00:00]\n\nHalo. Apa kabar?\n\n**spk0** [00:02]\n\nBaik.\n"
        );
    }

    #[test]
    fn json_has_schema_fields_and_roundtrips() {
        let t = transcript(vec![seg("spk0", 1.2, 5.8, "halo")]);
        let v: serde_json::Value = serde_json::from_str(&t.to_json()).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(v["segments"][0]["speaker"], "spk0");
        assert_eq!(v["engine"]["asr"], "local:x");
        let back: Transcript = serde_json::from_str(&t.to_json()).unwrap();
        assert_eq!(back, t);
    }

    #[test]
    fn only_failed_segments_carry_the_failed_flag_in_json() {
        let t = transcript(vec![
            seg("spk0", 0.0, 1.0, "halo"),
            Segment::failed("spk0".into(), 1.0, 2.0),
        ]);
        let v: serde_json::Value = serde_json::from_str(&t.to_json()).unwrap();
        assert!(v["segments"][0].get("failed").is_none());
        assert_eq!(v["segments"][1]["failed"], true);
        assert_eq!(Transcript::from_json(&t.to_json()).unwrap(), t);
        assert_eq!(
            t.to_markdown(),
            "**spk0** [00:00]\n\nhalo [not transcribed]\n"
        );
    }

    #[test]
    fn json_roundtrips() {
        let t = transcript(vec![seg("spk0", 0.0, 1.0, "halo")]);
        assert_eq!(Transcript::from_json(&t.to_json()).unwrap(), t);
    }
}
