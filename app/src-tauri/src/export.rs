use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use annotator_core::transcript::{Transcript, format_timestamp};
use annotator_core::{audio, notes::Notes};
use anyhow::{Context, Result, anyhow, ensure};
use docx_rs::{Docx, Paragraph, Run};
use serde::Deserialize;

use crate::inbox;
use crate::library::{AnnotationTag, Library, MeetingAnnotations, Meta, Status, named};

mod html;
mod ics;

pub fn export_segment_clip(lib: &Library, id: &str, index: usize, path: &Path) -> Result<()> {
    let meta = lib.load(id)?;
    ensure!(
        meta.status != Status::Recording,
        "This meeting is still recording."
    );
    ensure!(
        meta.audio_deleted_at.is_none(),
        "This meeting's audio was deleted."
    );
    ensure!(
        !meta.audio_file.is_empty(),
        "This meeting was imported without audio."
    );
    let playback = lib.playback_path(&meta);
    ensure!(playback.is_file(), "This meeting's audio file is missing.");
    let transcript = lib
        .load_transcript(id)?
        .context("This meeting has no transcript yet.")?;
    let segment = transcript
        .segments
        .get(index)
        .context("This transcript segment no longer exists.")?;
    export_audio_clip(&playback, segment.start, segment.end, path)
}

pub fn export_audio_clip(source: &Path, start_s: f64, end_s: f64, path: &Path) -> Result<()> {
    const PADDING_S: f64 = 0.35;
    ensure!(
        start_s.is_finite() && end_s.is_finite() && start_s >= 0.0 && end_s > start_s,
        "This transcript segment has an invalid time range."
    );
    let (samples, sample_rate) = audio::decode_mono(source)?;
    let rate = f64::from(sample_rate);
    let duration_s = samples.len() as f64 / rate;
    ensure!(
        start_s < duration_s,
        "This segment is outside the meeting audio."
    );
    let start = ((start_s - PADDING_S).max(0.0) * rate).floor() as usize;
    let end = (((end_s + PADDING_S).min(duration_s) * rate).ceil() as usize).min(samples.len());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    write_atomic(path, |file| {
        let mut wav = hound::WavWriter::new(file, spec)?;
        for &sample in &samples[start..end] {
            wav.write_sample((sample.clamp(-1.0, 1.0) * 32768.0).round() as i16)?;
        }
        wav.finalize()?;
        Ok(())
    })
    .with_context(|| format!("write {}", path.display()))
}

pub fn export_action_items(
    lib: &Library,
    meeting_id: Option<&str>,
    now: u64,
    path: &Path,
) -> Result<usize> {
    let items: Vec<_> = inbox::list_action_items(lib)?
        .into_iter()
        .filter(|item| !item.completed && meeting_id.is_none_or(|id| id == item.meeting_id))
        .collect();
    ensure!(!items.is_empty(), "No open action items to export.");
    let calendar = ics::calendar(&items, now)?;
    write_atomic(path, |file| Ok(file.write_all(calendar.as_bytes())?))
        .with_context(|| format!("write {}", path.display()))?;
    Ok(items.len())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Markdown,
    Json,
    Docx,
    Html,
}

