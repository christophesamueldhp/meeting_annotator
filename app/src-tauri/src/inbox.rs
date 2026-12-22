use std::collections::HashMap;
use std::sync::Arc;

use annotator_core::notes::ActionItem;
use anyhow::Result;
use serde::Serialize;

use crate::library::{Library, Meta};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InboxActionItem {
    pub meeting_id: String,
    pub meeting_title: String,
    pub created_at: u64,
    pub action_key: String,
    pub task: String,
    pub assignee: Option<String>,
    pub due: Option<String>,
    pub completed: bool,
    pub timestamp_s: Option<f64>,
    pub segment_index: Option<usize>,
}

pub(crate) fn keyed_actions(
    actions: &[ActionItem],
) -> impl Iterator<Item = serde_json::Result<(&ActionItem, String)>> {
    let mut occurrences = HashMap::new();
    actions.iter().map(move |item| {
        let occurrence = occurrences.entry(&item.task).or_insert(0usize);
        let action_key = serde_json::to_string(&(&item.task, *occurrence))?;
        *occurrence += 1;
        Ok((item, action_key))
    })
}

pub fn list_action_items(lib: &Library) -> Result<Vec<InboxActionItem>> {
    action_items(lib, lib.list()?)
}

pub(crate) fn action_items_for(lib: &Library, id: &str) -> Result<Vec<InboxActionItem>> {
    action_items(lib, [lib.load(id)?])
}

fn action_items_for_meta(lib: &Library, meta: &Meta) -> Result<Arc<Vec<InboxActionItem>>> {
    lib.cached_inbox_items(&meta.id, || {
        let id = &meta.id;
        let Some(stored) = lib
            .load_notes_cached(id)
            .ok()
            .flatten()
            .filter(|stored| !stored.outdated && !stored.notes.action_items.is_empty())
        else {
            return Ok(Arc::new(Vec::new()));
        };
        let annotations = lib.load_annotations_cached(id).ok();
        let completed_actions = annotations
            .as_deref()
            .map_or(&[][..], |a| a.completed_actions.as_slice());
        let transcript = stored
            .notes
            .action_items
            .iter()
            .any(|item| !item.sources.is_empty())
            .then(|| lib.load_transcript_cached(id).ok().flatten())
            .flatten();
        let segments = transcript
            .as_deref()
            .map_or(&[][..], |t| t.segments.as_slice());
        let mut items = Vec::with_capacity(stored.notes.action_items.len());
        for item in keyed_actions(&stored.notes.action_items) {
            let (item, action_key) = item?;
            let citation = item
                .sources
                .iter()
                .find_map(|&index| segments.get(index).map(|segment| (index, segment.start)));
            items.push(InboxActionItem {
                meeting_id: id.clone(),
                meeting_title: meta.title.clone(),
                created_at: meta.created_at,
                completed: completed_actions.contains(&action_key),
                action_key,
                task: item.task.clone(),
                assignee: item.assignee.clone(),
                due: item.due.clone(),
                timestamp_s: citation.map(|(_, start)| start),
                segment_index: citation.map(|(index, _)| index),
            });
        }
        Ok(Arc::new(items))
    })
}

