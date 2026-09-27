//! Transcript export with the user's speaker names: Markdown, JSON and Word.

use std::fs::{self, File};
use std::path::Path;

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

pub fn export(meta: &Meta, t: &Transcript, format: Format, path: &Path) -> Result<()> {
    let t = named(meta, t);
    match format {
        Format::Markdown => fs::write(path, format!("# {}\n\n{}", meta.title, t.to_markdown()))
            .with_context(|| format!("write {}", path.display()))?,
        Format::Json => {
            fs::write(path, t.to_json()).with_context(|| format!("write {}", path.display()))?
        }
        Format::Docx => {
            let file = File::create(path).with_context(|| format!("write {}", path.display()))?;
            docx(&meta.title, &t)
                .build()
                .pack(file)
                .map_err(|e| anyhow!("write {}: {e}", path.display()))?
        }
    }
    Ok(())
}

/// Same grouping as `Transcript::to_markdown`: consecutive segments of one speaker share a paragraph.
fn docx(title: &str, t: &Transcript) -> Docx {
    let mut doc = Docx::new()
        .add_paragraph(Paragraph::new().add_run(Run::new().add_text(title).bold().size(32)));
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
        export(&m, &t, Format::Markdown, &path).unwrap();
        let md = std::fs::read_to_string(path).unwrap();
        assert!(
            md.starts_with("# Weekly sync\n\n**Budi** [00:00]\n\ntext 0 text 1"),
            "{md}"
        );
        assert!(md.contains("**Speaker 2** [00:02]"), "{md}");
    }

    #[test]
    fn json_uses_names() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.json");
        export(&m, &t, Format::Json, &path).unwrap();
        let back: Transcript =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let names: Vec<_> = back.segments.iter().map(|s| s.speaker.as_str()).collect();
        assert_eq!(names, ["Budi", "Budi", "Speaker 2"]);
    }

    #[test]
    fn docx_write_error_has_path_context() {
        let (dir, m, t) = setup();
        let path = dir.path().join("missing-dir").join("out.docx");
        let err = export(&m, &t, Format::Docx, &path).unwrap_err();
        assert!(
            err.to_string()
                .contains(&format!("write {}", path.display())),
            "{err}"
        );
    }

    #[test]
    fn docx_contains_title_names_and_text() {
        let (dir, m, t) = setup();
        let path = dir.path().join("out.docx");
        export(&m, &t, Format::Docx, &path).unwrap();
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
}
