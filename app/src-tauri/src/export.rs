use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use annotator_core::notes::Notes;
use annotator_core::transcript::{Transcript, format_timestamp};
use anyhow::{Context, Result, anyhow};
use docx_rs::{Docx, Paragraph, Run};
use serde::Deserialize;

use crate::library::{Meta, named};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Markdown,
    Json,
    Docx,
}

pub fn export(
    meta: &Meta,
    t: &Transcript,
    notes: Option<&Notes>,
    format: Format,
    path: &Path,
) -> Result<()> {
    let t = named(meta, t);
    write_atomic(path, |file| match format {
        Format::Markdown => {
            let body = match notes {
                Some(n) => format!("{}\n## Transcript\n\n{}", n.to_markdown(), t.to_markdown()),
                None => t.to_markdown(),
            };
            write!(file, "# {}\n\n{body}", meta.title)?;
            Ok(())
        }
        Format::Json => {
            let mut v = serde_json::to_value(&t)?;
            if let Some(n) = notes {
                v["notes"] = serde_json::to_value(n)?;
            }
            serde_json::to_writer_pretty(file, &v)?;
            Ok(())
        }
        Format::Docx => Ok(docx(&meta.title, &t, notes).build().pack(file)?),
    })
    .with_context(|| format!("write {}", path.display()))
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

fn docx(title: &str, t: &Transcript, notes: Option<&Notes>) -> Docx {
    let mut doc = Docx::new()
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text(title).bold().size(32)));
    if let Some(n) = notes {
        doc = notes_paragraphs(doc, n).add_paragraph(heading("Transcript"));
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
    use crate::library::{Library, Source, Status};

    fn setup() -> (tempfile::TempDir, Meta, Transcript) {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path().join("meetings"));
        let m = lib
            .create("Weekly sync", Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        let m = lib.rename_speaker(&m.id, "spk0", "Budi").unwrap();
        (dir, m, transcript(&["spk0", "spk0", "spk1"]))
    }

    #[test]
    fn markdown_has_title_and_names() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.md");
        export(&m, &t, None, Format::Markdown, &path).unwrap();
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
            export(&m, &t, None, format, &path).unwrap();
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
        let (dir, m, t) = setup();
        let path = dir.path().join("out.json");
        export(&m, &t, None, Format::Json, &path).unwrap();
        let back: Transcript =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let names: Vec<_> = back.segments.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(names, ["Budi", "Budi", "Speaker 2"]);
    }

    #[test]
    fn docx_write_error_has_path_context() {
        let (dir, m, t) = setup();
        let path = dir.path().join("missing-dir").join("out.docx");
        let err = export(&m, &t, None, Format::Docx, &path).unwrap_err();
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
        for format in [Format::Markdown, Format::Json, Format::Docx] {
            let path = dir.path().join("existing");
            fs::write(&path, "previous export").unwrap();
            let mut previous = File::open(&path).unwrap();
            export(&m, &t, None, format, &path).unwrap();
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
        export(&m, &t, None, Format::Docx, &path).unwrap();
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
        use annotator_core::notes::{ActionItem, Notes, NotesLang};
        Notes {
            lang: NotesLang::Id,
            summary: "Tim sepakat.".into(),
            decisions: vec!["Mulai November".into()],
            action_items: vec![ActionItem {
                task: "Kirim deck".into(),
                assignee: Some("Budi".into()),
                due: None,
            }],
            topics: vec![],
        }
    }

    #[test]
    fn markdown_puts_notes_before_the_transcript() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.md");
        export(&m, &t, Some(&notes()), Format::Markdown, &path).unwrap();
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
        export(&m, &t, Some(&notes()), Format::Json, &path).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["notes"]["summary"], "Tim sepakat.");
        assert_eq!(v["segments"][0]["speaker"], "Budi");
        export(&m, &t, None, Format::Json, &path).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v.get("notes").is_none());
    }

    #[test]
    fn docx_contains_the_notes() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.docx");
        export(&m, &t, Some(&notes()), Format::Docx, &path).unwrap();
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
}