pub fn export(
    meta: &Meta,
    t: &Transcript,
    notes: Option<&Notes>,
    annotations: &MeetingAnnotations,
    format: Format,
    path: &Path,
) -> Result<()> {
    let named_transcript = (format != Format::Html).then(|| named(meta, t));
    let t = named_transcript.as_ref().unwrap_or(t);
    write_atomic(path, |file| match format {
        Format::Markdown => {
            let scratchpad = annotations.scratchpad.trim_end();
            let highlights = highlights(t, annotations);
            writeln!(file, "# {}\n", meta.title)?;
            if let Some(n) = notes {
                writeln!(file, "{}", n.to_markdown())?;
            }
            if !scratchpad.is_empty() {
                writeln!(file, "## Scratchpad\n\n{scratchpad}\n")?;
            }
            if !highlights.is_empty() {
                writeln!(file, "## Highlights & Markers\n")?;
                for line in &highlights {
                    writeln!(file, "- {line}")?;
                }
                writeln!(file)?;
            }
            if notes.is_some() || !scratchpad.is_empty() || !highlights.is_empty() {
                writeln!(file, "## Transcript\n")?;
            }
            write!(file, "{}", t.to_markdown())?;
            Ok(())
        }
        Format::Json => {
            let mut v = serde_json::to_value(t)?;
            if !meta.tags.is_empty() {
                v["tags"] = serde_json::to_value(&meta.tags)?;
            }
            if let Some(n) = notes {
                v["notes"] = serde_json::to_value(n)?;
            }
            if !annotations.is_empty() {
                v["annotations"] = serde_json::to_value(annotations)?;
            }
            serde_json::to_writer_pretty(file, &v)?;
            Ok(())
        }
        Format::Docx => Ok(docx(&meta.title, t, notes, annotations)
            .build()
            .pack(file)?),
        Format::Html => html::write(file, meta, t, notes, annotations),
    })
    .with_context(|| format!("write {}", path.display()))
}

struct Highlight {
    time: f64,
    created_at: u64,
    tag: AnnotationTag,
    text: String,
    segment: Option<usize>,
}

fn highlight_entries(t: &Transcript, annotations: &MeetingAnnotations) -> Vec<Highlight> {
    let mut entries = Vec::with_capacity(annotations.mark_count());
    for marker in &annotations.live_markers {
        entries.push(Highlight {
            time: marker.time,
            created_at: marker.created_at,
            tag: marker.tag,
            text: marker.label.clone(),
            segment: None,
        });
    }
    for bookmark in &annotations.bookmarks {
        let segment = t
            .segments
            .get(bookmark.segment_index)
            .filter(|s| (s.start - bookmark.start).abs() < 0.001);
        let mut text = match segment.map(|s| s.text.trim()) {
            Some(quote) if !quote.is_empty() => format!("“{quote}”"),
            _ => String::new(),
        };
        if !bookmark.note.trim().is_empty() {
            if !text.is_empty() {
                text.push_str(" — ");
            }
            text.push_str(bookmark.note.trim());
        }
        entries.push(Highlight {
            time: bookmark.start,
            created_at: bookmark.created_at,
            tag: bookmark.tag,
            text,
            segment: segment.map(|_| bookmark.segment_index),
        });
    }
    entries.sort_by(|a, b| {
        a.time
            .total_cmp(&b.time)
            .then(a.created_at.cmp(&b.created_at))
    });
    entries
}

fn tag_name(tag: AnnotationTag) -> &'static str {
    match tag {
        AnnotationTag::Key => "Key",
        AnnotationTag::Decision => "Decision",
        AnnotationTag::Action => "Action",
        AnnotationTag::Question => "Question",
    }
}

fn highlights(t: &Transcript, annotations: &MeetingAnnotations) -> Vec<String> {
    let entries = highlight_entries(t, annotations);
    entries
        .into_iter()
        .map(|entry| {
            let mut line = format!("[{}] {}", format_timestamp(entry.time), tag_name(entry.tag));
            let text = entry.text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !text.is_empty() {
                line.push_str(": ");
                line.push_str(&text);
            }
            line
        })
        .collect()
}

