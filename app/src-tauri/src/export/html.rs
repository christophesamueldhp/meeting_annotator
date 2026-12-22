use std::collections::{HashMap, HashSet};
use std::io::Write;

use annotator_core::notes::{NoteTemplate, Notes};
use annotator_core::transcript::{Segment, Transcript, format_timestamp};
use anyhow::Result;

use super::{highlight_entries, tag_name};
use crate::inbox::keyed_actions;
use crate::library::{MeetingAnnotations, Meta, speakers};

pub(super) fn write(
    mut out: impl Write,
    meta: &Meta,
    transcript: &Transcript,
    notes: Option<&Notes>,
    annotations: &MeetingAnnotations,
) -> Result<()> {
    let title = escape(&meta.title);
    let segments = &transcript.segments;
    let duration = if transcript.audio.duration_s > 0.0 {
        transcript.audio.duration_s
    } else {
        segments
            .iter()
            .map(|segment| segment.end)
            .fold(meta.duration_s, f64::max)
    };
    let speakers = speakers(meta, transcript);
    let highlights = highlight_entries(transcript, annotations);
    let scratchpad = annotations.scratchpad.trim();
    let css = include_str!("share.css");
    let script = include_str!("share.js");
    write!(
        out,
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>{title}</title>
<style>{css}</style>
</head>
<body>
<header class="page-header">
  <div>
    <h1>{title}</h1>
    <div class="metadata"><time data-epoch="{}"></time><span>Duration {}</span>"#,
        meta.created_at,
        format_timestamp(duration),
    )?;
    if let Some(notes) = notes {
        write!(
            out,
            r#"<span class="badge">{}</span>"#,
            template_name(notes.template)
        )?;
    }
    write!(
        out,
        r#"</div>
  </div>
  <button type="button" id="theme" aria-pressed="false" hidden>Dark theme</button>
</header>
<main>
"#
    )?;
    if let Some(notes) = notes {
        write_notes(&mut out, segments, notes, annotations)?;
    }
    if !scratchpad.is_empty() {
        writeln!(
            out,
            r#"<section class="card"><h2>Scratchpad</h2><p class="prose">{}</p></section>"#,
            cited_text(scratchpad, segments)
        )?;
    }
    if !highlights.is_empty() {
        writeln!(
            out,
            r#"<section class="card"><h2>Highlights &amp; Markers</h2><ul class="marks">"#
        )?;
        for entry in highlights {
            let time = format_timestamp(entry.time);
            let link = entry
                .segment
                .or_else(|| nearest_segment(segments, entry.time));
            writeln!(
                out,
                "<li>{} <strong>{}</strong> <span>{}</span></li>",
                citation(link, &time),
                tag_name(entry.tag),
                cited_text(&entry.text, segments)
            )?;
        }
        writeln!(out, "</ul></section>")?;
    }
    write!(
        out,
        r#"<section class="card transcript" aria-labelledby="transcript">
<h2 id="transcript">Transcript</h2>
<div class="filters" id="filters" hidden>
  <label for="query">Search transcript</label>
  <input id="query" type="search" placeholder="Find in transcript">
  <output id="count" for="query" aria-live="polite"></output>
  <div id="speakers" role="group" aria-label="Filter by speaker">
    <button type="button" data-speaker="" aria-pressed="true">All</button>"#
    )?;
    let mut speaker_ids = HashMap::new();
    for (index, speaker) in speakers.iter().enumerate() {
        speaker_ids.insert(speaker.label.as_str(), index);
        writeln!(
            out,
            r#"<button type="button" class="speaker-{}" data-speaker="{index}" aria-pressed="false">{}</button>"#,
            index % 8,
            escape(&speaker.name)
        )?;
    }
    writeln!(out, "</div>")?;
    let bookmarked: HashSet<usize> = annotations
        .bookmarks
        .iter()
        .filter_map(|bookmark| {
            segments
                .get(bookmark.segment_index)
                .filter(|segment| (segment.start - bookmark.start).abs() < 0.001)
                .map(|_| bookmark.segment_index)
                .or_else(|| nearest_segment(segments, bookmark.start))
        })
        .collect();
    if !bookmarked.is_empty() {
        writeln!(
            out,
            r#"<label class="highlight-filter"><input type="checkbox" id="only-highlighted"> Only highlighted</label>"#
        )?;
    }
    writeln!(
        out,
        r#"</div><p id="empty" hidden>No matching segments.</p><ol id="segments">"#
    )?;
    for (index, segment) in segments.iter().enumerate() {
        let speaker = speaker_ids[segment.speaker.as_str()];
        let name = escape(&speakers[speaker].name);
        let time = format_timestamp(segment.start);
        let text = escape(&segment.text);
        let bookmark = if bookmarked.contains(&index) {
            r#" data-bookmarked="true""#
        } else {
            ""
        };
        writeln!(
            out,
            r#"<li class="segment speaker-{}" id="segment-{index}" data-speaker="{speaker}" tabindex="-1"{bookmark}>
  <header><span class="timestamp">{time}</span> <strong>{name}</strong></header>
  <p class="segment-text">{text}</p>
</li>"#,
            speaker % 8
        )?;
    }
    writeln!(
        out,
        "</ol></section>\n</main>\n<script>{script}</script>\n</body>\n</html>"
    )?;
    Ok(())
}

