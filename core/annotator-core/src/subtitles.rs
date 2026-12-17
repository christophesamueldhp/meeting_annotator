use std::collections::{BTreeMap, HashMap};

use crate::transcript::{AudioInfo, EngineInfo, SCHEMA_VERSION, Segment, Transcript};

#[derive(Debug, Clone, Copy)]
pub enum SubtitleFormat {
    WebVtt,
    SubRip,
}

#[derive(Debug, PartialEq)]
pub struct ParsedSubtitles {
    pub transcript: Transcript,
    pub speaker_names: BTreeMap<String, String>,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    #[error("Expected a WEBVTT header at the start of the file.")]
    MissingHeader,
    #[error("No readable subtitle cues were found.")]
    NoCues,
}

pub fn parse(input: &str, format: SubtitleFormat) -> Result<ParsedSubtitles, ParseError> {
    let mut lines = input.trim_start_matches('\u{feff}').lines();
    if matches!(format, SubtitleFormat::WebVtt) {
        let header = lines.next().unwrap_or_default();
        if header.split_ascii_whitespace().next() != Some("WEBVTT") {
            return Err(ParseError::MissingHeader);
        }
        for line in lines.by_ref() {
            if line.trim().is_empty() {
                break;
            }
        }
    }
    let mut cues = Vec::new();
    while let Some(first) = lines.by_ref().find(|line| !line.trim().is_empty()) {
        let mut block = lines.by_ref().take_while(|line| !line.trim().is_empty());
        let first = first.trim();
        if matches!(format, SubtitleFormat::WebVtt)
            && matches!(
                first.split_ascii_whitespace().next(),
                Some("NOTE" | "STYLE" | "REGION")
            )
        {
            block.for_each(drop);
            continue;
        }
        let timing = if first.contains("-->") {
            timings(first)
        } else {
            block.next().and_then(timings)
        };
        let caption = block.collect::<Vec<_>>().join("\n");
        if let Some((start, end)) = timing {
            for (speaker, text) in caption_parts(&caption) {
                cues.push((start, end, speaker, text));
            }
        }
    }
    if cues.is_empty() {
        return Err(ParseError::NoCues);
    }

    cues.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut labels = HashMap::new();
    let mut speaker_names = BTreeMap::new();
    let first_named = usize::from(cues.iter().any(|cue| cue.2.is_none()));
    let segments: Vec<_> = cues
        .into_iter()
        .map(|(start, end, name, text)| {
            let speaker = match name {
                Some(name) => {
                    let number = labels.len() + first_named;
                    labels
                        .entry(name)
                        .or_insert_with_key(|name| {
                            let label = format!("SPEAKER_{number:02}");
                            speaker_names.insert(label.clone(), name.clone());
                            label
                        })
                        .clone()
                }
                None => "SPEAKER_00".into(),
            };
            Segment {
                speaker,
                start,
                end,
                text,
                failed: false,
            }
        })
        .collect();
    let duration_s = segments
        .iter()
        .map(|segment| segment.end)
        .fold(0.0, f64::max);
    Ok(ParsedSubtitles {
        transcript: Transcript {
            version: SCHEMA_VERSION,
            audio: AudioInfo {
                inputs: Vec::new(),
                duration_s,
            },
            engine: EngineInfo {
                asr: "imported".into(),
                diarizer: "subtitles".into(),
            },
            segments,
        },
        speaker_names,
    })
}

fn timings(line: &str) -> Option<(f64, f64)> {
    let (start, rest) = line.split_once("-->")?;
    let start = timestamp(start.trim())?;
    let end = timestamp(rest.split_ascii_whitespace().next()?)?;
    (end >= start).then_some((start, end))
}

fn timestamp(value: &str) -> Option<f64> {
    fn digits(value: &str, min: usize) -> Option<u64> {
        (value.len() >= min && value.bytes().all(|b| b.is_ascii_digit()))
            .then(|| value.parse().ok())
            .flatten()
    }
    let (whole, fraction) = value.split_once(['.', ','])?;
    let (prefix, seconds) = whole.rsplit_once(':')?;
    let (hours, minutes) = match prefix.split_once(':') {
        Some((hours, minutes)) => (digits(hours, 1)?, minutes),
        None => (0, prefix),
    };
    if minutes.len() != 2 || seconds.len() != 2 || !(1..=3).contains(&fraction.len()) {
        return None;
    }
    let minutes = digits(minutes, 2)?;
    let seconds = digits(seconds, 2)?;
    let frac = digits(fraction, 1)?;
    let millis = match fraction.len() {
        1 => frac * 100,
        2 => frac * 10,
        3 => frac,
        _ => return None,
    };
    if minutes >= 60 || seconds >= 60 {
        return None;
    }
    let whole_seconds = hours
        .checked_mul(3600)?
        .checked_add(minutes * 60 + seconds)?;
    Some(whole_seconds as f64 + millis as f64 / 1000.0)
}