fn action_items(
    lib: &Library,
    meetings: impl IntoIterator<Item = Meta>,
) -> Result<Vec<InboxActionItem>> {
    let mut items = Vec::new();
    for meta in meetings {
        let cached = action_items_for_meta(lib, &meta)?;
        items.extend(cached.iter().cloned());
    }
    items.sort_by_key(|item| item.completed);
    Ok(items)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use annotator_core::notes::{ActionItem, NoteTemplate, Notes, NotesLang};

    use super::*;
    use crate::library::tests::transcript;
    use crate::library::{MeetingAnnotations, Meta, Source, Status, StoredNotes};

    fn meeting(lib: &Library, title: &str, tasks: &[&str], outdated: bool) -> Meta {
        let meta = lib
            .create(title, Source::Recorded, "wav", None, Status::Ready)
            .unwrap();
        lib.save_notes(
            &meta.id,
            &StoredNotes {
                model: "test".into(),
                created_at: meta.created_at,
                edited: false,
                outdated,
                redacted_items: 0,
                focus: None,
                notes: Notes {
                    lang: NotesLang::En,
                    template: NoteTemplate::Standup,
                    summary: "".into(),
                    decisions: vec![],
                    decision_sources: vec![],
                    topics: vec![],
                    action_items: tasks
                        .iter()
                        .map(|task| ActionItem {
                            task: (*task).into(),
                            assignee: Some("Saya".into()),
                            due: Some("Friday".into()),
                            sources: vec![10, 1, 0],
                        })
                        .collect(),
                },
            },
        )
        .unwrap();
        meta
    }

    #[test]
    fn aggregates_current_notes_and_keeps_meeting_and_item_order_within_each_status() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let old = meeting(&lib, "Old", &["Old open", "Old completed"], false);
        let new = meeting(
            &lib,
            "New",
            &["New open", "New completed", "Second new open"],
            false,
        );
        let outdated = meeting(&lib, "Outdated", &["Hidden"], true);
        let corrupt = meeting(&lib, "Corrupt", &["Hidden"], false);
        let partial = meeting(&lib, "Partial", &["Still visible"], false);
        fs::write(dir.path().join(corrupt.id).join("notes.json"), "{").unwrap();
        for file in ["annotations.json", "transcript.json"] {
            fs::write(dir.path().join(&partial.id).join(file), "{").unwrap();
        }
        for (meta, key) in [
            (&old, r#"["Old completed",0]"#),
            (&new, r#"["New completed",0]"#),
            (&outdated, r#"["Hidden",0]"#),
        ] {
            lib.toggle_meeting_action(&meta.id, key.into()).unwrap();
        }

        let items = list_action_items(&lib).unwrap();
        assert_eq!(
            items
                .iter()
                .map(|item| (item.task.as_str(), item.completed))
                .collect::<Vec<_>>(),
            [
                ("Still visible", false),
                ("New open", false),
                ("Second new open", false),
                ("Old open", false),
                ("New completed", true),
                ("Old completed", true),
            ]
        );
        assert_eq!((items[0].segment_index, items[0].timestamp_s), (None, None));
        assert_eq!(items[1].meeting_id, new.id);
        assert_eq!(items[1].meeting_title, new.title);
        assert_eq!(items[1].created_at, new.created_at);
        assert_eq!(items[1].assignee.as_deref(), Some("Saya"));
        assert_eq!(items[1].due.as_deref(), Some("Friday"));
    }

    #[test]
    fn matches_notes_keys_for_duplicates_and_resolves_the_first_valid_citation() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let task = "Send \"résumé\"\n🦀";
        let meta = meeting(&lib, "Pilot", &[task, "Review", task], false);
        let mut transcript = transcript(&["spk0", "spk1"]);
        transcript.segments[1].start = 43.5;
        lib.save_transcript(&meta.id, &transcript).unwrap();
        let mut notes = lib.load_notes(&meta.id).unwrap().unwrap();
        notes.notes.action_items[1].sources = vec![50];
        lib.save_notes(&meta.id, &notes).unwrap();

        let items = list_action_items(&lib).unwrap();
        assert_eq!(items[0].action_key, r#"["Send \"résumé\"\n🦀",0]"#);
        assert_eq!(items[2].action_key, r#"["Send \"résumé\"\n🦀",1]"#);
        assert_eq!(
            (items[0].segment_index, items[0].timestamp_s),
            (Some(1), Some(43.5))
        );
        assert_eq!((items[1].segment_index, items[1].timestamp_s), (None, None));
    }

    #[test]
    fn persists_toggles_without_losing_annotations_or_other_toggles() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let meta = meeting(&lib, "Pilot", &["Send report", "Send report"], false);
        let original = MeetingAnnotations {
            scratchpad: "Draft".into(),
            ..Default::default()
        };
        lib.save_annotations(&meta.id, &original).unwrap();
        let keys = [r#"["Send report",0]"#, r#"["Send report",1]"#];
        std::thread::scope(|scope| {
            for key in keys {
                let lib = lib.clone();
                let id = &meta.id;
                scope.spawn(move || {
                    let saved = lib.toggle_meeting_action(id, key.into()).unwrap();
                    assert!(
                        saved
                            .completed_actions
                            .iter()
                            .any(|completed| completed == key)
                    );
                });
            }
        });
        let reopened = Library::new(dir.path());
        assert!(
            list_action_items(&reopened)
                .unwrap()
                .iter()
                .all(|item| item.completed)
        );
        let saved = reopened
            .toggle_meeting_action(&meta.id, keys[0].into())
            .unwrap();
        assert_eq!(
            saved,
            MeetingAnnotations {
                completed_actions: vec![keys[1].into()],
                ..original
            }
        );
        assert_eq!(reopened.load_annotations(&meta.id).unwrap(), saved);
        let items = list_action_items(&reopened).unwrap();
        assert_eq!(
            (&*items[0].action_key, items[0].completed),
            (keys[0], false)
        );
        assert_eq!((&*items[1].action_key, items[1].completed), (keys[1], true));
    }

    #[test]
    fn inbox_cache_hits_on_unchanged_files_and_invalidates_on_disk_edits_and_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new(dir.path());
        let meta = meeting(&lib, "Sprint", &["Ship build"], false);
        let mut t = transcript(&["spk0", "spk1"]);
        t.segments[1].start = 12.5;
        lib.save_transcript(&meta.id, &t).unwrap();

        let items = list_action_items(&lib).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].timestamp_s, Some(12.5));
        assert!(!items[0].completed);

        let cached = lib
            .cached_inbox_items(&meta.id, || panic!("unchanged inbox items were rebuilt"))
            .unwrap();
        assert_eq!(cached.len(), 1);

        let folder = dir.path().join(&meta.id);
        t.segments[1].start = 77.25;
        fs::write(folder.join("transcript.json"), serde_json::to_vec(&t).unwrap()).unwrap();
        let updated = list_action_items(&lib).unwrap();
        assert_eq!(updated[0].timestamp_s, Some(77.25));

        let annotations = MeetingAnnotations {
            completed_actions: vec![r#"["Ship build",0]"#.into()],
            ..Default::default()
        };
        fs::write(
            folder.join("annotations.json"),
            serde_json::to_vec(&annotations).unwrap(),
        )
        .unwrap();
        assert!(list_action_items(&lib).unwrap()[0].completed);

        let mut notes = lib.load_notes(&meta.id).unwrap().unwrap();
        notes.notes.action_items[0].task = "Ship patched build".into();
        fs::write(folder.join("notes.json"), serde_json::to_vec(&notes).unwrap()).unwrap();
        let renamed = list_action_items(&lib).unwrap();
        assert_eq!(renamed[0].task, "Ship patched build");
        assert!(!renamed[0].completed);

        let mut updated_meta = lib.load(&meta.id).unwrap();
        updated_meta.title = "Release Sprint".into();
        fs::write(
            folder.join("meta.json"),
            serde_json::to_vec(&updated_meta).unwrap(),
        )
        .unwrap();
        assert_eq!(list_action_items(&lib).unwrap()[0].meeting_title, "Release Sprint");

        fs::remove_dir_all(&folder).unwrap();
        assert!(list_action_items(&lib).unwrap().is_empty());
    }
}