fn write_notes(
    out: &mut impl Write,
    segments: &[Segment],
    notes: &Notes,
    annotations: &MeetingAnnotations,
) -> Result<()> {
    let [summary, decisions, actions, topics] = notes.headings();
    writeln!(
        out,
        r#"<section class="card"><h2>{summary}</h2><p class="prose">{}</p></section>"#,
        cited_text(notes.summary.trim(), segments)
    )?;
    if !notes.decisions.is_empty() {
        writeln!(out, r#"<section class="card"><h2>{decisions}</h2><ul>"#)?;
        for (index, decision) in notes.decisions.iter().enumerate() {
            let sources = notes
                .decision_sources
                .get(index)
                .map_or(&[][..], Vec::as_slice);
            writeln!(
                out,
                "<li>{}{}</li>",
                cited_text(decision, segments),
                citations(sources, segments)
            )?;
        }
        writeln!(out, "</ul></section>")?;
    }
    if !notes.action_items.is_empty() {
        let completed: HashSet<_> = annotations.completed_actions.iter().collect();
        writeln!(
            out,
            r#"<section class="card"><h2>{actions}</h2><ul class="actions">"#
        )?;
        for item in keyed_actions(&notes.action_items) {
            let (item, key) = item?;
            let checked = if completed.contains(&key) {
                " checked"
            } else {
                ""
            };
            writeln!(
                out,
                r#"<li><input type="checkbox" aria-label="Completed" disabled{checked}><div>{}{}"#,
                cited_text(&item.task, segments),
                citations(&item.sources, segments)
            )?;
            let details = [("Assignee", &item.assignee), ("Due", &item.due)];
            if details.iter().any(|(_, value)| value.is_some()) {
                write!(out, r#"<div class="action-details">"#)?;
                for (label, value) in details {
                    if let Some(value) = value {
                        write!(
                            out,
                            "<span>{label} <strong>{}</strong></span>",
                            escape(value)
                        )?;
                    }
                }
                write!(out, "</div>")?;
            }
            writeln!(out, "</div></li>")?;
        }
        writeln!(out, "</ul></section>")?;
    }
    if !notes.topics.is_empty() {
        writeln!(out, r#"<section class="card"><h2>{topics}</h2>"#)?;
        for topic in &notes.topics {
            writeln!(
                out,
                "<h3>{}{}</h3>",
                cited_text(&topic.title, segments),
                citations(&topic.sources, segments)
            )?;
            if !topic.points.is_empty() {
                writeln!(out, "<ul>")?;
                for point in &topic.points {
                    writeln!(out, "<li>{}</li>", cited_text(point, segments))?;
                }
                writeln!(out, "</ul>")?;
            }
        }
        writeln!(out, "</section>")?;
    }
    Ok(())
}

fn template_name(template: NoteTemplate) -> &'static str {
    match template {
        NoteTemplate::General => "General",
        NoteTemplate::Standup => "Standup",
        NoteTemplate::OneOnOne => "1:1",
        NoteTemplate::ClientDiscovery => "Client discovery",
        NoteTemplate::TechReview => "Tech review",
        NoteTemplate::ExecutiveBrief => "Executive brief",
    }
}

fn citations(sources: &[usize], segments: &[Segment]) -> String {
    let mut seen = HashSet::new();
    sources
        .iter()
        .filter_map(|&index| {
            let segment = segments.get(index)?;
            seen.insert(index).then(|| {
                format!(
                    " {}",
                    citation(Some(index), &format_timestamp(segment.start))
                )
            })
        })
        .collect()
}

fn citation(segment: Option<usize>, time: &str) -> String {
    match segment {
        Some(index) => format!(r##"<a class="citation" href="#segment-{index}">[{time}]</a>"##),
        None => format!("[{time}]"),
    }
}

fn nearest_segment(segments: &[Segment], time: f64) -> Option<usize> {
    if segments.is_empty() {
        return None;
    }
    let distance = |s: &Segment| (s.start - time).max(time - s.end).max(0.0);
    let idx = segments.partition_point(|s| s.start < time);
    let mut best = match (idx.checked_sub(1), (idx < segments.len()).then_some(idx)) {
        (Some(prev), Some(next)) => {
            if distance(&segments[prev])
                .total_cmp(&distance(&segments[next]))
                .is_le()
            {
                prev
            } else {
                next
            }
        }
        (Some(prev), None) => prev,
        (None, Some(next)) => next,
        (None, None) => return None,
    };
    let mut best_dist = distance(&segments[best]);
    if best_dist == 0.0 {
        return Some(best);
    }
    let mut back = idx.saturating_sub(1);
    while back > 0 {
        back -= 1;
        let seg = &segments[back];
        if time - seg.start > 30.0 {
            break;
        }
        let d = distance(seg);
        if d.total_cmp(&best_dist).is_le() {
            best = back;
            best_dist = d;
            if best_dist == 0.0 {
                break;
            }
        }
    }
    Some(best)
}

fn cited_text(mut text: &str, segments: &[Segment]) -> String {
    let mut out = String::new();
    while let Some((before, after)) = text.split_once('[') {
        out.push_str(&escape(before));
        let prefix = after.trim_start_matches(|ch: char| ch.is_ascii_digit() || ch == ':');
        let candidate = &after[..after.len() - prefix.len()];
        if prefix.starts_with(']')
            && let Some(time) = citation_time(candidate)
        {
            out.push_str(&citation(nearest_segment(segments, time), candidate));
            text = &prefix[1..];
        } else {
            out.push('[');
            text = after;
        }
    }
    out.push_str(&escape(text));
    out
}

fn citation_time(value: &str) -> Option<f64> {
    let (prefix, seconds) = value.rsplit_once(':')?;
    let (hours, minutes) = match prefix.split_once(':') {
        Some((hours, minutes)) => (hours.parse::<u64>().ok()?, minutes),
        None => (0, prefix),
    };
    if seconds.len() != 2 || minutes.len() != 2 {
        return None;
    }
    let (minutes, seconds) = (minutes.parse::<u64>().ok()?, seconds.parse::<u64>().ok()?);
    (minutes < 60 && seconds < 60)
        .then_some(hours as f64 * 3600.0 + (minutes * 60 + seconds) as f64)
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{2028}' => out.push_str("&#8232;"),
            '\u{2029}' => out.push_str("&#8233;"),
            _ => out.push(ch),
        }
    }
    out
}