fn caption_parts(caption: &str) -> Vec<(Option<String>, String)> {
    let mut parts = Vec::new();
    let mut speaker = None;
    let mut text = String::new();
    let mut rest = caption;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open]);
        rest = &rest[open + 1..];
        let Some(close) = rest
            .find(['>', '<'])
            .filter(|&end| rest.as_bytes()[end] == b'>')
        else {
            text.push('<');
            continue;
        };
        let tag = &rest[..close];
        rest = &rest[close + 1..];
        let (kind, argument) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        match kind
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "v" => {
                push_caption(&mut parts, speaker.take(), &mut text);
                let name = clean_text(argument);
                speaker = (!name.is_empty()).then_some(name);
            }
            "/v" => {
                push_caption(&mut parts, speaker.take(), &mut text);
            }
            "i" | "/i" | "b" | "/b" | "u" | "/u" | "c" | "/c" | "lang" | "/lang" | "ruby"
            | "/ruby" | "rt" | "/rt" | "font" | "/font" => {}
            "br" | "br/" | "/br" => text.push('\n'),
            _ if timestamp(tag).is_some() => {}
            _ => {
                text.push('<');
                text.push_str(tag);
                text.push('>');
            }
        }
    }
    text.push_str(rest);
    push_caption(&mut parts, speaker, &mut text);
    parts
}

fn speaker_prefix(text: &str) -> Option<(&str, &str)> {
    text.split_once(':').filter(|(name, body)| {
        !body.trim().is_empty()
            && body.starts_with(' ')
            && name.chars().next().is_some_and(char::is_alphabetic)
            && name.chars().count() <= 50
            && name.split_whitespace().count() <= 6
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '\'' | '’' | '_'))
    })
}

fn push_caption(
    parts: &mut Vec<(Option<String>, String)>,
    speaker: Option<String>,
    buffer: &mut String,
) {
    if speaker.is_some() {
        let text = clean_text(buffer);
        buffer.clear();
        if !text.is_empty() {
            parts.push((speaker, text));
        }
        return;
    }
    let mut pushed = false;
    for line in buffer.split('\n') {
        let cleaned = clean_text(line);
        if cleaned.is_empty() {
            continue;
        }
        if let Some((name, body)) = speaker_prefix(&cleaned) {
            parts.push((
                Some(name.trim_end().to_owned()),
                body.trim_start().to_owned(),
            ));
            pushed = true;
        } else if pushed && let Some((_, previous)) = parts.last_mut() {
            previous.push(' ');
            previous.push_str(&cleaned);
        } else {
            parts.push((None, cleaned));
            pushed = true;
        }
    }
    buffer.clear();
}