fn write_atomic(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| anyhow!("missing export filename"))?;
    let (tmp, mut file) = loop {
        let mut tmp_name = name.to_os_string();
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        tmp_name.push(format!(".{}.{next}.tmp", std::process::id()));
        let tmp = path.with_file_name(tmp_name);
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => break (tmp, file),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let result = (|| {
        write(&mut file)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn heading(text: &str) -> Paragraph {
    Paragraph::new().add_run(Run::new().add_text(text).bold().size(26))
}

fn bullet(text: &str) -> Paragraph {
    Paragraph::new().add_run(Run::new().add_text(format!("• {text}")))
}

fn notes_paragraphs(mut doc: Docx, n: &Notes) -> Docx {
    let [summary, decisions, actions, topics] = n.headings();
    doc = doc
        .add_paragraph(heading(summary))
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text(n.summary.trim())));
    if !n.decisions.is_empty() {
        doc = doc.add_paragraph(heading(decisions));
        for d in &n.decisions {
            doc = doc.add_paragraph(bullet(d));
        }
    }
    if !n.action_items.is_empty() {
        doc = doc.add_paragraph(heading(actions));
        for a in &n.action_items {
            doc = doc.add_paragraph(bullet(&a.line()));
        }
    }
    if !n.topics.is_empty() {
        doc = doc.add_paragraph(heading(topics));
        for t in &n.topics {
            doc = doc.add_paragraph(Paragraph::new().add_run(Run::new().add_text(&t.title).bold()));
            for p in &t.points {
                doc = doc.add_paragraph(bullet(p));
            }
        }
    }
    doc
}

fn docx(
    title: &str,
    t: &Transcript,
    notes: Option<&Notes>,
    annotations: &MeetingAnnotations,
) -> Docx {
    let mut doc = Docx::new()
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text(title).bold().size(32)));
    if let Some(n) = notes {
        doc = notes_paragraphs(doc, n);
    }
    let scratchpad = annotations.scratchpad.trim_end();
    if !scratchpad.is_empty() {
        doc = doc.add_paragraph(heading("Scratchpad"));
        for line in scratchpad.lines() {
            doc = doc.add_paragraph(Paragraph::new().add_run(Run::new().add_text(line)));
        }
    }
    let highlights = highlights(t, annotations);
    if !highlights.is_empty() {
        doc = doc.add_paragraph(heading("Highlights & Markers"));
        for line in &highlights {
            doc = doc.add_paragraph(bullet(line));
        }
    }
    if notes.is_some() || !scratchpad.is_empty() || !highlights.is_empty() {
        doc = doc.add_paragraph(heading("Transcript"));
    }
    let mut i = 0;
    while i < t.segments.len() {
        let first = &t.segments[i];
        let mut texts = Vec::new();
        while i < t.segments.len() && t.segments[i].speaker == first.speaker {
            texts.push(t.segments[i].text.trim());
            i += 1;
        }
        doc = doc.add_paragraph(
            Paragraph::new()
                .add_run(
                    Run::new()
                        .add_text(format!(
                            "{} [{}]",
                            first.speaker,
                            format_timestamp(first.start)
                        ))
                        .bold(),
                )
                .add_run(Run::new().add_text(format!(" {}", texts.join(" ")))),
        );
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    use crate::library::tests::transcript;
    use crate::library::{Library, LiveMarker, SegmentBookmark, Source, Status};

    fn setup() -> (tempfile::TempDir, Meta, Transcript) {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("Weekly sync", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let m = lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();
        (dir, m, transcript(&["spk0", "spk0", "spk1"]))
    }

    fn write_test_audio(path: &Path, sample: impl Fn(usize) -> f32) {
        let mut wav = hound::WavWriter::create(
            path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 8000,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        for index in 0..16_000 {
            wav.write_sample(sample(index)).unwrap();
        }
        wav.finalize().unwrap();
    }

    #[test]
    fn wav_clips_preserve_sample_rate_context_and_pcm_limits() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("audio.wav");
        let path = dir.path().join("clip.wav");
        write_test_audio(&source, |index| match index {
            0..5200 => 0.25,
            5200..8000 => 0.5,
            8000..12000 => -1.5,
            12000..14800 => 1.5,
            _ => -0.25,
        });
        export_audio_clip(&source, 1.0, 1.5, &path).unwrap();
        let mut wav = hound::WavReader::open(&path).unwrap();
        assert_eq!(
            wav.spec(),
            hound::WavSpec {
                channels: 1,
                sample_rate: 8000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            }
        );
        let pcm = wav.samples::<i16>().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(pcm.len(), 9600);
        assert!(pcm[..2800].iter().all(|&sample| sample == 16_384));
        assert!(pcm[2800..6800].iter().all(|&sample| sample == i16::MIN));
        assert!(pcm[6800..].iter().all(|&sample| sample == i16::MAX));
        drop(wav);
        let (decoded, rate) = audio::decode_mono(&path).unwrap();
        assert_eq!(rate, 8000);
        assert_eq!(decoded.len() as f64 / f64::from(rate), 1.2);
        assert_eq!(decoded[0], 0.5);
        assert_eq!(decoded[2800], -1.0);

        for (start, end, count, first, last) in [
            (0.10, 0.25, 4800, 0.25, 0.25),
            (1.75, 3.0, 4800, -1.0, -0.25),
        ] {
            export_audio_clip(&source, start, end, &path).unwrap();
            let (samples, rate) = audio::decode_mono(&path).unwrap();
            assert_eq!(rate, 8000);
            assert_eq!(samples.len(), count);
            assert_eq!(samples[0], first);
            assert_eq!(samples[count - 1], last);
        }
        for (start, end) in [
            (f64::NAN, 1.0),
            (0.0, f64::INFINITY),
            (-0.01, 0.5),
            (0.5, 0.5),
            (1.0, 0.5),
            (2.0, 2.5),
        ] {
            assert!(export_audio_clip(&source, start, end, &path).is_err());
        }
        assert_eq!(hound::WavReader::open(path).unwrap().duration(), 4800);
    }

    #[test]
    fn segment_export_uses_the_saved_online_playback_mix() {
        let (dir, _, transcript) = setup();
        let lib = Library::new(dir.path().join("meetings"));
        let recording = lib.create_recording("Online", true, true).unwrap();
        let meta = lib
            .recording_ended(
                &recording.id,
                true,
                crate::library::RecordingEnd::Recovered { duration_s: 2.0 },
            )
            .unwrap();
        lib.save_transcript(&meta.id, &transcript).unwrap();
        write_test_audio(&lib.audio_path(&meta), |_| -0.25);
        let playback = lib.root().join(&meta.id).join(crate::library::PLAYBACK);
        write_test_audio(&playback, |_| 0.25);
        let path = dir.path().join("clip.wav");
        export_segment_clip(&lib, &meta.id, 1, &path).unwrap();
        let (samples, rate) = audio::decode_mono(&path).unwrap();
        assert_eq!(rate, 8000);
        assert_eq!(samples.len(), 10800);
        assert!(samples.iter().all(|&sample| sample == 0.25));
    }

    #[test]
    fn segment_export_rejects_unavailable_audio_and_unknown_segments() {
        let (dir, recorded, transcript) = setup();
        let lib = Library::new(dir.path().join("meetings"));
        let imported = lib
            .import_transcript("Captions", None, &transcript, Default::default())
            .unwrap();
        let recording = lib.create_recording("Live", false, true).unwrap();
        let unavailable = lib
            .create("Missing", Source::Imported, "mp3", None, Status::Ready)
            .unwrap();
        lib.save_transcript(&recorded.id, &transcript).unwrap();
        write_test_audio(&lib.audio_path(&recorded), |_| 0.25);
        let path = dir.path().join("clip.wav");
        assert_eq!(
            export_segment_clip(&lib, &recorded.id, 9, &path)
                .unwrap_err()
                .to_string(),
            "This transcript segment no longer exists."
        );
        write_test_audio(&path, |_| 0.5);
        let previous = fs::read(&path).unwrap();
        let deleted = lib.delete_audio(&recorded.id).unwrap();
        for (id, message) in [
            (imported.id, "This meeting was imported without audio."),
            (deleted.id, "This meeting's audio was deleted."),
            (recording.id, "This meeting is still recording."),
            (unavailable.id, "This meeting's audio file is missing."),
        ] {
            assert_eq!(
                export_segment_clip(&lib, &id, 0, &path)
                    .unwrap_err()
                    .to_string(),
                message
            );
            assert_eq!(fs::read(&path).unwrap(), previous);
        }
    }

    #[test]
    fn markdown_has_title_and_names() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.md");
        export(
            &m,
            &t,
            None,
            &MeetingAnnotations::default(),
            Format::Markdown,
            &path,
        )
        .unwrap();
        let md = std::fs::read_to_string(path).unwrap();
        assert!(
            md.starts_with("# Weekly sync\n\n**Budi** [00:00]\n\ntext 0 text 1"),
            "{md}"
        );
        assert!(md.contains("**Speaker 2** [00:02]"), "{md}");
    }

    #[test]
    fn every_format_shows_a_clip_that_was_not_transcribed() {
        let (dir, m, mut t) = setup();
        t.segments[1] = annotator_core::transcript::Segment::failed("spk0".into(), 1.0, 2.0);
        for (format, name) in [
            (Format::Markdown, "out.md"),
            (Format::Json, "out.json"),
            (Format::Docx, "out.docx"),
        ] {
            let path = dir.path().join(name);
            export(&m, &t, None, &MeetingAnnotations::default(), format, &path).unwrap();
            let text = if name.ends_with("docx") {
                let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
                let mut xml = String::new();
                zip.by_name("word/document.xml")
                    .unwrap()
                    .read_to_string(&mut xml)
                    .unwrap();
                xml
            } else {
                std::fs::read_to_string(&path).unwrap()
            };
            assert!(
                text.contains("text 0 [not transcribed]") || text.contains("\"failed\": true"),
                "{name}: {text}"
            );
        }
    }

    #[test]
    fn json_uses_names() {
        let (dir, mut m, t) = setup();
        m.tags = vec!["standup".into(), "product".into()];
        let path = dir.path().join("out.json");
        export(
            &m,
            &t,
            None,
            &MeetingAnnotations::default(),
            Format::Json,
            &path,
        )
        .unwrap();
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(json["tags"], serde_json::json!(["standup", "product"]));
        let back: Transcript = serde_json::from_value(json).unwrap();
        let names: Vec<_> = back.segments.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(names, ["Budi", "Budi", "Speaker 2"]);
    }

    #[test]
    fn docx_write_error_has_path_context() {
        let (dir, m, t) = setup();
        let path = dir.path().join("missing-dir").join("out.docx");
        let err = export(
            &m,
            &t,
            None,
            &MeetingAnnotations::default(),
            Format::Docx,
            &path,
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains(&format!("write {}", path.display())),
            "{err}"
        );
    }

    #[test]
    fn a_partial_write_preserves_an_existing_export() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.md");
        fs::write(&path, "previous export").unwrap();
        let result = write_atomic(&path, |file| {
            file.write_all(b"partial export")?;
            assert_eq!(fs::read_to_string(&path)?, "previous export");
            Err(anyhow!("interrupted"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "previous export");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn each_export_format_replaces_an_existing_file_in_one_rename() {
        let (dir, m, t) = setup();
        for format in [Format::Markdown, Format::Json, Format::Docx, Format::Html] {
            let path = dir.path().join("existing");
            fs::write(&path, "previous export").unwrap();
            let mut previous = File::open(&path).unwrap();
            export(&m, &t, None, &MeetingAnnotations::default(), format, &path).unwrap();
            let mut old_contents = String::new();
            previous.read_to_string(&mut old_contents).unwrap();
            assert_eq!(old_contents, "previous export");
            assert_ne!(fs::read(&path).unwrap(), b"previous export");
        }
    }

    #[test]
    fn docx_contains_title_names_and_text() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.docx");
        export(
            &m,
            &t,
            None,
            &MeetingAnnotations::default(),
            Format::Docx,
            &path,
        )
        .unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        for needle in [
            "Weekly sync",
            "Budi [00:00]",
            "text 0 text 1",
            "Speaker 2 [00:02]",
            "text 2",
        ] {
            assert!(xml.contains(needle), "missing {needle:?}");
        }
    }

    fn notes() -> annotator_core::notes::Notes {
        use annotator_core::notes::{ActionItem, NoteTemplate, Notes, NotesLang};
        Notes {
            lang: NotesLang::Id,
            template: NoteTemplate::ClientDiscovery,
            summary: "Tim sepakat.".into(),
            decisions: vec!["Mulai November".into()],
            decision_sources: vec![vec![]],
            action_items: vec![ActionItem {
                task: "Kirim deck".into(),
                assignee: Some("Budi".into()),
                due: None,
                sources: Vec::new(),
            }],
            topics: vec![],
        }
    }

    #[test]
    fn calendar_export_scopes_open_actions_and_skips_outdated_notes() {
        let (dir, first, transcript) = setup();
        let lib = Library::new(dir.path().join("meetings"));
        let second = lib
            .import_transcript("Support", None, &transcript, Default::default())
            .unwrap();
        let outdated = lib
            .import_transcript("Old notes", None, &transcript, Default::default())
            .unwrap();
        lib.save_transcript(&first.id, &transcript).unwrap();
        let mut first_notes = notes();
        first_notes.action_items[0].sources = vec![2];
        let mut closed = first_notes.action_items[0].clone();
        closed.task = "Completed follow-up".into();
        first_notes.action_items.push(closed);
        lib.edit_notes(&first.id, first_notes).unwrap();
        let mut second_notes = notes();
        second_notes.action_items[0].task = "Confirm availability".into();
        lib.edit_notes(&second.id, second_notes).unwrap();
        let mut outdated_notes = lib.edit_notes(&outdated.id, notes()).unwrap();
        outdated_notes.outdated = true;
        lib.save_notes(&outdated.id, &outdated_notes).unwrap();
        lib.toggle_meeting_action(&first.id, r#"["Completed follow-up",0]"#.into())
            .unwrap();
        let path = dir.path().join("actions.ics");
        let now = 1_709_251_200;

        assert_eq!(export_action_items(&lib, None, now, &path).unwrap(), 2);
        let all = fs::read_to_string(&path).unwrap().replace("\r\n ", "");
        assert_eq!(all.matches("BEGIN:VEVENT\r\n").count(), 2);
        assert!(all.contains("SUMMARY:Kirim deck (Budi)\r\n"));
        assert!(all.contains("Transcript: [00:02]"));
        assert!(all.contains("SUMMARY:Confirm availability (Budi)\r\n"));
        assert!(!all.contains("Old notes"));
        assert!(!all.contains("Completed follow-up"));

        assert_eq!(
            export_action_items(&lib, Some(&first.id), now, &path).unwrap(),
            1
        );
        let single = fs::read_to_string(&path).unwrap();
        assert_eq!(single.matches("BEGIN:VEVENT\r\n").count(), 1);
        assert!(single.contains("SUMMARY:Kirim deck (Budi)"));
        assert_eq!(
            export_action_items(&lib, Some(&outdated.id), now, &path)
                .unwrap_err()
                .to_string(),
            "No open action items to export."
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), single);
        lib.toggle_meeting_action(&first.id, r#"["Kirim deck",0]"#.into())
            .unwrap();
        lib.toggle_meeting_action(&second.id, r#"["Confirm availability",0]"#.into())
            .unwrap();
        let empty = dir.path().join("empty.ics");
        assert_eq!(
            export_action_items(&lib, None, now, &empty)
                .unwrap_err()
                .to_string(),
            "No open action items to export."
        );
        assert!(!empty.exists());
    }

    #[test]
    fn html_escapes_meeting_content_and_renders_citations_and_action_state() {
        use annotator_core::notes::{NotesLang, Topic};

        let (dir, mut meta, mut transcript) = setup();
        let untrusted = "</script><img src=x onerror=alert(1)>\"'&\u{2028}\u{2029}";
        meta.title = format!("Weekly sync {untrusted}");
        meta.created_at = 1_800_000_000;
        meta.speaker_names
            .insert("spk1".into(), format!("Rina {untrusted}"));
        transcript.segments[0].text = format!("Alpha checklist {untrusted}");
        transcript.segments[2].start = 14.0;
        transcript.segments[2].end = 20.0;
        transcript.segments[2].text = "Beta checklist".into();
        transcript.audio.duration_s = 20.0;
        let mut notes = notes();
        notes.lang = NotesLang::En;
        notes.summary = format!("Review the pilot [00:14]. {untrusted}");
        notes.decision_sources = vec![vec![2, 2, 100]];
        notes.action_items[0].task = format!("Send \"deck\" {untrusted}");
        notes.action_items[0].due = Some("Friday".into());
        notes.action_items[0].sources = vec![2];
        notes.action_items.push(notes.action_items[0].clone());
        notes.topics = vec![Topic {
            title: "Pilot scope".into(),
            points: vec!["One team.".into()],
            sources: vec![0],
        }];
        let completed_actions = vec![format!(
            r#"["Send \"deck\" {}",1]"#,
            serde_json::to_string(untrusted).unwrap().trim_matches('"')
        )];
        let annotations = MeetingAnnotations {
            scratchpad: format!("[00:11] Confirm dates. {untrusted}"),
            live_markers: vec![LiveMarker {
                id: "1".into(),
                time: 12.0,
                tag: AnnotationTag::Action,
                label: format!("Confirm with the team {untrusted}"),
                created_at: 5,
            }],
            bookmarks: vec![SegmentBookmark {
                segment_index: 0,
                start: 0.0,
                tag: AnnotationTag::Key,
                note: format!("Important {untrusted}"),
                created_at: 6,
            }],
            completed_actions,
        };
        let path = dir.path().join("share.html");
        export(
            &meta,
            &transcript,
            Some(&notes),
            &annotations,
            Format::Html,
            &path,
        )
        .unwrap();
        let share = fs::read_to_string(&path).unwrap();
        assert_eq!(share.matches("</script>").count(), 1);
        assert!(!share.contains("<img"));
        assert!(!share.contains(untrusted));
        assert!(share.contains(
            "&lt;/script&gt;&lt;img src=x onerror=alert(1)&gt;&quot;&#39;&amp;&#8232;&#8233;"
        ));
        for text in [
            "Duration 00:20",
            "Client discovery",
            "Summary",
            "Decisions",
            "Action items",
            "Assignee <strong>Budi",
            "Due <strong>Friday",
            "Pilot scope",
            "One team.",
            "Scratchpad",
            "Highlights &amp; Markers",
            "Transcript",
            "Only highlighted",
            "Alpha checklist",
            "Beta checklist",
            "<time data-epoch=\"1800000000\">",
        ] {
            assert!(share.contains(text), "missing {text:?}");
        }
        assert!(share.find("Important").unwrap() < share.find("Confirm with the team").unwrap());
        assert!(share.contains(r##"href="#segment-2">[00:11]</a>"##));
        assert!(share.contains(r##"href="#segment-2">[00:12]</a>"##));
        assert_eq!(
            share.matches(r##"href="#segment-2">[00:14]</a>"##).count(),
            4
        );
        assert_eq!(
            share
                .matches(r#"aria-label="Completed" disabled checked"#)
                .count(),
            1
        );
        assert_eq!(
            share.matches(r#"aria-label="Completed" disabled"#).count(),
            2
        );
        assert!(
            share.contains(
                r#"id="segment-0" data-speaker="0" tabindex="-1" data-bookmarked="true""#
            )
        );
        if let Some(output) = std::env::var_os("ANNOTATOR_HTML_TEST_OUTPUT") {
            fs::copy(path, output).unwrap();
        }
    }

    #[test]
    fn markdown_puts_notes_before_the_transcript() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.md");
        export(
            &m,
            &t,
            Some(&notes()),
            &MeetingAnnotations::default(),
            Format::Markdown,
            &path,
        )
        .unwrap();
        let md = std::fs::read_to_string(path).unwrap();
        assert!(
            md.starts_with("# Weekly sync\n\n## Ringkasan\n\nTim sepakat.\n"),
            "{md}"
        );
        let (notes_at, transcript_at) = (
            md.find("- Kirim deck — Budi").unwrap(),
            md.find("## Transcript\n\n**Budi**").unwrap(),
        );
        assert!(notes_at < transcript_at, "{md}");
    }

    #[test]
    fn json_has_a_notes_object_only_with_notes() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.json");
        export(
            &m,
            &t,
            Some(&notes()),
            &MeetingAnnotations::default(),
            Format::Json,
            &path,
        )
        .unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["notes"]["summary"], "Tim sepakat.");
        assert_eq!(v["notes"]["template"], "client_discovery");
        assert_eq!(v["segments"][0]["speaker"], "Budi");
        export(
            &m,
            &t,
            None,
            &MeetingAnnotations::default(),
            Format::Json,
            &path,
        )
        .unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v.get("notes").is_none());
    }

    #[test]
    fn docx_contains_the_notes() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.docx");
        export(
            &m,
            &t,
            Some(&notes()),
            &MeetingAnnotations::default(),
            Format::Docx,
            &path,
        )
        .unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        for needle in [
            "Ringkasan",
            "Tim sepakat.",
            "Keputusan",
            "• Mulai November",
            "• Kirim deck — Budi",
            "Transcript",
            "Budi [00:00]",
        ] {
            assert!(xml.contains(needle), "missing {needle:?}");
        }
    }

    #[test]
    fn exports_write_scratchpad_and_time_sorted_highlights_before_the_transcript() {
        let (dir, m, t) = setup();
        let annotations = MeetingAnnotations {
            bookmarks: vec![
                SegmentBookmark {
                    segment_index: 1,
                    start: 1.0,
                    tag: AnnotationTag::Decision,
                    note: "Confirm scope".into(),
                    created_at: 2,
                },
                SegmentBookmark {
                    segment_index: 2,
                    start: 60.0,
                    tag: AnnotationTag::Action,
                    note: "Still follow up".into(),
                    created_at: 3,
                },
            ],
            live_markers: vec![LiveMarker {
                id: "marker".into(),
                time: 0.5,
                tag: AnnotationTag::Question,
                label: "Check invite links".into(),
                created_at: 1,
            }],
            completed_actions: vec![r#"["Kirim deck",0]"#.into()],
            scratchpad: "Read agenda\n[00:01] Pilot decision".into(),
        };

        let md_path = dir.path().join("out.md");
        export(&m, &t, None, &annotations, Format::Markdown, &md_path).unwrap();
        let md = fs::read_to_string(&md_path).unwrap();
        let order = [
            "## Scratchpad\n\nRead agenda\n[00:01] Pilot decision",
            "## Highlights & Markers",
            "- [00:00] Question: Check invite links",
            "- [00:01] Decision: “text 1” — Confirm scope",
            "- [01:00] Action: Still follow up",
            "## Transcript",
        ]
        .map(|needle| {
            md.find(needle)
                .unwrap_or_else(|| panic!("missing {needle:?}"))
        });
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]));

        let docx_path = dir.path().join("out.docx");
        export(&m, &t, None, &annotations, Format::Docx, &docx_path).unwrap();
        let mut zip = zip::ZipArchive::new(File::open(&docx_path).unwrap()).unwrap();
        let mut xml = String::new();
        zip.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        let order = [
            "Scratchpad",
            "Read agenda",
            "[00:01] Pilot decision",
            "Highlights &amp; Markers",
            "• [00:00] Question: Check invite links",
            "• [00:01] Decision: “text 1” — Confirm scope",
            "• [01:00] Action: Still follow up",
            "Transcript",
        ]
        .map(|needle| {
            xml.find(needle)
                .unwrap_or_else(|| panic!("missing {needle:?}"))
        });
        assert!(order.windows(2).all(|pair| pair[0] < pair[1]));

        let json_path = dir.path().join("out.json");
        export(&m, &t, None, &annotations, Format::Json, &json_path).unwrap();
        let json: serde_json::Value =
            serde_json::from_reader(File::open(&json_path).unwrap()).unwrap();
        assert_eq!(
            json["annotations"],
            serde_json::to_value(annotations).unwrap()
        );
    }

    #[test]
    fn json_omits_empty_annotations_but_keeps_completed_actions_on_their_own() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.json");
        let read = |annotations: &MeetingAnnotations| -> serde_json::Value {
            export(&m, &t, None, annotations, Format::Json, &path).unwrap();
            serde_json::from_reader(File::open(&path).unwrap()).unwrap()
        };
        assert!(
            read(&MeetingAnnotations::default())
                .get("annotations")
                .is_none()
        );
        let annotations = MeetingAnnotations {
            completed_actions: vec!["task".into()],
            ..Default::default()
        };
        assert_eq!(
            read(&annotations)["annotations"]["completedActions"],
            serde_json::json!(["task"])
        );
    }
}