fn clean_text(text: &str) -> String {
    let mut decoded = String::new();
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('&') {
        decoded.push_str(before);
        let entity = tail.as_bytes().iter().take(16).position(|&b| b == b';');
        if let Some(end) = entity
            && let Some(ch) = decode_entity(&tail[..end])
        {
            decoded.push(ch);
            rest = &tail[end + 1..];
        } else {
            decoded.push('&');
            rest = tail;
        }
    }
    decoded.push_str(rest);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "lrm" => Some('\u{200e}'),
        "rlm" => Some('\u{200f}'),
        _ => {
            let number = entity.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code).filter(|&ch| ch != '\0')
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues(parsed: &ParsedSubtitles) -> Vec<(&str, f64, f64, &str)> {
        parsed
            .transcript
            .segments
            .iter()
            .map(|s| (s.speaker.as_str(), s.start, s.end, s.text.as_str()))
            .collect()
    }

    #[test]
    fn webvtt_metadata_voice_classes_and_multiple_speakers() {
        let parsed = parse(
            "\u{feff}WEBVTT - Teams transcription\r\nKind: captions\r\n\r\n\
             NOTE internal metadata\r\n00:00.000 --> 00:51.750\r\nIgnore this\r\n\r\n\
             STYLE\r\n::cue { color: red }\r\n\r\n\
             REGION\r\nid:subtitles\r\n\r\n\
             6aa902f9/1-0\r\n00:00:01.125 --> 00:03.250 align:start position:10%\r\n\
             <v Dina Wijaya>Ready for <c.accent>internal</c>\r\nreview.</v>\r\n\r\n\
             00:03.500 --> 00:05.000\r\n<v.voice Rafi &amp; Co>Thanks. <v Dina Wijaya>Okay.",
            SubtitleFormat::WebVtt,
        )
        .unwrap();
        assert_eq!(
            parsed.speaker_names,
            BTreeMap::from([
                ("SPEAKER_00".into(), "Dina Wijaya".into()),
                ("SPEAKER_01".into(), "Rafi & Co".into()),
            ])
        );
        assert_eq!(
            cues(&parsed),
            [
                ("SPEAKER_00", 1.125, 3.25, "Ready for internal review."),
                ("SPEAKER_01", 3.5, 5.0, "Thanks."),
                ("SPEAKER_00", 3.5, 5.0, "Okay."),
            ]
        );
        assert_eq!(parsed.transcript.audio.duration_s, 5.0);
        assert!(parsed.transcript.audio.inputs.is_empty());
    }

    #[test]
    fn uppercase_subrip_tags_are_removed() {
        let parsed = parse(
            "1\n00:00:01,000 --> 00:00:02,000\n<FONT color=\"red\"><I>Halo</I><BR><B>Dina</B></FONT>",
            SubtitleFormat::SubRip,
        ).unwrap();
        assert_eq!(parsed.transcript.segments[0].text, "Halo Dina");
    }

    #[test]
    fn subrip_decodes_entities_and_keeps_timestamps_and_urls_in_the_text() {
        let parsed = parse(
            r#"1
01:00:02,500 --> 01:00:09.125
<i>Rafi Pratama:</i> <b>Send &quot;A &amp; B&quot;</b>
<u>at 10:30</u>&nbsp;via https://example.invalid &#39; &#x41; &#65; &lt;tag&gt;.

2
00:00:01,000 --> 00:00:02,000
10:30 is fine.

3
00:00:02,000 --> 00:00:03,000
https://example.invalid

4
00:00:03,000 --> 00:00:04,000
A prefix that is clearly much too long to plausibly be a name: keep it.

5
00:00:09,000 --> 00:00:08,000
Skip reversed cues.

6
00:00:08,000 --> 00:00:09,000
<u>&nbsp;</u>"#,
            SubtitleFormat::SubRip,
        )
        .unwrap();
        assert_eq!(
            parsed.speaker_names,
            BTreeMap::from([("SPEAKER_01".into(), "Rafi Pratama".into())])
        );
        assert_eq!(
            cues(&parsed),
            [
                ("SPEAKER_00", 1.0, 2.0, "10:30 is fine."),
                ("SPEAKER_00", 2.0, 3.0, "https://example.invalid"),
                (
                    "SPEAKER_00",
                    3.0,
                    4.0,
                    "A prefix that is clearly much too long to plausibly be a name: keep it."
                ),
                (
                    "SPEAKER_01",
                    3602.5,
                    3609.125,
                    "Send \"A & B\" at 10:30 via https://example.invalid ' A A <tag>."
                ),
            ]
        );
        assert_eq!(parsed.transcript.audio.duration_s, 3609.125);
    }

    #[test]
    fn ignores_bad_timing_and_rejects_empty_or_unreadable_files() {
        for input in [
            "",
            "1\n00:00:61,000 --> 00:00:62,000\nOut of range",
            "1\n00:00:01,000 --> invalid\nMalformed",
            "1\n00:00:01,000 --> 00:00:02,000\n<i></i>",
            "1\n99999999999999999999:00:00,000 --> 00:00:02,000\nOverflow",
        ] {
            assert_eq!(
                parse(input, SubtitleFormat::SubRip),
                Err(ParseError::NoCues)
            );
        }
        assert_eq!(
            parse("not vtt", SubtitleFormat::WebVtt),
            Err(ParseError::MissingHeader)
        );
        assert_eq!(
            parse("WEBVTT\n\nNOTE this is not a cue\n", SubtitleFormat::WebVtt),
            Err(ParseError::NoCues)
        );
        let anonymous = parse(
            "0\n00:00:00,000 --> 00:00:00,000\nHello",
            SubtitleFormat::SubRip,
        )
        .unwrap();
        assert!(anonymous.speaker_names.is_empty());
        assert_eq!(cues(&anonymous), [("SPEAKER_00", 0.0, 0.0, "Hello")]);
    }

    #[test]
    fn parses_short_hours_fractional_digits_multiline_speakers_and_chronological_labels() {
        let parsed = parse(
            "1\n1:02:03,5 --> 1:02:04,25\nBudi: Kedua.\n\n\
             2\n0:00:01.2 --> 0:00:03.75\nDina: Halo semua,\nmari mulai.\nBudi: Siap!\n",
            SubtitleFormat::SubRip,
        )
        .unwrap();
        assert_eq!(
            parsed.speaker_names,
            BTreeMap::from([
                ("SPEAKER_00".into(), "Dina".into()),
                ("SPEAKER_01".into(), "Budi".into()),
            ])
        );
        assert_eq!(
            cues(&parsed),
            [
                ("SPEAKER_00", 1.2, 3.75, "Halo semua, mari mulai."),
                ("SPEAKER_01", 1.2, 3.75, "Siap!"),
                ("SPEAKER_01", 3723.5, 3724.25, "Kedua."),
            ]
        );
    }
}
